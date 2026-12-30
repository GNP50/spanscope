/** The program behind the live report: a shop that handles orders. */
package tour

import io.github.gnp50.spanscope.Spanscope
import io.github.gnp50.spanscope.Trace
import io.github.gnp50.spanscope.Tracked

private val countries = listOf("IT", "FR", "DE")

@Tracked(id = "number")
class Cart(val number: Int, val prices: List<Double>) {
    var total = 0.0
}

fun main() = repeat(60, ::handleOrder)

@Trace(root = true)
fun handleOrder(number: Int) {
    val items = 8_000 shr number % 6
    val country = countries[number % 3]
    Spanscope.metric("items", items.toDouble())
    Spanscope.attribute("country", country)
    val cart = Cart(number % 4, unique((0 until items).toList()).take(8).map { it + number.toDouble() })
    addUp(cart)
    shippingCost(country)
    val stock = reserveStock(cart.prices)
    val taxes = computeTaxes(cart.prices)
    writeInvoice(stock, taxes)
    Spanscope.outcome(if (number % 10 == 9) "refused" else "paid")
}

@Trace(size = "codes")
fun unique(codes: List<Int>): List<Int> {
    val seen = mutableListOf<Int>()
    for (code in codes) {
        if (code !in seen) seen += code
    }
    return seen
}

@Trace(track = ["cart"])
fun addUp(cart: Cart) {
    cart.total = cart.prices.sum()
}

@Trace(memoProbe = true, probeResult = true)
fun shippingCost(country: String): Int {
    Thread.sleep(1)
    return country.length
}

@Trace(flow = true)
fun reserveStock(prices: List<Double>): List<Double> {
    Thread.sleep(4)
    return prices.map { it + 1 }
}

@Trace(flow = true)
fun computeTaxes(prices: List<Double>): List<Double> {
    Thread.sleep(3)
    return prices.map { it * 0.2 }
}

@Trace(flow = true)
fun writeInvoice(stock: List<Double>, taxes: List<Double>): Double {
    Thread.sleep(1)
    return stock.sum() + taxes.sum()
}
