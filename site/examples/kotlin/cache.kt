package cache

import io.github.gnp50.spanscope.Memo
import io.github.gnp50.spanscope.Trace
import io.github.gnp50.spanscope.kotlin.invoke

private val costs = Memo.named("shippingCost").maxEntries(1_000).build<Double>()

@Trace(root = true)
fun main() = repeat(60) { order ->
    shippingCost(listOf("IT", "FR", "DE")[order % 3], 2.0)
}

// The key holds everything that the result depends on.
@Trace
fun shippingCost(country: String, kilograms: Double): Double = costs(country, kilograms) {
    Thread.sleep(1) // a slow lookup
    country.length * kilograms
}
