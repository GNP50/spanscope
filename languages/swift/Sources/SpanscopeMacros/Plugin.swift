import SwiftCompilerPlugin
import SwiftSyntaxMacros

@main
struct SpanscopePlugin: CompilerPlugin {
    let providingMacros: [Macro.Type] = [TracedMacro.self, TrackedMacro.self]
}
