import io.github.gnp50.spanscope.Spanscope;
import io.github.gnp50.spanscope.Trace;
import java.util.List;
import java.util.concurrent.Callable;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

class Threads {
    @Trace(root = true)
    public static void main(String[] arguments) throws Exception {
        // Connects each task with the call that submits it. Works for virtual threads as well.
        ExecutorService pool = Spanscope.executor(Executors.newFixedThreadPool(3));
        pool.invokeAll(List.<Callable<Integer>>of(() -> download(1), () -> download(2), () -> download(3)));
        pool.shutdown();
    }

    @Trace
    static int download(int page) throws Exception {
        Thread.sleep(5);
        return page;
    }
}
