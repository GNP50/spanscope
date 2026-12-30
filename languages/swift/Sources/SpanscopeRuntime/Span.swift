/// Measures a block.
///
///     let rows = try withSpan("parse") { try parse(text) }
///
/// One name is one place in the profile. With `root` each pass is a run of its own, and
/// `size` tells how large the input is, to see how the time grows with it.
public func withSpan<T, E: Error>(
    _ name: StaticString, root: Bool = false, tags: [String] = [], size: Int? = nil,
    file: StaticString = #filePath, line: UInt = #line, _ body: () throws(E) -> T
) throws(E) -> T {
    let call = spanscopeBegin(name, file: file, line: line, root: root, tags: tags)
    if let size {
        call.size(size)
    }
    do throws(E) {
        let result = try body()
        call.end()
        return result
    } catch {
        call.fail()
        throw error
    }
}

/// Measures a block with an `await`. Tasks that it starts belong to it.
public nonisolated(nonsending) func withSpan<T, E: Error>(
    _ name: StaticString, root: Bool = false, tags: [String] = [], size: Int? = nil,
    file: StaticString = #filePath, line: UInt = #line,
    _ body: nonisolated(nonsending) () async throws(E) -> T
) async throws(E) -> T {
    let call = spanscopeBeginAsync(name, file: file, line: line, root: root, tags: tags)
    if let size {
        call.size(size)
    }
    do throws(E) {
        let result = try await call.run(body)
        call.end()
        return result
    } catch {
        call.fail()
        throw error
    }
}
