package repeated

import io.github.gnp50.spanscope.Trace

@Trace(root = true)
fun main() = repeat(60) { order ->
    shippingCost(listOf("IT", "FR", "DE")[order % 3], 2.0)
}

@Trace(memoProbe = true, probeResult = true)
fun shippingCost(country: String, kilograms: Double): Double {
    Thread.sleep(1) // a slow lookup
    return country.length * kilograms
}
