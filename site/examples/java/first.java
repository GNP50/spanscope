import io.github.gnp50.spanscope.Spanscope;
import io.github.gnp50.spanscope.Trace;
import java.util.List;

class First {
    public static void main(String[] arguments) {
        System.out.println(run(List.of("10", "20", "12")));
    }

    @Trace(root = true)
    static int run(List<String> lines) {
        Spanscope.metric("lines", lines.size());
        return addUp(parse(lines));
    }

    @Trace
    static List<Integer> parse(List<String> lines) {
        return lines.stream().map(Integer::parseInt).toList();
    }

    @Trace
    static int addUp(List<Integer> numbers) {
        return numbers.stream().mapToInt(number -> number).sum();
    }
}
