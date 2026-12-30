package io.github.gnp50.spanscope.kotlin

import io.github.gnp50.spanscope.internal.Fiber
import kotlin.coroutines.ContinuationInterceptor
import kotlin.coroutines.CoroutineContext
import kotlinx.coroutines.CopyableThreadContextElement
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.DelicateCoroutinesApi
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.InternalCoroutinesApi
import kotlinx.coroutines.Job

/**
 * Takes the open calls of a coroutine along. Dispatchers tell it when the coroutine goes on and
 * when it stops, and a new coroutine gets its own.
 */
@OptIn(ExperimentalCoroutinesApi::class, DelicateCoroutinesApi::class)
internal class SpanContext(
    val fiber: Fiber,
    private var isWatched: Boolean = true,
) : CopyableThreadContextElement<Fiber.Outside?> {
    companion object Key : CoroutineContext.Key<SpanContext>

    override val key get() = Key

    /** The coroutines that a [coroutineScope] has started and waits for. */
    @Volatile var children: MutableCollection<Fiber>? = null

    override fun updateThreadContext(context: CoroutineContext): Fiber.Outside? {
        if (!isWatched) {
            isWatched = true
            @OptIn(InternalCoroutinesApi::class)
            context[Job]?.invokeOnCompletion { fiber.release() }
        }
        return fiber.resume()
    }

    override fun restoreThreadContext(context: CoroutineContext, oldState: Fiber.Outside?) {
        if (oldState != null) {
            fiber.suspend(oldState)
        }
    }

    override fun copyForChild(): CopyableThreadContextElement<Fiber.Outside?> {
        val child = fiber.child() ?: return SpanContext(Fiber.here())
        val waiting = children
        waiting?.add(child)
        return SpanContext(child, isWatched = waiting != null)
    }

    override fun mergeForChild(overwritingElement: CoroutineContext.Element): CoroutineContext =
        overwritingElement
}

/**
 * Adds the calls of a coroutine. Only a dispatcher tells [SpanContext] about threads, so a
 * coroutine without one gets the dispatcher that changes nothing.
 */
internal fun CoroutineContext.withSpans(fiber: Fiber): CoroutineContext =
    this + SpanContext(fiber) +
        (this[ContinuationInterceptor] ?: Dispatchers.Unconfined)
