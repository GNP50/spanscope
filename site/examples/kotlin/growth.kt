package growth

import io.github.gnp50.spanscope.Trace

@Trace(root = true)
fun main() {
    // The largest first: the JVM still compiles the function during the first calls.
    for (size in listOf(8_000, 4_000, 2_000, 1_000, 500)) {
        repeat(5) { unique((0 until size).toList()) }
    }
}

@Trace(size = "items")
fun unique(items: List<Int>): List<Int> {
    val seen = mutableListOf<Int>()
    for (item in items) {
        if (item !in seen) seen += item
    }
    return seen
}
