import Foundation
import Spanscope

@Traced(root: true)
func run() {
    for order in 0..<60 {
        _ = shippingCost(to: ["IT", "FR", "DE"][order % 3], kilograms: 2)
    }
}

// The parameters are what the results are compared by; with probeResult the results too.
@Traced(memoProbe: true, probeResult: true)
func shippingCost(to country: String, kilograms: Double) -> Double {
    Thread.sleep(forTimeInterval: 0.001)  // a slow lookup
    return Double(country.count) * kilograms
}

run()
