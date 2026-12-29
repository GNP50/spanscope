import Foundation
import SpanscopeRuntime

/// `spanscope-cli report profile.json`, with the arguments of `cargo spanscope`.
var arguments = Array(CommandLine.arguments.dropFirst())
guard arguments.first == "report" else {
    print("usage: spanscope-cli report <profile.json> [options]; `report --help` lists them")
    exit(arguments.first == "--help" ? 0 : 2)
}
arguments.removeFirst()
let outcome = Spanscope.report(arguments)
if !outcome.output.isEmpty {
    print(outcome.output, terminator: outcome.output.hasSuffix("\n") ? "" : "\n")
}
if !outcome.errors.isEmpty {
    FileHandle.standardError.write(Data(outcome.errors.utf8))
}
exit(outcome.success ? 0 : 1)
