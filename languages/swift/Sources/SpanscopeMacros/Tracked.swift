import SwiftDiagnostics
import SwiftSyntax
import SwiftSyntaxBuilder
import SwiftSyntaxMacros

public struct TrackedMacro: ExtensionMacro {
    public static func expansion(
        of node: AttributeSyntax, attachedTo declaration: some DeclGroupSyntax,
        providingExtensionsOf type: some TypeSyntaxProtocol, conformingTo protocols: [TypeSyntax],
        in context: some MacroExpansionContext
    ) throws -> [ExtensionDeclSyntax] {
        var members: [String] = []
        if case .argumentList(let arguments) = node.arguments {
            for argument in arguments {
                let value = argument.expression.trimmedDescription
                if argument.label?.text == "id" && value != "nil" {
                    members.append("static var spanscopeID: String? { \(value) }")
                } else if argument.label?.text == "ignore" {
                    members.append("static var spanscopeIgnored: [String] { \(value) }")
                }
            }
        }
        // Public, so that a public type can conform.
        let isPublic = declaration.modifiers.contains { $0.name.text == "public" || $0.name.text == "open" }
        let access = isPublic ? "public " : ""
        let body = members.map { "    \(access)\($0)" }.joined(separator: "\n")
        let code: DeclSyntax =
            "extension \(type.trimmed): SpanscopeRuntime.SpanscopeTracked {\n\(raw: body)\n}"
        return code.as(ExtensionDeclSyntax.self).map { [$0] } ?? []
    }
}
