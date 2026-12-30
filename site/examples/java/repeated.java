import io.github.gnp50.spanscope.Trace;

class Repeated {
    @Trace(root = true)
    public static void main(String[] arguments) throws Exception {
        for (int order = 0; order < 60; order++) {
            shippingCost(new String[] {"IT", "FR", "DE"}[order % 3], 2);
        }
    }

    @Trace(memoProbe = true, probeResult = true)
    static double shippingCost(String country, double kilograms) throws Exception {
        Thread.sleep(1); // a slow lookup
        return country.length() * kilograms;
    }
}
