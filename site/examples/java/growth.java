import io.github.gnp50.spanscope.Trace;
import java.util.ArrayList;
import java.util.List;
import java.util.stream.IntStream;

class Growth {
    @Trace(root = true)
    public static void main(String[] arguments) {
        // The largest first: the JVM still compiles the method during the first calls.
        for (int size : new int[] {8_000, 4_000, 2_000, 1_000, 500}) {
            for (int time = 0; time < 5; time++) {
                unique(IntStream.range(0, size).boxed().toList());
            }
        }
    }

    @Trace(size = "items")
    static List<Integer> unique(List<Integer> items) {
        List<Integer> seen = new ArrayList<>();
        for (Integer item : items) {
            if (!seen.contains(item)) {
                seen.add(item);
            }
        }
        return seen;
    }
}
