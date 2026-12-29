package settings

import io.github.gnp50.spanscope.Spanscope
import io.github.gnp50.spanscope.kotlin.root

fun main() {
    Spanscope.settings()
        .output("checkout.json")
        .sampleRate(0.5) // half of the runs
        .version("1.4.0")
        .start()
    repeat(10) { root("run") {} }
}
