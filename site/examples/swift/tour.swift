// The program behind the live report: a shop that handles orders.
import Foundation
import Spanscope

let countries = ["IT", "FR", "DE"]

@Tracked(id: "number")
final class Cart {
    let number: Int
    var prices: [Double] = []
    var total = 0.0

    init(number: Int) {
        self.number = number
    }
}

@Traced(root: true)
func handleOrder(_ number: Int) {
    let items = 250 << (number % 6)
    let country = countries[number % 3]
    Spanscope.metric("items", Double(items))
    Spanscope.attribute("country", country)
    let cart = Cart(number: number % 4)
    cart.prices = unique(Array(0..<items)).prefix(8).map { Double($0 + number) }
    addUp(cart)
    _ = shippingCost(country)
    let stock = reserveStock(cart.prices)
    let taxes = computeTaxes(cart.prices)
    _ = writeInvoice(stock, taxes)
    Spanscope.outcome(number % 10 == 9 ? "refused" : "paid")
}

@Traced(size: { (codes: [Int]) in codes.count })
func unique(_ codes: [Int]) -> [Int] {
    var seen: [Int] = []
    for code in codes where !seen.contains(code) {
        seen.append(code)
    }
    return seen
}

@Traced(track: ["cart"])
func addUp(_ cart: Cart) {
    for price in cart.prices {
        cart.total += price
    }
}

@Traced(memoProbe: true, probeResult: true)
func shippingCost(_ country: String) -> Int {
    Thread.sleep(forTimeInterval: 0.001)
    return country.count
}

@Traced(flow: true)
func reserveStock(_ prices: [Double]) -> [Double] {
    Thread.sleep(forTimeInterval: 0.004)
    return prices.map { $0 + 1 }
}

@Traced(flow: true)
func computeTaxes(_ prices: [Double]) -> [Double] {
    Thread.sleep(forTimeInterval: 0.003)
    return prices.map { $0 * 0.2 }
}

@Traced(flow: true)
func writeInvoice(_ stock: [Double], _ taxes: [Double]) -> Double {
    Thread.sleep(forTimeInterval: 0.001)
    return zip(stock, taxes).map(+).reduce(0, +)
}

for number in 0..<60 {
    handleOrder(number)
}
