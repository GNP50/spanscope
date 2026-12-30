package programs

import io.github.gnp50.spanscope.Trace
import io.github.gnp50.spanscope.Tracked

@Tracked(id = "id")
class Basket(val id: Int = 1) {
    var total = 0
    var name: String? = null
    var owner: Basket? = null
    val items = mutableListOf(1, 2, 3)

    /** Written by hand, so it is a method and not a field. */
    val doubled: Int get() = total * 2

    @Trace(track = ["this"])
    fun inside() {
        total += 1
    }
}

@Trace(track = ["basket"])
fun properties(basket: Basket) {
    basket.total = 4
    basket.total += 2
    basket.total++
    val sum = basket.items.sum() + basket.doubled
    check(sum > 0)
}

@Trace(track = ["basket"])
fun optional(basket: Basket): String {
    val owner = basket.owner?.total
    val name = basket.name ?: "none"
    return "$owner $name"
}

fun main() {
    val basket = Basket()
    basket.owner = Basket(2)
    basket.inside()
    properties(basket)
    optional(basket)
}
