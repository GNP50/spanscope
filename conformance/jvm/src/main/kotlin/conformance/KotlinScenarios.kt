/** The scenarios of `conformance/scenarios/`, written the usual way for Kotlin. */
package conformance

import io.github.gnp50.spanscope.Memo
import io.github.gnp50.spanscope.Spanscope
import io.github.gnp50.spanscope.Trace
import io.github.gnp50.spanscope.Tracked
import io.github.gnp50.spanscope.internal.Clock.advance
import io.github.gnp50.spanscope.kotlin.coroutineScope
import io.github.gnp50.spanscope.kotlin.invoke
import io.github.gnp50.spanscope.kotlin.span
import kotlin.concurrent.thread
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield

private object Nested {
    @Trace(root = true, name = "run")
    fun run() {
        advance(100)
        repeat(3) { parse() }
        span("report") { advance(400) }
        advance(7)
    }

    @Trace(name = "parse", tags = ["text", "cpu"])
    fun parse() {
        advance(200)
        token()
        token()
    }

    @Trace(name = "token")
    fun token() = advance(50)
}

private object Recursion {
    @Trace(root = true, name = "run")
    fun run() {
        visit(40)
        visit(2)
    }

    @Trace(name = "visit")
    fun visit(depth: Int) {
        advance(10)
        if (depth > 1) visit(depth - 1)
        advance(1)
    }
}

private object Errors {
    fun all() {
        run(true)
        runCatching { run(false) }
    }

    @Trace(root = true, name = "run")
    fun run(isCaught: Boolean) {
        advance(10)
        try {
            outer()
        } catch (error: IllegalStateException) {
            if (!isCaught) throw error
        }
        advance(10)
    }

    @Trace(name = "outer")
    fun outer() {
        advance(20)
        inner()
        advance(1_000)
    }

    @Trace(name = "inner")
    fun inner() {
        advance(30)
        error("expected")
    }
}

private object Metrics {
    @Trace(root = true, name = "run")
    fun run(number: Int) {
        Spanscope.metric("rows", 10.0 * number)
        Spanscope.metric("ratio", 0.5)
        Spanscope.metric("invalid", Double.NaN)
        Spanscope.attribute("source", "csv")
        Spanscope.attribute("città", "Milano")
        inside()
        Spanscope.outcome(if (number == 0) "empty" else "ok")
        advance(10)
    }

    @Trace(name = "inside")
    fun inside() {
        advance(10)
        Spanscope.metric("ratio", 0.75)
        Spanscope.attribute("long", "x".repeat(5_000))
    }
}

private object Growth {
    @Trace(root = true, name = "run")
    fun run() {
        for (size in listOf(8, 16, 32, 64, 128, 256)) {
            repeat(3) { search(List(size) { it }) }
        }
    }

    @Trace(name = "search", size = "items")
    fun search(items: List<Int>) = advance(100L * items.size * items.size)
}

private object Repeated {
    @Trace(root = true, name = "run")
    fun run() = repeat(30) { eta(1.5, it % 3) }

    @Trace(name = "eta", memoProbe = true, probeResult = true)
    fun eta(length: Double, rate: Int): Double {
        advance(1_000)
        return length * rate
    }
}

private object Inconsistent {
    private var counter = 0

    @Trace(root = true, name = "run")
    fun run() = repeat(20) { nextId("order") }

    @Trace(name = "next_id", memoProbe = true, probeResult = true)
    fun nextId(kind: String): String {
        advance(1_000)
        return "$kind-${counter++}"
    }
}

private fun numbers(start: Int) = List(8) { start * 10.0 + it }

private object Parallel {
    @Trace(root = true, name = "run")
    fun run(order: List<Double>) {
        advance(10)
        val stock = stock(order)
        val rates = rates(order)
        combine(stock, rates)
        advance(10)
    }

    @Trace(name = "stock", flow = true)
    fun stock(order: List<Double>): List<Double> {
        advance(4_000)
        return order.map { it + 1 }
    }

    @Trace(name = "rates", flow = true)
    fun rates(order: List<Double>): List<Double> {
        advance(3_000)
        return order.map { it * 2 }
    }

    @Trace(name = "combine", flow = true)
    fun combine(stock: List<Double>, rates: List<Double>): List<Double> {
        advance(1_000)
        return stock.zip(rates) { one, other -> one * other }
    }
}

private object Conflict {
    @Trace(root = true, name = "run")
    fun run(totals: DoubleArray) {
        add(totals)
        scale(totals)
    }

