package flow

import io.github.gnp50.spanscope.Trace

fun main() = repeat(12) { run(listOf(it.toDouble(), it * 10.0, 7.0)) }

@Trace(root = true)
fun run(order: List<Double>) {
    val stock = reserveStock(order)
    val taxes = computeTaxes(order)
    writeInvoice(stock, taxes)
}

// It reads its arguments and changes nothing. If it changes something, name both:
// @Trace(reads = ["order", "this.stock"], writes = ["this.stock"])
@Trace(flow = true)
fun reserveStock(order: List<Double>): List<Double> {
    Thread.sleep(4)
    return order.map { it + 1 }
}

@Trace(flow = true)
fun computeTaxes(order: List<Double>): List<Double> {
    Thread.sleep(3)
    return order.map { it * 0.2 }
}

@Trace(flow = true)
fun writeInvoice(stock: List<Double>, taxes: List<Double>): Double {
    Thread.sleep(1)
    return stock.sum() + taxes.sum()
}
