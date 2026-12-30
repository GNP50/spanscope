package first

import io.github.gnp50.spanscope.Spanscope
import io.github.gnp50.spanscope.Trace

fun main() = println(run(listOf("10", "20", "12")))

@Trace(root = true)
fun run(lines: List<String>): Int {
    Spanscope.metric("lines", lines.size.toDouble())
    return addUp(parse(lines))
}

@Trace
fun parse(lines: List<String>) = lines.map(String::toInt)

@Trace
fun addUp(numbers: List<Int>) = numbers.sum()
