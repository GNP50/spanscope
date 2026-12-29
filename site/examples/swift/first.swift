import Spanscope

@Traced(root: true)
func run(_ lines: [String]) -> Int {
    let numbers = withSpan("parse") { lines.compactMap { Int($0) } }
    Spanscope.metric("lines", Double(lines.count))
    return addUp(numbers)
}

@Traced
func addUp(_ numbers: [Int]) -> Int {
    numbers.reduce(0, +)
}

print(run(["10", "20", "12"]))
