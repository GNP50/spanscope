import Foundation
import Spanscope
import Testing

private struct Wrong: Error, Equatable { var number: Int }

@Traced private func double(_ value: Int) -> Int { value * 2 }
@Traced private func nothing() {}
@Traced private func first<T>(of values: [T]) -> T? { values.first }
@Traced private func some(_ value: Int) -> some CustomStringConvertible { value }
@Traced private func fails(_ number: Int) throws(Wrong) -> Int { throw Wrong(number: number) }
@Traced private func failsLater(_ number: Int) async throws(Wrong) -> Int {
    await Task.yield()
    throw Wrong(number: number)
}
@Traced private func several(_ value: Int) -> String {
    if value > 0 {
        return "positive"
    }
    let text = "not positive"
    return text
}
@Traced private func apply(_ transform: (Int) -> Int, to value: Int) -> Int { transform(value) }
@Traced private func increase(_ value: inout Int) { value += 1 }
@Traced(size: { (rows: [Int], _: Int) in rows.count }, memoProbe: true, probeResult: true, showArguments: true)
private func total(_ rows: [Int], times: Int) -> Int { rows.reduce(0, +) * times }
@Traced private func countdown(_ from: Int) -> Int { from == 0 ? 0 : countdown(from - 1) }

private struct Counter {
    var count = 0
    @Traced mutating func add() { count += 1 }
}

private actor Store {
    private var items: [Int] = []
    @Traced func add(_ item: Int) async -> Int {
        items.append(item)
        await Task.yield()
        return items.count
    }
    @Traced func count() -> Int { items.count }
}

@Tracked(id: "id", ignore: ["cache"])
private final class Basket {
    let id = 1
    var total = 0
    var cache = 0
}

@Traced(track: ["basket"]) private func fill(_ basket: Basket) { basket.total += 5 }
@Traced(track: ["basket"]) private func peek(_ basket: Basket) { basket.cache += 1 }

@Traced(name: "outlives.child") private func child() {}

// A `rethrows` function compiles with `@Traced`, synchronous or not.
@Traced func applied<T>(_ work: () throws -> T) rethrows -> T { try work() }

@Traced func waited<T: Sendable>(_ work: @Sendable () async throws -> T) async rethrows -> T {
    try await work()
}

private struct Refusal: Error {}

private let output = FileManager.default.temporaryDirectory
    .appendingPathComponent("spanscope-tests-\(ProcessInfo.processInfo.processIdentifier).json")

/// The settings are made once, before the first span of the process.
private let configured: Void = {
    try! Spanscope.initialize(output: output.path, overwrite: true, program: "tests")
}()

private func profile() throws -> [String: Any] {
    try Spanscope.flush()
    let data = try Data(contentsOf: output)
    return try JSONSerialization.jsonObject(with: data) as! [String: Any]
}

/// Calls of all chains that end in a span of this name.
private func calls(_ name: String, in profile: [String: Any]) -> Int {
    let spans = profile["spans"] as! [[String: Any]]
    let ids = Set(spans.filter { $0["name"] as! String == name }.map { $0["id"] as! Int })
    let chains = profile["chains"] as! [[String: Any]]
    return chains.filter { ids.contains(($0["path"] as! [Int]).last!) }
        .reduce(0) { $0 + ($1["count"] as! Int) }
}

/// The names from the outermost to the innermost, of every chain.
private func paths(in profile: [String: Any]) -> Set<[String]> {
    let spans = profile["spans"] as! [[String: Any]]
    let names = Dictionary(uniqueKeysWithValues: spans.map { ($0["id"] as! Int, $0["name"] as! String) })
    return Set((profile["chains"] as! [[String: Any]]).map { ($0["path"] as! [Int]).map { names[$0]! } })
}

private func dropped(in profile: [String: Any]) -> Int {
    ((profile["meta"] as! [String: Any])["capture"] as! [String: Any])["dropped_records"] as! Int
}

@Suite(.serialized) struct TracingTests {
    init() { _ = configured }

    @Test func valuesAndErrorsAreThoseOfTheFunction() async throws {
        #expect(double(4) == 8)
        nothing()
        #expect(first(of: ["a"]) == "a")
        #expect(some(3).description == "3")
        #expect(several(1) == "positive" && several(0) == "not positive")
        #expect(apply({ $0 + 1 }, to: 1) == 2)
        var value = 1
        increase(&value)
        #expect(value == 2)
        #expect(throws: Wrong(number: 7)) { try fails(7) }
        await #expect(throws: Wrong(number: 8)) { try await failsLater(8) }
        #expect(total([1, 2], times: 3) == 9 && total([1, 2], times: 3) == 9)
        #expect(countdown(5) == 0)
        var counter = Counter()
        counter.add()
        #expect(counter.count == 1)
        let store = Store()
        #expect(await store.add(1) == 1)
        #expect(await store.count() == 1)
        let found = try profile()
        #expect(calls("countdown", in: found) == 6)
        #expect(calls("Counter.add", in: found) == 1)
        #expect(calls("Store.add", in: found) == 1)
        #expect(calls("total", in: found) == 2)
        #expect(dropped(in: found) == 0)
    }

