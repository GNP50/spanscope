package io.github.gnp50.spanscope.kotlin;

import kotlin.coroutines.Continuation;
import kotlin.coroutines.jvm.internal.BaseContinuationImpl;

/** Kotlin hides the class of its continuations, Java does not. */
final class Continuations {
    private Continuations() {}

    /** What a suspend function was called with, if this is its own continuation. */
    static Continuation<Object> caller(Continuation<?> own) {
        return own instanceof BaseContinuationImpl known ? known.getCompletion() : null;
    }
}
