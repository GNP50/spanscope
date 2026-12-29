import SwiftSyntaxMacros
import SwiftSyntaxMacrosTestSupport
import XCTest

@testable import SpanscopeMacros

private let macros: [String: Macro.Type] = ["Traced": TracedMacro.self, "Tracked": TrackedMacro.self]

final class MacroTests: XCTestCase {
    private func refused(_ code: String, _ expected: String, _ message: String, line: UInt = #line) {
        assertMacroExpansion(
            code, expandedSource: expected,
            diagnostics: [DiagnosticSpec(message: message, line: 1, column: 1)],
            macros: macros, line: line)
    }

    func testOnlyFunctionsWithABody() {
        refused(
            "@Traced func later()", "func later()",
            "@Traced measures functions with a body; use withSpan elsewhere")
    }

    func testNoFunctionThatNeverReturns() {
        refused(
            "@Traced func stop() -> Never { fatalError() }",
            """
            func stop() -> Never {
                fatalError()
            }
            """,
            "@Traced cannot measure a function that never returns")
    }

    func testNamesMustBeParameters() {
        refused(
            #"@Traced(track: ["cart"]) func f(_ basket: Basket) {}"#,
            "func f(_ basket: Basket) {}", "@Traced: the function has no parameter cart")
    }

    func testTrackedWritesTheIdentity() {
        assertMacroExpansion(
            #"""
            @Tracked(id: "id", ignore: ["cache"])
            final class Cart {}
            """#,
            expandedSource: #"""
                final class Cart {}

                extension Cart: SpanscopeRuntime.SpanscopeTracked {
                    static var spanscopeID: String? {
                        "id"
                    }
                    static var spanscopeIgnored: [String] {
                        ["cache"]
                    }
                }
                """#,
            macros: macros)
    }
}
