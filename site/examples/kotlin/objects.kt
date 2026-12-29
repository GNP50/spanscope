package objects

import io.github.gnp50.spanscope.Trace
import io.github.gnp50.spanscope.Tracked

@Tracked(id = "number")
class Cart(val number: Int, val prices: List<Int>) {
    var total = 0
}

@Trace(root = true)
fun main() {
    val cart = Cart(7, listOf(10, 20))
    addUp(cart)
    addUp(cart) // changes nothing
    check(cart)
}

@Trace(track = ["cart"])
fun addUp(cart: Cart) {
    cart.total = cart.prices.sum()
}

@Trace(track = ["cart"])
fun check(cart: Cart) = check(cart.total > 0) { "an empty cart" }
