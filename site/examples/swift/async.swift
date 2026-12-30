import Spanscope

@Traced(root: true)
func run() async throws {
    async let first = download(1)
    async let second = download(2)
    _ = try await (first, second)
    Spanscope.join()  // the call has waited for its tasks
}

// Swift does not show when it is suspended: it has a total time, and no self time.
@Traced
func download(_ page: Int) async throws -> Int {
    try await Task.sleep(for: .milliseconds(10))
    return page
}

try await run()
