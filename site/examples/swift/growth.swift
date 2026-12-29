import Spanscope

@Traced(size: { (items: [Int]) in items.count })
func unique(_ items: [Int]) -> [Int] {
    var seen: [Int] = []
    for (at, item) in items.enumerated() where !seen.contains(item + at) {
        seen.append(item + at)
    }
    return seen
}

@Traced(root: true)
func run() {
    for size in [500, 1000, 2000, 4000, 8000] {
        for _ in 0..<3 {
            _ = unique(Array(repeating: 0, count: size))
        }
    }
}

run()
