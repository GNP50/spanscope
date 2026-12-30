// The scenarios of conformance/scenarios/, written the usual way for Swift.
import Foundation
@_spi(Testing) import Spanscope

func advance(_ nanoseconds: Int) {
    SpanscopeTesting.advance(UInt64(nanoseconds))
}

struct Expected: Error {}

@Traced(name: "run", root: true)
func nested() {
    advance(100)
    for _ in 0..<3 {
        nestedParse()
    }
    withSpan("report") { advance(400) }
    advance(7)
}

@Traced(name: "parse", tags: ["text", "cpu"])
func nestedParse() {
    advance(200)
    nestedToken()
    nestedToken()
}

@Traced(name: "token")
func nestedToken() {
    advance(50)
}

@Traced(name: "run", root: true)
func recursion() {
    recursionVisit(40)
    recursionVisit(2)
}

@Traced(name: "visit")
func recursionVisit(_ depth: Int) {
    advance(10)
    if depth > 1 {
        recursionVisit(depth - 1)
    }
    advance(1)
}

func errors() {
    try? errorsRun(isCaught: true)
    try? errorsRun(isCaught: false)
}

@Traced(name: "run", root: true)
func errorsRun(isCaught: Bool) throws {
    advance(10)
    do {
        try errorsOuter()
    } catch {
        if !isCaught {
            throw error
        }
    }
    advance(10)
}

@Traced(name: "outer")
func errorsOuter() throws {
    advance(20)
    try errorsInner()
    advance(1_000)
}

@Traced(name: "inner")
func errorsInner() throws {
    advance(30)
    throw Expected()
}

func metrics() {
    for number in 0..<3 {
        metricsRun(number)
    }
}

@Traced(name: "run", root: true)
func metricsRun(_ number: Int) {
    Spanscope.metric("rows", Double(10 * number))
    Spanscope.metric("ratio", 0.5)
    Spanscope.metric("invalid", .nan)
    Spanscope.attribute("source", "csv")
    Spanscope.attribute("città", "Milano")
    metricsInside()
    Spanscope.outcome(number == 0 ? "empty" : "ok")
    advance(10)
}

@Traced(name: "inside")
func metricsInside() {
    advance(10)
    Spanscope.metric("ratio", 0.75)
    Spanscope.attribute("long", String(repeating: "x", count: 5_000))
}

@Traced(name: "run", root: true)
func growth() {
    for size in [8, 16, 32, 64, 128, 256] {
        for _ in 0..<3 {
            growthSearch(size)
        }
    }
}

@Traced(name: "search", size: { (size: Int) in size })
func growthSearch(_ size: Int) {
    advance(100 * size * size)
}

@Traced(name: "run", root: true)
func repeated() {
    for call in 0..<30 {
        _ = repeatedEta(1.5, call % 3)
    }
}

@Traced(name: "eta", memoProbe: true, probeResult: true)
func repeatedEta(_ length: Double, _ rate: Int) -> Double {
    advance(1_000)
    return length * Double(rate)
}

@Traced(name: "run", root: true)
func inconsistent() {
    for call in 0..<20 {
        _ = inconsistentNextID("order", call)
    }
}

@Traced(name: "next_id", probeResult: true, memoKey: { (kind: String, _: Int) in kind })
func inconsistentNextID(_ kind: String, _ counter: Int) -> String {
    advance(1_000)
    return "\(kind)-\(counter)"
}

func numbers(_ start: Int) -> [Double] {
    (0..<8).map { Double(start * 10 + $0) }
}

func parallel() {
    for number in 1..<13 {
        parallelRun(numbers(number))
    }
}

@Traced(name: "run", root: true)
func parallelRun(_ order: [Double]) {
    advance(10)
    let stock = parallelStock(order)
    let rates = parallelRates(order)
    _ = parallelCombine(stock, rates)
    advance(10)
}

@Traced(name: "stock", flow: true)
func parallelStock(_ order: [Double]) -> [Double] {
    advance(4_000)
    return order.map { $0 + 1 }
}

@Traced(name: "rates", flow: true)
func parallelRates(_ order: [Double]) -> [Double] {
    advance(3_000)
    return order.map { $0 * 2 }
}

@Traced(name: "combine", flow: true)
func parallelCombine(_ stock: [Double], _ rates: [Double]) -> [Double] {
    advance(1_000)
    return zip(stock, rates).map(*)
}

func conflict() {
    for number in 1..<13 {
        var totals = numbers(number)
        conflictRun(&totals)
    }
}

@Traced(name: "run", root: true)
func conflictRun(_ totals: inout [Double]) {
    conflictAdd(&totals)
    conflictScale(&totals)
}

@Traced(name: "add", flow: true)
func conflictAdd(_ totals: inout [Double]) {
    advance(2_000)
    for at in totals.indices {
        totals[at] += 1
    }
}

@Traced(name: "scale", flow: true)
func conflictScale(_ totals: inout [Double]) {
    advance(2_000)
    for at in totals.indices {
        totals[at] *= 3
    }
}

@Traced(name: "run", root: true)
func threads() {
    advance(100)
    for _ in 0..<2 {
        let handoff = Spanscope.propagate()
        let done = DispatchSemaphore(value: 0)
        let thread = Thread {
            handoff.run { threadsLoad() }
            done.signal()
        }
        thread.start()
        done.wait()
        handoff.join()
        advance(50)
    }
}

