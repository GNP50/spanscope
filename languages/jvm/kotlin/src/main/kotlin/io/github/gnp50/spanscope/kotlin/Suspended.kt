package io.github.gnp50.spanscope.kotlin

import io.github.gnp50.spanscope.Span
import io.github.gnp50.spanscope.internal.Allocations
import io.github.gnp50.spanscope.internal.Collector
import io.github.gnp50.spanscope.internal.Fiber
import io.github.gnp50.spanscope.internal.Place
import kotlin.coroutines.Continuation
import kotlin.coroutines.CoroutineContext
import kotlin.coroutines.intrinsics.COROUTINE_SUSPENDED
import kotlin.coroutines.jvm.internal.CoroutineStackFrame

/**
 * An open call of a suspend function with [io.github.gnp50.spanscope.Trace]. The agent gives it
 * to the function in place of its continuation, so it learns when the function is done.
 *
 * A suspend function is called again to go on. Its own continuation then has this one inside.
 */
public class Suspended private constructor(
    private val caller: Continuation<Any?>,
    private val number: Int,
) : Continuation<Any?>, CoroutineStackFrame {
    private var span: Span? = null
    private var isRunning = true

    /** Until it stops for the first time, the function returns its result to its caller. */
    private var isFirst = true

    /** Set when no coroutine around it has one. */
    private var own: CoroutineContext? = null
    private var outside: Fiber.Outside? = null

    override val context: CoroutineContext get() = own ?: caller.context

    override val callerFrame: CoroutineStackFrame? get() = caller as? CoroutineStackFrame

    override fun getStackTraceElement(): StackTraceElement? = null

    override fun resumeWith(result: Result<Any?>) {
        end(result.getOrNull(), result.exceptionOrNull())
        caller.resumeWith(result)
    }

    private fun end(result: Any?, error: Throwable?) {
        val held = Allocations.hold()
        try {
            val span = span ?: return
            this.span = null
            if (error != null) span.fail(error) else span.result(result)
            span.close()
        } finally {
            Allocations.release(held)
        }
    }

    private fun leave() {
        val before = outside ?: return
        outside = null
        own?.get(SpanContext)?.fiber?.suspend(before)
    }

    public companion object {
        /** Called where the function begins, the first time and each time it goes on. */
        @JvmStatic
        public fun enter(number: Int, values: Array<Any?>?, continuation: Continuation<Any?>): Suspended? {
            val held = Allocations.hold()
            try {
                val known = Continuations.caller(continuation)
                if (known is Suspended && known.number == number && !known.isRunning) {
                    known.isRunning = true
                    return known
                }
                if (!Collector.isReady()) {
                    return null
                }
                val call = Suspended(continuation, number)
                if (continuation.context[SpanContext]?.fiber?.isHere != true) {
                    val fiber = Fiber.here()
                    call.own = continuation.context.withSpans(fiber)
                    call.outside = fiber.resume()
                }
                try {
                    call.span = Place.enterAsync(number, values)
                } catch (error: Throwable) {
                    call.leave()
                    throw error
                }
                return call
            } finally {
                Allocations.release(held)
            }
        }

        /** What the function gets as its continuation. */
        @JvmStatic
        public fun continuation(call: Suspended?, given: Continuation<Any?>): Continuation<Any?> =
            if (call == null || !call.isFirst) given else call

        /** Called with what the function returns. */
        @JvmStatic
        public fun exit(result: Any?, call: Suspended?) {
            if (call == null) {
                return
            }
            if (result === COROUTINE_SUSPENDED) {
                call.isRunning = false
            } else if (call.isFirst) {
                call.end(result, null)
            }
            if (call.isFirst) {
                call.isFirst = false
                call.leave()
            }
        }

        /** Called with what it throws. */
        @JvmStatic
        public fun fail(error: Throwable, call: Suspended?) {
            if (call != null && call.isFirst) {
                call.isFirst = false
                call.end(null, error)
                call.leave()
            }
        }
    }
}
