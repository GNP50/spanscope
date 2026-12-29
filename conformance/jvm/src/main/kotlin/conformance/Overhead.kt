package conformance

import io.github.gnp50.spanscope.Access
import io.github.gnp50.spanscope.Memo
import io.github.gnp50.spanscope.Spanscope
import io.github.gnp50.spanscope.Trace
import io.github.gnp50.spanscope.kotlin.invoke
import io.github.gnp50.spanscope.kotlin.trace
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield

/**
 * What the ways to record a call cost, after the compiler of the JVM has seen them. Each number
 * is the median of 15 rounds and includes the engine. Start it with the agent.
 */
object Overhead {
    private const val CALLS = 200_000
    private val row = intArrayOf(1, 2, 3, 4)
    private var sum = 0L

    private fun plain(value: Int): Int = value xor (value ushr 3)

    @Trace fun marked(value: Int): Int = plain(value)

    @Trace(size = "value") fun sized(value: Int): Int = plain(value)

    @Trace(memoProbe = true, probeResult = true) fun probed(value: Int): Int = plain(value)

    @Trace(reads = ["row"]) fun reading(row: IntArray, value: Int): Int = plain(value) + row[0]

    @Trace suspend fun suspending(value: Int): Int = plain(value)

    @Trace
    suspend fun stopping(value: Int): Int {
        yield()
        return plain(value)
    }

    private inline fun measure(name: String, factor: Int = 1, work: (Int) -> Int) {
        val rounds = DoubleArray(25) {
            val start = System.nanoTime()
            for (value in 0 until CALLS / factor) {
                sum += work(value)
            }
            (System.nanoTime() - start).toDouble() * factor / CALLS
        }
        val last = rounds.drop(10).sorted()
        println("%-34s %7.0f ns  (%.0f to %.0f)".format(name, last[7], last.first(), last.last()))
    }

    @JvmStatic
    fun main(arguments: Array<String>) {
        measure("nothing") { plain(it) }
        measure("@Trace") { marked(it) }
        measure("Spanscope.span") { value -> Spanscope.span("block").use { plain(value) } }
        measure("@Trace(size)") { sized(it) }
        measure("@Trace(memoProbe, probeResult)", 4) { probed(it) }
        measure("@Trace(reads)", 4) { reading(row, it) }
        val memo = Memo.named("squares").build<Int>()
        measure("Memo hit") { value -> memo(value and 255) { plain(value) } }
        runBlocking {
            measure("suspend with @Trace") { suspending(it) }
            measure("suspend with @Trace, stops once", 4) { stopping(it) }
            measure("trace(name)", 4) { value -> trace("block") { plain(value) } }
        }
        val pool = java.util.concurrent.Executors.newFixedThreadPool(1)
        val traced = Spanscope.executor(pool)
        measure("submit and get", 20) { value -> pool.submit<Int> { plain(value) }.get() }
        measure("submit and get, traced", 20) { value -> traced.submit<Int> { marked(value) }.get() }
        pool.shutdown()
        check(sum != 0L)
        val span = Spanscope.root("end").flow(Access.reads("row", row))
        span.close()
    }
}
