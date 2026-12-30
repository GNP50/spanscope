package io.github.gnp50.spanscope;

import io.github.gnp50.spanscope.internal.Allocations;
import io.github.gnp50.spanscope.internal.Collector;
import io.github.gnp50.spanscope.internal.Data;
import io.github.gnp50.spanscope.internal.Engine;
import io.github.gnp50.spanscope.internal.Frame;
import io.github.gnp50.spanscope.internal.Local;
import io.github.gnp50.spanscope.internal.Site;
import java.io.IOException;
import java.util.concurrent.Callable;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Executor;
import java.util.concurrent.ExecutorService;
import java.util.function.Supplier;

/** Measures blocks and functions. The first use starts the collection. */
public final class Spanscope {
    private Spanscope() {}

    /** The version of this package. */
    public static final String VERSION = Collector.VERSION;

    /**
     * Begins a block. Tags are texts to group functions by. One name is one function in the
     * report, so choose names that differ.
     */
    public static Span span(String name, String... tags) {
        return open(name, 0, tags);
    }

    /** Begins a run of its own, to compare with other runs. */
    public static Span root(String name, String... tags) {
        return open(name, Frame.ROOT, tags);
    }

    private static Span open(String name, int flags, String... tags) {
        Local held = Allocations.hold();
        try {
            if (!Collector.isReady()) {
                return Span.NONE;
            }
            Site site = Site.of(name, tags);
            return site.isValid() ? Span.open(site, flags) : Span.NONE;
        } finally {
            Allocations.release(held);
        }
    }

    /** Measures some work. A call that ends with an exception counts as cancelled. */
    public static <T> T trace(String name, Callable<T> work) throws Exception {
        Span span = span(name);
        try {
            return span.result(work.call());
        } catch (Throwable error) {
            span.fail(error);
            throw error;
        } finally {
            span.close();
        }
    }

    /** The innermost open call of this thread. Never null, but it may do nothing. */
    public static Span current() {
        return Data.innermost() instanceof Span span ? span : Span.NONE;
    }

    /** Tells the open call how large its input is. */
    public static void size(long size) {
        current().size(size);
    }

    /** Adds a number to the open runs. */
    public static void metric(String name, double value) {
        Frame frame = Data.innermost();
        if (frame != null) {
            Data.metric(frame, name, value);
        }
    }

    /** Adds a text to the open runs. */
    public static void attribute(String name, String value) {
        Frame frame = Data.innermost();
        if (frame != null) {
            Data.attribute(frame, name, value);
        }
    }

    /** Says how the run ended. */
    public static void outcome(String value) {
        Frame frame = Data.innermost();
        if (frame != null) {
            Data.outcome(frame, value);
        }
    }

    /** Remembers the open call for work that another thread will do. */
    public static Handoff propagate() {
        return new Handoff();
    }

    /**
     * An executor whose tasks belong to the call that submitted them. The futures it returns also
     * tell when somebody has waited. The other one is not changed, and still has to be closed.
     */
    public static ExecutorService executor(ExecutorService executor) {
        return Collector.IS_ENABLED ? new TracedExecutor(executor) : executor;
    }

    /** Like {@link CompletableFuture#supplyAsync(Supplier, Executor)}, for the open call. */
    public static <T> CompletableFuture<T> supplyAsync(Supplier<T> work, Executor executor) {
        return TracedFuture.start(work, executor);
    }

    /** Settings to start the collection with. */
    public static Settings settings() {
        return new Settings();
    }

    /**
     * Writes everything recorded until now, and returns the path. It also happens when the program
     * ends. Returns null when nothing is recorded in this process.
     */
    public static String flush() throws IOException {
        try {
            return Collector.flush();
        } catch (Exception error) {
            throw new IOException(error.getMessage(), error);
        }
    }

    /**
     * Runs the command {@code spanscope report} with these arguments.
     *
     * @return the path of the report
     */
    public static String report(String... arguments) throws IOException {
        Engine.load();
        Object[] outcome = Engine.report(java.util.List.of(arguments));
        if (!outcome[0].equals(0)) {
            throw new IOException(((String) outcome[2]).strip());
        }
        return ((String) outcome[1]).strip();
    }
}
