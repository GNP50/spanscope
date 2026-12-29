import SwiftDiagnostics
import SwiftSyntax
import SwiftSyntaxBuilder
import SwiftSyntaxMacros

struct Problem: DiagnosticMessage {
    let message: String
    var diagnosticID: MessageID { MessageID(domain: "spanscope", id: message) }
    var severity: DiagnosticSeverity { .error }
}

private struct Options {
    var name: String?
    var root = "false"
    var tags = "[]"
    var size: ExprSyntax?
    var memoKey: ExprSyntax?
    var memoProbe = false
    var probeResult = false
    var showArguments = false
    var flow = false
    var reads: [String] = []
    var writes: [String] = []
    var track: [String] = []
}

/// A parameter whose value can be read.
private struct Parameter {
    let name: String
    let isInout: Bool
}

public struct TracedMacro: BodyMacro {
    public static func expansion(
        of node: AttributeSyntax,
        providingBodyFor declaration: some DeclSyntaxProtocol & WithOptionalCodeBlockSyntax,
        in context: some MacroExpansionContext
    ) throws -> [CodeBlockItemSyntax] {
        func refuse(_ message: String) -> [CodeBlockItemSyntax] {
            context.diagnose(Diagnostic(node: node, message: Problem(message: message)))
            return declaration.body.map { Array($0.statements) } ?? []
        }
        guard let function = declaration.as(FunctionDeclSyntax.self), let body = function.body else {
            return refuse("@Traced measures functions with a body; use withSpan elsewhere")
        }
        let signature = function.signature
        let returns = signature.returnClause?.type.trimmedDescription
        if returns == "Never" {
            return refuse("@Traced cannot measure a function that never returns")
        }
        var options = Options()
        if case .argumentList(let arguments) = node.arguments {
            for argument in arguments {
                let value = argument.expression
                if value.is(NilLiteralExprSyntax.self) {
                    continue
                }
                let label = argument.label?.text ?? ""
                switch label {
                case "name":
                    guard let text = literal(value) else {
                        return refuse("@Traced needs a literal for name")
                    }
                    options.name = text
                case "root": options.root = value.trimmedDescription
                case "tags": options.tags = value.trimmedDescription
                case "size": options.size = value
                case "memoKey": options.memoKey = value
                case "memoProbe", "probeResult", "showArguments", "flow":
                    guard let boolean = value.as(BooleanLiteralExprSyntax.self) else {
                        return refuse("@Traced needs true or false for \(label)")
                    }
                    let isOn = boolean.literal.tokenKind == .keyword(.true)
                    switch label {
                    case "memoProbe": options.memoProbe = isOn
                    case "probeResult": options.probeResult = isOn
                    case "showArguments": options.showArguments = isOn
                    default: options.flow = isOn
                    }
                case "reads", "writes", "track":
                    guard let names = literals(value) else {
                        return refuse("@Traced needs a list of literal names for \(label)")
                    }
                    switch label {
                    case "reads": options.reads = names
                    case "writes": options.writes = names
                    default: options.track = names
                    }
                default: break
                }
            }
        }

        let parameters = readable(signature.parameterClause)
        let known = parameters.map(\.name)
        for name in options.reads + options.writes + options.track
        where !known.contains(name) && !(name == "self" && options.track.contains(name)) {
            return refuse("@Traced: the function has no parameter \(name)")
        }
        let name = options.name ?? qualified(function, in: context)
        let isAsync = signature.effectSpecifiers?.asyncSpecifier != nil
        let throwsClause = signature.effectSpecifiers?.throwsClause
        let isThrowing = throwsClause != nil

        var place = ""
        if let location = context.location(of: function, at: .afterLeadingTrivia, filePathMode: .filePath) {
            place = ", file: \(location.file.trimmedDescription), line: \(location.line.trimmedDescription)"
        }
        var more = ""
        if options.root != "false" {
            more += ", root: \(options.root)"
        }
        if options.tags != "[]" {
            more += ", tags: \(options.tags)"
        }
        let begin = isAsync ? "spanscopeBeginAsync" : "spanscopeBegin"
        let call = context.makeUniqueName("call")
        var lines = ["let \(call) = SpanscopeRuntime.\(begin)(\(quoted(name))\(place)\(more))"]

        // What is read before the body.
        var before: [String] = []
        let values = known.joined(separator: ", ")
        if let size = options.size {
            before.append("\(call).size((\(size.trimmedDescription))(\(values)))")
        }
        let isProbed = options.memoProbe || options.memoKey != nil
        if isProbed {
            let compared = options.memoKey.map { "(\($0.trimmedDescription))(\(values))" } ?? values
            let show = options.showArguments ? ", show: true" : ""
            before.append("\(call).arguments([\(compared)]\(show))")
        }
        let reads = options.flow && options.reads.isEmpty && options.writes.isEmpty
            ? known : options.reads
        var writes = options.writes
        if options.flow && options.reads.isEmpty && options.writes.isEmpty {
            writes = parameters.filter(\.isInout).map(\.name)
        }
        let isFlow = options.flow || !reads.isEmpty || !writes.isEmpty
        if !reads.isEmpty {
            before.append("\(call).flow(\(data(reads)))")
        }
        if !options.track.isEmpty {
            before.append("\(call).track([\(options.track.joined(separator: ", "))])")
        }
        if !before.isEmpty {
            lines.append("if \(call).isRecording {\n\(before.joined(separator: "\n"))\n}")
        }

        // What is read after it, whether it returned or threw.
        var after: [String] = []
        if !writes.isEmpty && (returns == nil || returns == "Void" || returns == "()") {
            after.append("\(call).flow(\(data(writes)), exit: true)")
        }
        if !options.track.isEmpty {
            after.append("\(call).track([\(options.track.joined(separator: ", "))], exit: true)")
        }

        let result = context.makeUniqueName("result")
        // A closure cannot say `rethrows`: it only `throws`, and `rethrowing` passes that on.
        let isRethrowing = throwsClause?.throwsSpecifier.tokenKind == .keyword(.rethrows)
        let thrown = isRethrowing ? "throws" : throwsClause?.trimmedDescription
        let effects = (isAsync ? "async " : "") + (thrown.map { "\($0) " } ?? "")
        // An opaque type cannot be written twice; the compiler finds it.
        let isOpaque = returns?.hasPrefix("some ") ?? false
        let header: String
        if let returns, !isOpaque {
            header = "() \(effects)-> \(returns) in"
        } else if returns == nil {
            header = "() \(effects)-> Void in"
        } else {
            header = "() \(effects)in"
        }
        let inner = "{ \(header)\n\(body.statements.description)\n}"
        let tried = isThrowing ? "try " : ""
        var failure: [String] = []
        if !writes.isEmpty {
            failure.append("\(call).flow(\(data(writes)), exit: true)")
        }
        if !options.track.isEmpty {
            failure.append("\(call).track([\(options.track.joined(separator: ", "))], exit: true)")
        }
        let run: String
        if isRethrowing {
            let wait = isAsync ? "await " : ""
            run = "try \(wait)\(call).rethrowing(\(inner), failed: {\n\(failure.joined(separator: "\n"))\n})"
        } else {
            run = isAsync ? "\(tried)await \(call).run(\(inner))" : "\(tried)\(inner)()"
        }

        let isVoid = returns == nil || returns == "Void" || returns == "()"
        var success = ["let \(isVoid ? "_: Void" : result.text) = \(run)"]
        if isProbed && options.probeResult && !isVoid {
            success.append("\(call).probeResult(\(result))")
        }
        if isFlow && !isVoid {
            let exits = writes.map { "(\(quoted($0)), \($0))" } + ["(\"result\", \(result))"]
            success.append("\(call).flow([\(exits.joined(separator: ", "))], exit: true)")
        }
        success += after
        success.append("\(call).end()")
        if !isVoid {
            success.append("return \(result)")
        }
        if isThrowing && !isRethrowing {
            failure.append("\(call).fail()")
            failure.append("throw error")
            // A typed `do` keeps the type of the errors that the function declares.
            let type = throwsClause?.type?.trimmedDescription
            let clause = type.map { "do throws(\($0)) {" } ?? "do {"
            lines.append(
                "\(clause)\n\(success.joined(separator: "\n"))\n} catch {\n\(failure.joined(separator: "\n"))\n}")
        } else {
            lines += success
        }
        return lines.map { CodeBlockItemSyntax("\(raw: $0)") }
    }

