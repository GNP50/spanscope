import io.github.gnp50.spanscope.Spanscope;
import io.github.gnp50.spanscope.Trace;

class Settings {
    public static void main(String[] arguments) {
        Spanscope.settings()
                .output("checkout.json")
                .sampleRate(0.5) // half of the runs
                .version("1.4.0")
                .start();
        for (int number = 0; number < 10; number++) {
            run();
        }
    }

    @Trace(root = true)
    static void run() {}
}
