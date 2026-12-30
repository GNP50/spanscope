// The cost of one call: the median of 9 rounds of 20,000 calls, less that of the same calls
// without a span. `swift run -c release Overhead`, and with SPANSCOPE_ENABLED=0 when off.
import Foundation
import Spanscope

let rounds = 9
let calls = 20_000

@inline(never) func plain(_ value: Int) -> Int { value &+ 1 }
@inline(never) @Traced func traced(_ value: Int) -> Int { value &+ 1 }
@inline(never) func block(_ value: Int) -> Int { withSpan("block") { value &+ 1 } }
@inline(never) @Traced(memoProbe: true) func probed(_ value: Int) -> Int { value &+ 1 }
@inline(never) func plainAsync(_ value: Int) async -> Int { value &+ 1 }
@inline(never) @Traced func tracedAsync(_ value: Int) async -> Int { value &+ 1 }

func median(_ body: () -> Int) -> Double {
    var found: [Double] = []
    var sum = 0
    for _ in 0..<rounds {
        let start = DispatchTime.now().uptimeNanoseconds
        for index in 0..<calls {
            sum &+= body() &+ index
        }
        found.append(Double(DispatchTime.now().uptimeNanoseconds - start) / Double(calls))
    }
    precondition(sum != 0)
    return found.sorted()[rounds / 2]
}

// Away from the main actor: a call from there would hop to another thread and back.
@concurrent func median(_ body: @Sendable () async -> Int) async -> Double {
    var found: [Double] = []
    var sum = 0
    for _ in 0..<rounds {
        let start = DispatchTime.now().uptimeNanoseconds
        for index in 0..<calls {
            sum &+= await body() &+ index
        }
        found.append(Double(DispatchTime.now().uptimeNanoseconds - start) / Double(calls))
    }
    precondition(sum != 0)
    return found.sorted()[rounds / 2]
}

@main
struct Overhead {
    static func main() async throws {
        try? Spanscope.initialize(output: "/dev/null", overwrite: true)
        let base = median { plain(1) }
        func report(_ name: String, _ cost: Double) {
            print("\(name): \(String(format: "%.0f", cost)) ns")
        }
        report("@Traced", median { traced(1) } - base)
        report("withSpan", median { block(1) } - base)
        report("@Traced(memoProbe: true)", median { probed(1) } - base)
        let baseAsync = await median { await plainAsync(1) }
        report("@Traced async", await median { await tracedAsync(1) } - baseAsync)
        report(
            "@Traced inside of an async call",
            await withSpan("run", root: true) {
                await Task.yield()
                return median { traced(1) } - base
            })
    }
}
