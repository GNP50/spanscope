package programs;

import io.github.gnp50.spanscope.Span;
import io.github.gnp50.spanscope.Spanscope;
import io.github.gnp50.spanscope.Trace;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** Allocations of known size. An array of bytes takes its length and 16 bytes. */
public final class Allocating {
    static final int SIZE = 1 << 20;
    static final int CALLS = 1000;
    /** Keeps the compiler from leaving the arrays out. */
    static volatile Object sink;

    private final int[] data = new int[1000];
    private final Counter counter = new Counter();

    static final class Counter {
        int calls;
    }

    public static void main(String[] arguments) throws Exception {
        Allocating.class.getDeclaredMethod(arguments[0]).invoke(new Allocating());
    }

    @Trace(size = "nothing")
    static void misnamed(int value) {}

    @Trace(root = true)
    void platform() throws Exception {
        // A mark that cannot be followed must not stop the counting.
        try {
            misnamed(1);
        } catch (IllegalArgumentException expected) {
            sink = null;
        }
        for (int call = 0; call < CALLS; call++) {
            large();
            nothing(call);
            parent();
            probed(data, 1000);
            tracked(counter);
            try (Span span = Spanscope.span("block").arguments(data)) {
                sink = new byte[10_000];
                Spanscope.metric("rows", call);
            }
        }
        ExecutorService executor = Executors.newFixedThreadPool(2);
        try {
            Spanscope.executor(executor).invokeAll(List.of(() -> large(), () -> large()));
        } finally {
            executor.shutdown();
        }
    }

    @Trace
    static int large() {
        sink = new byte[SIZE];
        return 0;
    }

    @Trace
    static void nothing(int call) {
        sink = null;
    }

    @Trace
    static void parent() {
        sink = new byte[1000];
        child();
        sink = new byte[1000];
    }

    @Trace
    static void child() {
        sink = new byte[5000];
    }

    @Trace(memoProbe = true, showArguments = true, size = "rows", flow = true)
    static long probed(int[] values, int rows) {
        return 12345L + rows;
    }

    @Trace(track = "counter")
    static void tracked(Counter counter) {
        counter.calls++;
    }

    @Trace(root = true)
    void virtual() throws Exception {
        Thread thread = (Thread) Thread.class.getMethod("startVirtualThread", Runnable.class)
                .invoke(null, Spanscope.propagate().wrap(() -> {
                    large();
                    child();
                }));
        thread.join();
        parent();
    }
}
