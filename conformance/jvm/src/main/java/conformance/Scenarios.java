package conformance;

import static io.github.gnp50.spanscope.internal.Clock.advance;

import io.github.gnp50.spanscope.Memo;
import io.github.gnp50.spanscope.Span;
import io.github.gnp50.spanscope.Spanscope;
import io.github.gnp50.spanscope.Trace;
import io.github.gnp50.spanscope.Tracked;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Deque;
import java.util.List;
import java.util.concurrent.Callable;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.SynchronousQueue;
import java.util.stream.IntStream;

/** The scenarios of `conformance/scenarios/`, written the usual way for Java. */
public final class Scenarios {
    static final class Nested {
        @Trace(root = true, name = "run")
        static void run() {
            advance(100);
            for (int time = 0; time < 3; time++) {
                parse();
            }
            try (Span span = Spanscope.span("report")) {
                advance(400);
            }
            advance(7);
        }

        @Trace(name = "parse", tags = {"text", "cpu"})
        static void parse() {
            advance(200);
            token();
            token();
        }

        @Trace(name = "token")
        static void token() {
            advance(50);
        }
    }

    static final class Recursion {
        @Trace(root = true, name = "run")
        static void run() {
            visit(40);
            visit(2);
        }

        @Trace(name = "visit")
        static void visit(int depth) {
            advance(10);
            if (depth > 1) {
                visit(depth - 1);
            }
            advance(1);
        }
    }

    static final class Errors {
        static void all() {
            run(true);
            try {
                run(false);
            } catch (IllegalStateException expected) {
                // The run ends with it.
            }
        }

        @Trace(root = true, name = "run")
        static void run(boolean isCaught) {
            advance(10);
            try {
                outer();
            } catch (IllegalStateException error) {
                if (!isCaught) {
                    throw error;
                }
            }
            advance(10);
        }

        @Trace(name = "outer")
        static void outer() {
            advance(20);
            inner();
            advance(1_000);
        }

        @Trace(name = "inner")
        static void inner() {
            advance(30);
            throw new IllegalStateException("expected");
        }
    }

    static final class Metrics {
        static void all() {
            for (int number = 0; number < 3; number++) {
                run(number);
            }
        }

        @Trace(root = true, name = "run")
        static void run(int number) {
            Spanscope.metric("rows", 10 * number);
            Spanscope.metric("ratio", 0.5);
            Spanscope.metric("invalid", Double.NaN);
            Spanscope.attribute("source", "csv");
            Spanscope.attribute("città", "Milano");
            inside();
            Spanscope.outcome(number == 0 ? "empty" : "ok");
            advance(10);
        }

        @Trace(name = "inside")
        static void inside() {
            advance(10);
            Spanscope.metric("ratio", 0.75);
            Spanscope.attribute("long", "x".repeat(5_000));
        }
    }

    static final class Growth {
        @Trace(root = true, name = "run")
        static void run() {
            for (int size : new int[] {8, 16, 32, 64, 128, 256}) {
                for (int time = 0; time < 3; time++) {
                    search(new int[size]);
                }
            }
        }

        @Trace(name = "search", size = "items")
        static void search(int[] items) {
            advance(100L * items.length * items.length);
        }
    }

    static final class Repeated {
        @Trace(root = true, name = "run")
        static void run() {
            for (int call = 0; call < 30; call++) {
                eta(1.5, call % 3);
            }
        }

        @Trace(name = "eta", memoProbe = true, probeResult = true)
        static double eta(double length, int rate) {
            advance(1_000);
            return length * rate;
        }
    }

    static final class Inconsistent {
        private static int counter;

        @Trace(root = true, name = "run")
        static void run() {
            for (int call = 0; call < 20; call++) {
                nextId("order");
            }
        }

        @Trace(name = "next_id", memoProbe = true, probeResult = true)
        static String nextId(String kind) {
            advance(1_000);
            return kind + "-" + counter++;
        }
    }

    static double[] numbers(int start) {
        return IntStream.range(0, 8).mapToDouble(at -> start * 10 + at).toArray();
    }

    static final class Parallel {
        static void all() {
            for (int number = 1; number < 13; number++) {
                run(numbers(number));
            }
        }

        @Trace(root = true, name = "run")
        static void run(double[] order) {
            advance(10);
            double[] stock = stock(order);
            double[] rates = rates(order);
            combine(stock, rates);
            advance(10);
        }

        @Trace(name = "stock", flow = true)
        static double[] stock(double[] order) {
            advance(4_000);
            return IntStream.range(0, 8).mapToDouble(at -> order[at] + 1).toArray();
        }

        @Trace(name = "rates", flow = true)
        static double[] rates(double[] order) {
            advance(3_000);
            return IntStream.range(0, 8).mapToDouble(at -> order[at] * 2).toArray();
        }

        @Trace(name = "combine", flow = true)
        static double[] combine(double[] stock, double[] rates) {
            advance(1_000);
            return IntStream.range(0, 8).mapToDouble(at -> stock[at] * rates[at]).toArray();
        }
    }

    static final class Conflict {
        static void all() {
            for (int number = 1; number < 13; number++) {
                run(numbers(number));
            }
        }

        @Trace(root = true, name = "run")
        static void run(double[] totals) {
            add(totals);
            scale(totals);
        }

        @Trace(name = "add", reads = "totals", writes = "totals")
        static void add(double[] totals) {
            advance(2_000);
            for (int at = 0; at < totals.length; at++) {
                totals[at]++;
            }
        }

        @Trace(name = "scale", reads = "totals", writes = "totals")
        static void scale(double[] totals) {
            advance(2_000);
            for (int at = 0; at < totals.length; at++) {
                totals[at] *= 3;
            }
        }
    }

