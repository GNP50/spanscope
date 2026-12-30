import io.github.gnp50.spanscope.Trace;
import java.util.Arrays;

/** What one traced call costs beyond the plain call: see `scripts/measure_overhead.py`. */
public class Overhead {
    private static final int CALLS = 20_000;
    private static final int ROUNDS = 201;
    private static long sink;

    public static void main(String[] arguments) {
        double[] found = new double[ROUNDS];
        // The first rounds only let the compiler do its work.
        for (int round = -ROUNDS; round < ROUNDS; round++) {
            long plain = plain();
            long traced = traced();
            if (round >= 0) {
                found[round] = (double) (traced - plain) / CALLS;
            }
        }
        Arrays.sort(found);
        System.out.println("overhead " + found[ROUNDS / 2] + " (" + sink + ")");
    }

    static int body(int value) {
        return value + 1;
    }

    @Trace
    static int marked(int value) {
        return value + 1;
    }

    @Trace(root = true)
    static long plain() {
        long start = System.nanoTime();
        for (int at = 0; at < CALLS; at++) {
            sink += body(at);
        }
        return System.nanoTime() - start;
    }

    @Trace(root = true)
    static long traced() {
        long start = System.nanoTime();
        for (int at = 0; at < CALLS; at++) {
            sink += marked(at);
        }
        return System.nanoTime() - start;
    }
}
