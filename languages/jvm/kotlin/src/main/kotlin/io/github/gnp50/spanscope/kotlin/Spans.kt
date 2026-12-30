package io.github.gnp50.spanscope.kotlin

import io.github.gnp50.spanscope.Memo
import io.github.gnp50.spanscope.Span
import io.github.gnp50.spanscope.Spanscope
import io.github.gnp50.spanscope.internal.Allocations
import io.github.gnp50.spanscope.internal.Collector
import io.github.gnp50.spanscope.internal.Data
import io.github.gnp50.spanscope.internal.Fiber
import io.github.gnp50.spanscope.internal.Frame
import io.github.gnp50.spanscope.internal.Site
import java.util.concurrent.ConcurrentLinkedQueue
import kotlin.contracts.ExperimentalContracts
import kotlin.contracts.InvocationKind
import kotlin.contracts.contract
import kotlin.coroutines.coroutineContext
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.awaitAll as awaitEach
import kotlinx.coroutines.coroutineScope as plainScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.withContext

/**
 * Measures a block:
 *
 * ```
 * val rows = span("parse") { lines.map(::parse) }
 * ```
 *
 * The block may suspend inside a function with [io.github.gnp50.spanscope.Trace] or [trace]. The
 * [Span] it gets takes arguments, data, and numbers. Its result is what the block returns.
 */
@OptIn(ExperimentalContracts::class)
public inline fun <T> span(name: String, vararg tags: String, block: (Span) -> T): T {
    contract { callsInPlace(block, InvocationKind.EXACTLY_ONCE) }
    val span = open(name, false, *tags)
    val result = try {
        block(span)
    } catch (error: Throwable) {
        span.fail(error)
        span.close()
        throw error
    }
    span.result(result)
    span.close()
    return result
}

/** Measures a block as a run of its own, to compare with other runs. */
@OptIn(ExperimentalContracts::class)
public inline fun <T> root(name: String, vararg tags: String, block: (Span) -> T): T {
    contract { callsInPlace(block, InvocationKind.EXACTLY_ONCE) }
    val span = open(name, true, *tags)
    val result = try {
        block(span)
    } catch (error: Throwable) {
        span.fail(error)
        span.close()
        throw error
    }
    span.result(result)
    span.close()
    return result
}

@PublishedApi
internal fun open(name: String, isRoot: Boolean, vararg tags: String): Span {
    val held = Allocations.hold()
    try {
        if (Collector.isReady() && Data.isInFiber()) {
            val site = Site.of(name, *tags)
            if (site.isValid) {
                return Span.open(site, if (isRoot) Frame.ASYNC or Frame.ROOT else Frame.ASYNC)
            }
        }
        return if (isRoot) Spanscope.root(name, *tags) else Spanscope.span(name, *tags)
    } finally {
        Allocations.release(held)
    }
}

/**
 * Measures the body of a suspend function without the agent:
 *
 * ```
 * suspend fun quote(order: Order): Quote = trace("quote") { ... }
 * ```
 *
 * Its active time leaves out the time it waits.
 */
public suspend fun <T> trace(
    name: String,
    vararg tags: String,
    isRoot: Boolean = false,
    block: suspend (Span) -> T,
): T {
    if (!Collector.isReady()) {
        return block(Spanscope.span(name, *tags))
    }
    if (coroutineContext[SpanContext]?.fiber?.isHere == true) {
        return measured(name, tags, isRoot, block)
    }
    return withContext(coroutineContext.withSpans(Fiber.here())) { measured(name, tags, isRoot, block) }
}

private suspend fun <T> measured(
    name: String,
    tags: Array<out String>,
    isRoot: Boolean,
    block: suspend (Span) -> T,
): T = if (isRoot) root(name, *tags) { block(it) } else span(name, *tags) { block(it) }

/**
 * Like `kotlinx.coroutines.coroutineScope`, and tells the report that the call has waited for
 * all coroutines of the scope. Import it in place of the other one.
 */
public suspend fun <T> coroutineScope(block: suspend CoroutineScope.() -> T): T {
    val here = coroutineContext[SpanContext]
    if (here == null) {
        return plainScope(block)
    }
    val before = here.children
    val children = ConcurrentLinkedQueue<Fiber>()
    here.children = children
    try {
        return plainScope(block)
    } finally {
        here.children = before
        children.forEach(Fiber::join)
    }
}

/**
 * Like `kotlinx.coroutines.awaitAll`, and tells the report that the call has waited. For one
 * alone: `awaitAll(rows).single()`. Use it inside of [coroutineScope].
 */
public suspend fun <T> awaitAll(vararg all: Deferred<T>): List<T> = awaitEach(*all).also {
    for (one in all) {
        (one as? CoroutineScope)?.coroutineContext?.get(SpanContext)?.fiber?.join()
    }
}

/** Measures how long a flow works for its elements, without what the collector does with them. */
public fun <T> Flow<T>.traced(name: String, vararg tags: String): Flow<T> {
    val elements = this
    return flow {
        val site = if (Collector.isReady()) Site.of(name, *tags) else null
        if (site == null || !site.isValid) {
            elements.collect { emit(it) }
            return@flow
        }
        val span = Span.open(site, Frame.ASYNC)
        try {
            elements.collect {
                span.pause()
                try {
                    emit(it)
                } finally {
                    span.resume()
                }
            }
        } catch (error: Throwable) {
            span.fail(error)
            throw error
        } finally {
            span.close()
        }
    }
}

/**
 * The stored result for `key`, or what `work` returns:
 *
 * ```
 * private val rates = Memo.named("rates").maxEntries(1_000).build<Double>()
 *
 * fun rate(from: String, to: String): Double = rates(from, to) { load(from, to) }
 * ```
 */
public operator fun <T> Memo<T>.invoke(vararg key: Any?, work: () -> T): T =
    get<RuntimeException>({ work() }, *key)
