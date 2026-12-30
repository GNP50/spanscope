import io.github.gnp50.spanscope.Memo;
import io.github.gnp50.spanscope.Trace;

class Cache {
    static final Memo<Double> COSTS = Memo.named("shippingCost").maxEntries(1_000).build();

    @Trace(root = true)
    public static void main(String[] arguments) throws Exception {
        for (int order = 0; order < 60; order++) {
            shippingCost(new String[] {"IT", "FR", "DE"}[order % 3], 2);
        }
    }

    // The key, after the work, holds everything that the result depends on.
    @Trace
    static double shippingCost(String country, double kilograms) throws Exception {
        return COSTS.get(() -> {
            Thread.sleep(1); // a slow lookup
            return country.length() * kilograms;
        }, country, kilograms);
    }
}
