import Spanscope

try Spanscope.initialize(
    output: "checkout.json",
    sampleRate: 0.5,  // half of the runs
    version: "1.4.0")

for _ in 0..<10 {
    withSpan("run", root: true) {}
}
try Spanscope.flush()  // reports errors