    @Test func tasksBelongToTheCallThatStartsThem() async throws {
        await withSpan("tasks.run", root: true) {
            async let one: Void = child()
            await one
            await withTaskGroup(of: Void.self) { group in
                for _ in 0..<50 {
                    group.addTask {
                        await withSpan("tasks.part") {
                            await Task.yield()
                            _ = withSpan("tasks.inner") { 1 }
                        }
                    }
                }
            }
            Spanscope.join()
            Spanscope.metric("parts", 50)
        }
        let found = try profile()
        #expect(calls("tasks.part", in: found) == 50)
        #expect(paths(in: found).contains(["tasks.run", "tasks.part", "tasks.inner"]))
        #expect(paths(in: found).contains(["tasks.run", "outlives.child"]))
        #expect(dropped(in: found) == 0)
    }

    @Test func workThatOutlivesItsCallerIsOnItsOwn() async throws {
        let (stream, goOn) = AsyncStream.makeStream(of: Void.self)
        let task = await withSpan("outlives.run") {
            await Task.yield()
            return Task {
                for await _ in stream { break }
                _ = withSpan("outlives.late") { 1 }
            }
        }
        goOn.yield()
        await task.value
        let found = try profile()
        #expect(paths(in: found).contains(["outlives.late"]))
        #expect(dropped(in: found) == 0)
    }

    @Test func threadsWithAHandoffAndManyAtOnce() throws {
        withSpan("threads.run", root: true) {
            let handoff = Spanscope.propagate()
            let done = DispatchSemaphore(value: 0)
            Thread {
                handoff.run { _ = withSpan("threads.work") { 1 } }
                done.signal()
            }.start()
            done.wait()
            handoff.join()
        }
        // More events than the blocks hold, from several threads.
        DispatchQueue.concurrentPerform(iterations: 8) { _ in
            for index in 0..<20_000 {
                withSpan("threads.many") {
                    if index % 1000 == 0 {
                        Spanscope.attribute("long", String(repeating: "x", count: 100_000))
                    }
                }
            }
        }
        let found = try profile()
        #expect(paths(in: found).contains(["threads.run", "threads.work"]))
        #expect(calls("threads.many", in: found) == 160_000)
        #expect(dropped(in: found) == 0)
    }

    @Test func trackedObjectsShowTheirChanges() throws {
        let basket = Basket()
        fill(basket)
        peek(basket)
        let found = try profile()
        let objects = found["objects"] as! [String: Any]
        let instances = objects["instances"] as! [[String: Any]]
        let changed = instances.flatMap { $0["calls"] as! [[String: Any]] }
            .reduce(0) { $0 + ($1["changed_calls"] as! Int) }
        // The ignored property does not count.
        #expect(changed == 1)
    }

    @Test func cachesCountAndVerify() async throws {
        let squares = Memo<Int, Int>("tests.squares", maxEntries: 2)
        for value in [1, 1, 2, 3, 3] {
            #expect(squares.value(for: value) { value * value } == value * value)
        }
        let stats = squares.stats
        #expect(stats.hits == 1 && stats.misses == 4 && stats.inserts == 2 && stats.entries == 2)
        #expect(await squares.value(for: 9) { await Task.yield(); return 81 } == 81)
        #expect(squares.clear() == 2)
        let stale = Memo<Int, Int>("tests.stale")
        var counter = 0
        func next() -> Int {
            counter += 1
            return counter
        }
        #expect(try stale.verified(for: 1, next) == 1)
        #expect(throws: MemoVerifyError.self) { try stale.verified(for: 1, next) }
        #expect(stale.stats.verifyFailures == 1)
        let cleared = Memo<Int, Int>("tests.cleared", maxEntries: 1, clearWhenFull: true)
        _ = cleared.value(for: 1) { 1 }
        _ = cleared.value(for: 2) { 2 }
        #expect(cleared.stats.evictions == 1 && cleared.stats.entries == 1)
    }

    @Test func settingsCannotComeLate() throws {
        _ = withSpan("late") { 1 }
        #expect(throws: Spanscope.AlreadyStarted.self) { try Spanscope.initialize() }
    }

    @Test func rethrowingFunctionsPassTheirResultsAndErrorsOn() async {
        _ = configured
        #expect(applied { 2 } == 2)
        #expect(throws: Refusal.self) { try applied { throw Refusal() } }
        #expect(await waited { 3 } == 3)
        await #expect(throws: Refusal.self) {
            try await waited { () async throws -> Int in throw Refusal() }
        }
    }
}
