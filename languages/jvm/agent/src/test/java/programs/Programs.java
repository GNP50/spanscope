package programs;

import static io.github.gnp50.spanscope.internal.Clock.advance;

import io.github.gnp50.spanscope.Access;
import io.github.gnp50.spanscope.Span;
import io.github.gnp50.spanscope.Spanscope;
import io.github.gnp50.spanscope.Trace;
import java.util.List;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.stream.IntStream;

/** Programs that the tests start with the agent. */
public final class Programs {
    public static void main(String[] arguments) throws Exception {
        Programs.class.getDeclaredMethod(arguments[0]).invoke(new Programs());
    }

    @Trace
    static int work(int value) {
        advance(10);
        return value;
    }

    @Trace(root = true)
    static void pool() throws Exception {
        try (var closing = new Closing(Executors.newFixedThreadPool(4))) {
            ExecutorService pool = Spanscope.executor(closing.pool);
            pool.invokeAll(IntStream.range(0, 20)
                    .mapToObj(at -> (java.util.concurrent.Callable<Integer>) () -> work(at)).toList());
            Future<Integer> one = pool.submit(() -> work(1));
            one.get();
            CompletableFuture<Integer> future = Spanscope.supplyAsync(() -> work(2), closing.pool);
            if (future.thenApply(value -> value + 1).join() + future.join() != 5) {
                throw new AssertionError();
            }
        }
    }

    record Closing(ExecutorService pool) implements AutoCloseable {
        @Override
        public void close() {
            pool.shutdown();
        }
    }

    /** Java 21. */
    @Trace(root = true)
    static void virtual() throws Exception {
        var factory = Executors.class.getMethod("newVirtualThreadPerTaskExecutor");
        ExecutorService threads = (ExecutorService) factory.invoke(null);
        ExecutorService pool = Spanscope.executor(threads);
        List<Future<Integer>> all = IntStream.range(0, 20_000).mapToObj(at -> pool.submit(() -> work(at))).toList();
        for (var one : all) {
            one.get();
        }
        threads.shutdown();
    }

    static class Shop {
        final List<String> rows = List.of("a", "b");

        @Trace(size = "this.rows", reads = "this.rows", probeResult = true, key = "count")
        long load(long count, double scale, String... rest) {
            return count * 2;
        }

        @Trace
        Shop() {
            this(3 > 2 ? "yes" : "no");
        }

        Shop(String text) {
            advance(1);
        }
    }

    static void options() {
        Shop shop = new Shop();
        try (Span span = Spanscope.root("block").flow(Access.updates("rows", new int[] {1}))) {
            shop.load(3, 1.5, "x");
            span.metric("rows", 2).attribute("kind", "test").outcome("done");
        }
    }

    @Trace(size = "rowz")
    static void wrong(int[] rows) {}

    static void mistake() {
        try {
            wrong(new int[1]);
        } catch (IllegalArgumentException error) {
            System.out.println(error.getMessage());
        }
    }

    @Trace(root = true)
    static void exits() {
        work(1);
        System.exit(3);
    }

    static int plain(int value) {
        return Math.abs(value);
    }

    static int constant() {
        return 1;
    }

    static void automatic() throws InterruptedException {
        plain(constant());
        Thread thread = new Thread(() -> plain(2), "other");
        thread.start();
        thread.join();
        CompletableFuture.supplyAsync(() -> plain(3)).join();
    }
}