    @Trace(name = "add", reads = ["totals"], writes = ["totals"])
    fun add(totals: DoubleArray) {
        advance(2_000)
        for (at in totals.indices) totals[at] += 1.0
    }

    @Trace(name = "scale", reads = ["totals"], writes = ["totals"])
    fun scale(totals: DoubleArray) {
        advance(2_000)
        for (at in totals.indices) totals[at] *= 3.0
    }
}

private object Threads {
    @Trace(root = true, name = "run")
    fun run() {
        advance(100)
        repeat(2) {
            val handoff = Spanscope.propagate()
            thread(name = "worker", block = handoff.wrap(::load)::run).join()
            handoff.join()
            advance(50)
        }
    }

    @Trace(name = "load")
    fun load() = advance(300)
}

private object Interleaved {
    @Trace(root = true, name = "run")
    suspend fun run() {
        advance(10)
        coroutineScope {
            launch { load(1) }
            launch { load(2) }
        }
        advance(10)
    }

    @Trace(name = "load")
    suspend fun load(steps: Int) {
        advance(100)
        repeat(steps) {
            yield()
            parse()
        }
    }

    @Trace(name = "parse")
    fun parse() = advance(40)
}

private object Cancelled {
    @Trace(root = true, name = "run")
    suspend fun run() {
        advance(10)
        coroutineScope {
            val work = launch(start = CoroutineStart.UNDISPATCHED) { waitForever() }
            advance(500)
            work.cancelAndJoin()
        }
        advance(10)
    }

    @Trace(name = "wait")
    suspend fun waitForever() {
        advance(100)
        awaitCancellation()
    }
}

@Tracked(id = "id")
private class Cart(val id: Int) {
    val items = listOf(id, 20, 30)
    var total = 0
}

private object Objects {
    @Trace(root = true, name = "run")
    fun run(carts: List<Cart>) {
        for (cart in carts) {
            audit(cart)
            reprice(cart)
            reprice(cart)
            audit(cart)
        }
    }

    @Trace(name = "reprice", track = ["cart"])
    fun reprice(cart: Cart) {
        advance(200)
        cart.total = cart.items.sum()
    }

    @Trace(name = "audit", track = ["cart"])
    fun audit(cart: Cart): Boolean {
        advance(100)
        return cart.total > 0
    }
}

private object Cached {
    private val squares = Memo.named("square").maxEntries(2).build<Int>()

    @Trace(root = true, name = "run")
    fun run() = println(listOf(1, 1, 2, 3, 3, 2, 1).sumOf { square(it) })

    @Trace(name = "square")
    fun square(value: Int): Int = squares(value) {
        advance(1_000)
        value * value
    }
}

private object Sampling {
    @Trace(root = true, name = "run")
    fun run() {
        advance(10)
        inside()
    }

    @Trace(name = "inside")
    fun inside() = advance(10)
}

private object Disabled {
    private val squares = Memo.named("square").build<Int>()

    @Trace(root = true, name = "run", size = "values", memoProbe = true, probeResult = true)
    fun run(values: List<Int>): Int {
        Spanscope.metric("values", values.size.toDouble())
        return values.sumOf { square(it) }
    }

    @Trace(name = "square", flow = true)
    fun square(value: Int): Int = squares(value) { value * value }
}

fun main(arguments: Array<String>) {
    Spanscope.settings().program("conformance").subtractOverhead(false).autoFlush(false).start()
    when (arguments[0]) {
        "nested" -> Nested.run()
        "recursion" -> Recursion.run()
        "errors" -> Errors.all()
        "metrics" -> repeat(3) { Metrics.run(it) }
        "growth" -> Growth.run()
        "repeated" -> Repeated.run()
        "inconsistent" -> Inconsistent.run()
        "parallel" -> (1..12).forEach { Parallel.run(numbers(it)) }
        "conflict" -> (1..12).forEach { Conflict.run(numbers(it).toDoubleArray()) }
        "threads" -> Threads.run()
        "async_interleaved" -> runBlocking { Interleaved.run() }
        "cancelled" -> runBlocking { Cancelled.run() }
        "objects" -> repeat(2) { Objects.run(listOf(Cart(7), Cart(8))) }
        "memo" -> Cached.run()
        "sampling" -> repeat(40) { Sampling.run() }
        "disabled" -> println(Disabled.run((1..10).toList()))
        else -> error(arguments[0])
    }
    Spanscope.flush()
}
