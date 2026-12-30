# spanscope for Swift

Find out which functions make a program slow, and why.

```swift
import Spanscope

@Traced(root: true)
func run(_ rows: [String]) -> [Int] {
    let parsed = withSpan("parse") { rows.compactMap { Int($0) } }
    Spanscope.metric("rows", Double(rows.count))
    return parsed
}
```

The profile is written when the program ends. Open it with:

```sh
swift run spanscope-cli report spanscope.json --open
```

| Question | How to ask |
| --- | --- |
| Where does the time go? | `@Traced`, `withSpan("name") { }` |
| Do the same arguments come back? | `@Traced(memoProbe: true)`, then `Memo` |
| Does it get slower with larger input? | `@Traced(size: { (rows: [Row]) in rows.count })` |
| Which calls could run at the same time? | `@Traced(flow: true)` |
| Which function changes an object? | `@Traced(track: ["cart"])`, with `@Tracked(id: "number")` |

Works with async code, actors, tasks, threads, and queues. Swift 6.2 or later, on Linux with
glibc and macOS 13 or later. The module `SpanscopeRuntime` is the same without the macros, and
builds much faster.

The package links a compiled library. To build it, run `python3 scripts/build_swift.py` in a
clone of the repository; that needs Rust 1.85 and Python 3.
More in the [documentation](https://gnp50.github.io/spanscope/languages/swift/).

Licensed under MIT or Apache-2.0, at your option.
