import io.github.gnp50.spanscope.Spanscope;
import io.github.gnp50.spanscope.Trace;
import io.github.gnp50.spanscope.Tracked;
import java.util.ArrayList;
import java.util.List;
import java.util.stream.IntStream;

/** The program behind the live report: a shop that handles orders. */
class Tour {
    static final String[] COUNTRIES = {"IT", "FR", "DE"};

    @Tracked(id = "number")
    static class Cart {
        final int number;
        final List<Double> prices = new ArrayList<>();
        double total;

        Cart(int number) {
            this.number = number;
        }
    }

    public static void main(String[] arguments) throws Exception {
        for (int number = 0; number < 60; number++) {
            handleOrder(number);
        }
    }

    @Trace(root = true)
    static void handleOrder(int number) throws Exception {
        int items = 8_000 >> number % 6;
        String country = COUNTRIES[number % 3];
        Spanscope.metric("items", items);
        Spanscope.attribute("country", country);
        Cart cart = new Cart(number % 4);
        for (int code : unique(IntStream.range(0, items).boxed().toList()).subList(0, 8)) {
            cart.prices.add((double) code + number);
        }
        addUp(cart);
        shippingCost(country);
        List<Double> stock = reserveStock(cart.prices);
        List<Double> taxes = computeTaxes(cart.prices);
        writeInvoice(stock, taxes);
        Spanscope.outcome(number % 10 == 9 ? "refused" : "paid");
    }

    @Trace(size = "codes")
    static List<Integer> unique(List<Integer> codes) {
        List<Integer> seen = new ArrayList<>();
        for (Integer code : codes) {
            if (!seen.contains(code)) {
                seen.add(code);
            }
        }
        return seen;
    }

    @Trace(track = "cart")
    static void addUp(Cart cart) {
        cart.total = cart.prices.stream().mapToDouble(price -> price).sum();
    }

    @Trace(memoProbe = true, probeResult = true)
    static int shippingCost(String country) throws Exception {
        Thread.sleep(1);
        return country.length();
    }

    @Trace(flow = true)
    static List<Double> reserveStock(List<Double> prices) throws Exception {
        Thread.sleep(4);
        return prices.stream().map(price -> price + 1).toList();
    }

    @Trace(flow = true)
    static List<Double> computeTaxes(List<Double> prices) throws Exception {
        Thread.sleep(3);
        return prices.stream().map(price -> price * 0.2).toList();
    }

    @Trace(flow = true)
    static double writeInvoice(List<Double> stock, List<Double> taxes) throws Exception {
        Thread.sleep(1);
        return stock.get(0) + taxes.get(0);
    }
}