    private static func literal(_ expression: ExprSyntax) -> String? {
        expression.as(StringLiteralExprSyntax.self)?.representedLiteralValue
    }

    private static func literals(_ expression: ExprSyntax) -> [String]? {
        guard let array = expression.as(ArrayExprSyntax.self) else { return nil }
        let found = array.elements.compactMap { literal($0.expression) }
        return found.count == array.elements.count ? found : nil
    }

    private static func quoted(_ text: String) -> String {
        StringLiteralExprSyntax(content: text).trimmedDescription
    }

    private static func data(_ names: [String]) -> String {
        "[" + names.map { "(\(quoted($0)), \($0))" }.joined(separator: ", ") + "]"
    }

    /// The parameters with a name, apart from closures, which cannot be kept.
    private static func readable(_ clause: FunctionParameterClauseSyntax) -> [Parameter] {
        clause.parameters.compactMap { parameter in
            let name = (parameter.secondName ?? parameter.firstName).text
            if name == "_" {
                return nil
            }
            var type = parameter.type
            var isInout = false
            if let attributed = type.as(AttributedTypeSyntax.self) {
                isInout = attributed.specifiers.contains { $0.trimmedDescription == "inout" }
                if attributed.attributes.trimmedDescription.contains("@autoclosure") {
                    return nil
                }
                type = attributed.baseType
            }
            if type.is(FunctionTypeSyntax.self) {
                return nil
            }
            return Parameter(name: name, isInout: isInout)
        }
    }

    private static func qualified(
        _ function: FunctionDeclSyntax, in context: some MacroExpansionContext
    ) -> String {
        var names = [function.name.text]
        for outer in context.lexicalContext {
            if let type = outer.asProtocol(NamedDeclSyntax.self) {
                names.insert(type.name.text, at: 0)
            } else if let extended = outer.as(ExtensionDeclSyntax.self) {
                names.insert(extended.extendedType.trimmedDescription, at: 0)
            }
        }
        return names.joined(separator: ".")
    }
}