    static final class Threads {
        @Trace(root = true, name = "run")
        static void run() throws Exception {
            advance(100);
            for (int time = 0; time < 2; time++) {
                var handoff = Spanscope.propagate();
                Thread worker = new Thread(handoff.wrap(Threads::load), "worker");
                worker.start();
                worker.join();
                handoff.join();
                advance(50);
            }
        }

        @Trace(name = "load")
        static void load() {
            advance(300);
        }
    }

    static final class Interleaved {
        /** Lets the threads run one at a time, in the order in which they stopped. */
        private static final Deque<CountDownLatch> WAITING = new ArrayDeque<>();
        private static final SynchronousQueue<Boolean> STOPPED = new SynchronousQueue<>();

        @Trace(root = true, name = "run")
        static void run() throws Exception {
            advance(10);
            ExecutorService pool = Spanscope.executor(Executors.newCachedThreadPool());
            List<Future<Void>> loads = new ArrayList<>();
            for (int number = 1; number <= 2; number++) {
                int steps = number;
                Callable<Void> work = () -> {
                    try {
                        load(steps);
                    } finally {
                        STOPPED.put(true);
                    }
                    return null;
                };
                loads.add(pool.submit(work));
                STOPPED.take();
            }
            while (!WAITING.isEmpty()) {
                WAITING.remove().countDown();
                STOPPED.take();
            }
            for (Future<Void> load : loads) {
                load.get();
            }
            pool.shutdown();
            advance(10);
        }

        @Trace(name = "load")
        static void load(int steps) throws InterruptedException {
            advance(100);
            for (int step = 0; step < steps; step++) {
                CountDownLatch mine = new CountDownLatch(1);
                WAITING.add(mine);
                STOPPED.put(true);
                mine.await();
                parse();
            }
        }

        @Trace(name = "parse")
        static void parse() {
            advance(40);
        }
    }

    static final class Cancelled {
        private static final CountDownLatch IS_WAITING = new CountDownLatch(1);

        @Trace(root = true, name = "run")
        static void run() throws Exception {
            advance(10);
            var handoff = Spanscope.propagate();
            Thread thread = new Thread(handoff.wrap(() -> {
                try {
                    waitForever();
                } catch (InterruptedException expected) {
                    // Somebody has stopped it.
                }
            }));
            thread.start();
            IS_WAITING.await();
            advance(500);
            thread.interrupt();
            thread.join();
            handoff.join();
            advance(10);
        }

        @Trace(name = "wait")
        static void waitForever() throws InterruptedException {
            advance(100);
            IS_WAITING.countDown();
            new CountDownLatch(1).await();
        }
    }

    @Tracked(id = "id")
    static final class Cart {
        final int id;
        final List<Integer> items;
        int total;

        Cart(int id) {
            this.id = id;
            items = List.of(id, 20, 30);
        }
    }

    static final class Objects {
        static void all() {
            for (int time = 0; time < 2; time++) {
                run(List.of(new Cart(7), new Cart(8)));
            }
        }

        @Trace(root = true, name = "run")
        static void run(List<Cart> carts) {
            for (Cart cart : carts) {
                audit(cart);
                reprice(cart);
                reprice(cart);
                audit(cart);
            }
        }

        @Trace(name = "reprice", track = "cart")
        static void reprice(Cart cart) {
            advance(200);
            cart.total = cart.items.stream().mapToInt(Integer::intValue).sum();
        }

        @Trace(name = "audit", track = "cart")
        static boolean audit(Cart cart) {
            advance(100);
            return cart.total > 0;
        }
    }

    static final class Cached {
        private static final Memo<Integer> SQUARES = Memo.named("square").maxEntries(2).build();

        @Trace(root = true, name = "run")
        static void run() {
            System.out.println(IntStream.of(1, 1, 2, 3, 3, 2, 1).map(Cached::square).sum());
        }

        @Trace(name = "square")
        static int square(int value) {
            return SQUARES.get(() -> {
                advance(1_000);
                return value * value;
            }, value);
        }
    }

    static final class Sampling {
        static void all() {
            for (int time = 0; time < 40; time++) {
                run();
            }
        }

        @Trace(root = true, name = "run")
        static void run() {
            advance(10);
            inside();
        }

        @Trace(name = "inside")
        static void inside() {
            advance(10);
        }
    }

    static final class Disabled {
        private static final Memo<Integer> SQUARES = Memo.named("square").build();

        @Trace(root = true, name = "run", size = "values", memoProbe = true, probeResult = true)
        static int run(int[] values) {
            Spanscope.metric("values", values.length);
            return IntStream.of(values).map(Disabled::square).sum();
        }

        @Trace(name = "square", flow = true)
        static int square(int value) {
            return SQUARES.get(() -> value * value, value);
        }
    }

    public static void main(String[] arguments) throws Exception {
        Spanscope.settings().program("conformance").subtractOverhead(false).autoFlush(false).start();
        switch (arguments[0]) {
            case "nested" -> Nested.run();
            case "recursion" -> Recursion.run();
            case "errors" -> Errors.all();
            case "metrics" -> Metrics.all();
            case "growth" -> Growth.run();
            case "repeated" -> Repeated.run();
            case "inconsistent" -> Inconsistent.run();
            case "parallel" -> Parallel.all();
            case "conflict" -> Conflict.all();
            case "threads" -> Threads.run();
            case "async_interleaved" -> Interleaved.run();
            case "cancelled" -> Cancelled.run();
            case "objects" -> Objects.all();
            case "memo" -> Cached.run();
            case "sampling" -> Sampling.all();
            case "disabled" -> System.out.println(Disabled.run(IntStream.rangeClosed(1, 10).toArray()));
            default -> throw new IllegalArgumentException(arguments[0]);
        }
        Spanscope.flush();
    }
}
