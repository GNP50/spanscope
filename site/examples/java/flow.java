import io.github.gnp50.spanscope.Trace;
import java.util.List;

class Flow {
    public static void main(String[] arguments) throws Exception {
        for (int number = 0; number < 12; number++) {
            run(List.of((double) number, number * 10.0, 7.0));
        }
    }

    @Trace(root = true)
    static void run(List<Double> order) throws Exception {
        List<Double> stock = reserveStock(order);
        List<Double> taxes = computeTaxes(order);
        writeInvoice(stock, taxes);
    }

    // It reads its arguments and changes nothing. If it changes something, name both:
    // @Trace(reads = {"order", "this.stock"}, writes = "this.stock")
    @Trace(flow = true)
    static List<Double> reserveStock(List<Double> order) throws Exception {
        Thread.sleep(4);
        return order.stream().map(price -> price + 1).toList();
    }

    @Trace(flow = true)
    static List<Double> computeTaxes(List<Double> order) throws Exception {
        Thread.sleep(3);
        return order.stream().map(price -> price * 0.2).toList();
    }

    @Trace(flow = true)
    static double writeInvoice(List<Double> stock, List<Double> taxes) throws Exception {
        Thread.sleep(1);
        return stock.get(0) + taxes.get(0);
    }
}