@Traced(name: "load")
func threadsLoad() {
    advance(300)
}

/// Lets two tasks go on one at a time, in the order in which they stopped.
actor Turns {
    private var waiting: [CheckedContinuation<Void, Never>] = []
    private var stops = 0
    private var watcher: CheckedContinuation<Void, Never>?

    func pause() async {
        await withCheckedContinuation { continuation in
            waiting.append(continuation)
            stopped()
        }
    }

    func stopped() {
        if let watcher {
            self.watcher = nil
            watcher.resume()
        } else {
            stops += 1
        }
    }

    func untilStopped() async {
        if stops > 0 {
            stops -= 1
        } else {
            await withCheckedContinuation { watcher = $0 }
        }
    }

    func resumeNext() -> Bool {
        if waiting.isEmpty {
            return false
        }
        waiting.removeFirst().resume()
        return true
    }
}

@Traced(name: "run", root: true)
func asyncInterleaved() async {
    advance(10)
    let turns = Turns()
    async let first: Void = interleavedStep(1, turns)
    await turns.untilStopped()
    async let second: Void = interleavedStep(2, turns)
    await turns.untilStopped()
    while await turns.resumeNext() {
        await turns.untilStopped()
    }
    _ = await (first, second)
    Spanscope.join()
    advance(10)
}

@Traced(name: "load")
func interleavedLoad(_ steps: Int, _ turns: Turns) async {
    advance(100)
    for _ in 0..<steps {
        await turns.pause()
        interleavedParse()
    }
}

/// Tells that the load has ended, after its call.
func interleavedStep(_ steps: Int, _ turns: Turns) async {
    await interleavedLoad(steps, turns)
    await turns.stopped()
}

@Traced(name: "parse")
func interleavedParse() {
    advance(40)
}

@Traced(name: "run", root: true)
func cancelled() async {
    advance(10)
    let (waiting, isWaiting) = AsyncStream.makeStream(of: Void.self)
    let task = Task { try await cancelledWait(isWaiting) }
    for await _ in waiting { break }
    advance(500)
    task.cancel()
    _ = await task.result
    Spanscope.join()
    advance(10)
}

@Traced(name: "wait")
func cancelledWait(_ isWaiting: AsyncStream<Void>.Continuation) async throws {
    advance(100)
    isWaiting.yield()
    try await Task.sleep(for: .seconds(3600))
}

/// Followed from call to call.
@Tracked(id: "id")
final class Cart {
    let id: Int
    var items: [Int]
    var total = 0

    init(_ id: Int) {
        self.id = id
        items = [id, 20, 30]
    }
}

func objects() {
    for _ in 0..<2 {
        objectsRun([Cart(7), Cart(8)])
    }
}

@Traced(name: "run", root: true)
func objectsRun(_ carts: [Cart]) {
    for cart in carts {
        _ = objectsAudit(cart)
        objectsReprice(cart)
        objectsReprice(cart)
        _ = objectsAudit(cart)
    }
}

@Traced(name: "reprice", track: ["cart"])
func objectsReprice(_ cart: Cart) {
    advance(200)
    cart.total = cart.items.reduce(0, +)
}

@Traced(name: "audit", track: ["cart"])
func objectsAudit(_ cart: Cart) -> Bool {
    advance(100)
    return cart.total > 0
}

let squares = Memo<Int, Int>("square", maxEntries: 2)

@Traced(name: "run", root: true)
func memo() {
    print([1, 1, 2, 3, 3, 2, 1].map(memoSquare).reduce(0, +))
}

@Traced(name: "square")
func memoSquare(_ value: Int) -> Int {
    squares.value(for: value) {
        advance(1_000)
        return value * value
    }
}

func sampling() {
    for _ in 0..<40 {
        samplingRun()
    }
}

@Traced(name: "run", root: true)
func samplingRun() {
    advance(10)
    samplingInside()
}

@Traced(name: "inside")
func samplingInside() {
    advance(10)
}

func disabled() {
    print(disabledRun(Array(1...10)))
}

@Traced(name: "run", root: true, size: { (values: [Int]) in values.count }, memoProbe: true, probeResult: true)
func disabledRun(_ values: [Int]) -> Int {
    Spanscope.metric("values", Double(values.count))
    return values.map(disabledSquare).reduce(0, +)
}

let disabledSquares = Memo<Int, Int>("square")

@Traced(name: "square", flow: true)
func disabledSquare(_ value: Int) -> Int {
    disabledSquares.value(for: value) { value * value }
}

@main
struct Scenarios {
    static func main() async throws {
        try Spanscope.initialize(subtractOverhead: false, program: "conformance")
        switch CommandLine.arguments[1] {
        case "nested": nested()
        case "recursion": recursion()
        case "errors": errors()
        case "metrics": metrics()
        case "growth": growth()
        case "repeated": repeated()
        case "inconsistent": inconsistent()
        case "parallel": parallel()
        case "conflict": conflict()
        case "threads": threads()
        case "async_interleaved": await asyncInterleaved()
        case "cancelled": await cancelled()
        case "objects": objects()
        case "memo": memo()
        case "sampling": sampling()
        case "disabled": disabled()
        default: fatalError("no such scenario")
        }
        try Spanscope.flush()
    }
}
