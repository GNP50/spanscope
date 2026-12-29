import Foundation
import Spanscope

@Traced(flow: true)
func reserveStock(_ order: [Double]) -> [Double] {
    Thread.sleep(forTimeInterval: 0.004)
    return order.map { $0 + 1 }
}

@Traced(flow: true)
func computeTaxes(_ order: [Double]) -> [Double] {
    Thread.sleep(forTimeInterval: 0.003)
    return order.map { $0 * 0.2 }
}

// Use reads and writes to name the data yourself; an `inout` parameter is read and written.
@Traced(flow: true)
func writeInvoice(_ stock: [Double], _ taxes: [Double]) -> Double {
    Thread.sleep(forTimeInterval: 0.001)
    return zip(stock, taxes).map(+).reduce(0, +)
}

@Traced(root: true)
func run(_ order: [Double]) {
    let stock = reserveStock(order)
    let taxes = computeTaxes(order)
    _ = writeInvoice(stock, taxes)
}

for number in 0..<12 {
    run([Double(number), Double(number * 10), 7])
}
