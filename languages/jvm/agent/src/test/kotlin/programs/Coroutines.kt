package programs

import io.github.gnp50.spanscope.Trace
import io.github.gnp50.spanscope.internal.Clock.advance
import io.github.gnp50.spanscope.kotlin.awaitAll
import io.github.gnp50.spanscope.kotlin.coroutineScope
import io.github.gnp50.spanscope.kotlin.span
import io.github.gnp50.spanscope.kotlin.trace
import io.github.gnp50.spanscope.kotlin.traced
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.withContext
import kotlinx.coroutines.yield

suspend fun main(arguments: Array<String>) {
    when (arguments[0]) {
        "dispatchers" -> dispatchers()
        "kinds" -> kinds()
        "flows" -> trace("flows", isRoot = true) { flows() }
        "unmarked" -> unmarked()
        "moving" -> moving()
    }
}

@Trace(root = true)
suspend fun dispatchers() = coroutineScope {
    val rows = List(100) { async(Dispatchers.Default) { load(it) } }
    check(awaitAll(*rows.toTypedArray()).sum() == 4950)
}

@Trace
suspend fun load(number: Int): Int {
    delay(10)
    return withContext(Dispatchers.IO) {
        delay(10)
        parse(number)
    }
}

@Trace
fun parse(number: Int) = number

@Trace(root = true)
suspend fun kinds() {
    print("tail ${tail(5)}, recursion ${recursion(2)}, ")
    print("caught ${runCatching { fails() }.exceptionOrNull()?.message}, ")
    print("long ${numbers(9_000_000_000, 2.5)}, member ${Member(7).get()}, ")
    println(nothing())
    runCatching { sized(1) }.onFailure { println(it.message) }
}

@Trace(size = "count")
suspend fun sized(count: Int) = later(count)

@Trace
suspend fun tail(value: Int): Int = later(value)

private suspend fun later(value: Int): Int {
    delay(1)
    return value
}

@Trace
suspend fun recursion(depth: Int): Int {
    yield()
    val below = if (depth > 0) recursion(depth - 1) else 10
    yield()
    return below
}

@Trace
suspend fun fails() {
    delay(1)
    error("broken")
}

@Trace(flow = true)
suspend fun numbers(count: Long, factor: Double): String {
    delay(1)
    return "$count $factor"
}

private class Member(private val value: Int) {
    @Trace(reads = ["this.value"])
    suspend fun get(): Int {
        delay(1)
        return value
    }
}

@Trace
suspend fun nothing(): String? {
    delay(1)
    return null
}

suspend fun flows() {
    val numbers = flow {
        repeat(3) {
            advance(100)
            emit(it)
        }
    }
    numbers.traced("numbers").collect {
        advance(1_000)
        span("use") { yield() }
    }
    span("block") {
        advance(20)
        yield()
    }
    advance(5)
}

suspend fun unmarked() = waits()

suspend fun waits() {
    delay(1)
    later(2)
}
