package io.github.gnp50.spanscope;

import io.github.gnp50.spanscope.internal.Data;
import io.github.gnp50.spanscope.internal.Frame;
import io.github.gnp50.spanscope.internal.Site;
import java.util.List;
import java.util.stream.Stream;

/**
 * An open call or block. {@link #close} ends it:
 *
 * <pre>{@code
 * try (var span = Spanscope.span("price").arguments(order, rate)) {
 *     return span.result(order.total() * rate);
 * }
 * }</pre>
 *
 * A block in {@code try} cannot see an exception. Where that matters, use {@link Trace},
 * {@link Spanscope#trace}, or {@link #fail}.
 */
public final class Span extends Frame implements AutoCloseable {
    /** Does nothing. */
    static final Span NONE = new Span();

    private Data data;
    private boolean hasFailed;

    private Span() {}

    /** For the other packages of spanscope. */
    public static Span open(Site site, int flags) {
        Span span = new Span();
        span.start(site, flags);
        return span;
    }

    private Data data() {
        if (data == null) {
            data = new Data();
        }
        return data;
    }

    /** Tells how large the input is, to see how the time grows with it. */
    public Span size(long size) {
        if (this != NONE) {
            Data.size(this, size);
        }
        return this;
    }

    /**
     * Compares the calls by these values, to see whether a cache would help. Name everything that
     * the result depends on. With {@link #result} the results are compared as well.
     */
    public Span arguments(Object... values) {
        if (this != NONE) {
            data().arguments(this, values, false);
        }
        return this;
    }

    /**
     * Like {@link #arguments}, and writes the most frequent ones into the profile. Do not use it
     * where they may hold passwords or personal data.
     */
    public Span shownArguments(Object... values) {
        if (this != NONE) {
            data().arguments(this, values, true);
        }
        return this;
    }

    /** Says what the call reads and writes, to see which calls could run at the same time. */
    public Span flow(Access... accesses) {
        if (this != NONE) {
            data().flow(this, Stream.of(accesses).map(access -> access.datum).toList());
        }
        return this;
    }

    /** For the other packages of spanscope. */
    public Span flow(List<Data.Datum> data) {
        if (this != NONE) {
            data().flow(this, data);
        }
        return this;
    }

    /** Records whether the call changes this object, and which fields. */
    public Span track(Object object) {
        if (this != NONE && object != null) {
            data().track(this, object);
        }
        return this;
    }

    /** Returns its argument, which is the result of the call. */
    public <T> T result(T value) {
        if (this != NONE && data != null) {
            data.result(value);
        }
        return value;
    }

    /** Adds a number to the open runs. */
    public Span metric(String name, double value) {
        if (this != NONE) {
            Data.metric(this, name, value);
        }
        return this;
    }

    /** Adds a text to the open runs. */
    public Span attribute(String name, String value) {
        if (this != NONE) {
            Data.attribute(this, name, value);
        }
        return this;
    }

    /** Says how the run ended. */
    public Span outcome(String value) {
        if (this != NONE) {
            Data.outcome(this, value);
        }
        return this;
    }

    /** The call ends with an exception. */
    public void fail(Throwable error) {
        hasFailed = true;
    }

    /** Ends the call, once. */
    @Override
    public void close() {
        if (this == NONE || !isOpen()) {
            return;
        }
        if (data != null) {
            data.end(this, hasFailed);
        }
        end(hasFailed ? CANCELLED : 0);
    }
}
