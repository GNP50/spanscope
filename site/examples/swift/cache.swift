import Foundation
import Spanscope

// The key holds everything that the result depends on.
struct Parcel: Hashable {
    let country: String
    let kilograms: Double
}

let costs = Memo<Parcel, Double>("shippingCost", maxEntries: 1000)

@Traced
func shippingCost(_ parcel: Parcel) -> Double {
    costs.value(for: parcel) {
        Thread.sleep(forTimeInterval: 0.001)  // a slow lookup
        return Double(parcel.country.count) * parcel.kilograms
    }
}

@Traced(root: true)
func run() {
    for order in 0..<60 {
        _ = shippingCost(Parcel(country: ["IT", "FR", "DE"][order % 3], kilograms: 2))
    }
}

run()
