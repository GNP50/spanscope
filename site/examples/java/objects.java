import io.github.gnp50.spanscope.Trace;
import io.github.gnp50.spanscope.Tracked;

class Objects {
    @Tracked(id = "number")
    static class Cart {
        final int number = 7;
        final int[] prices = {10, 20};
        int total;
    }

    @Trace(root = true)
    public static void main(String[] arguments) {
        Cart cart = new Cart();
        addUp(cart);
        addUp(cart); // changes nothing
        check(cart);
    }

    @Trace(track = "cart")
    static void addUp(Cart cart) {
        cart.total = 0;
        for (int price : cart.prices) {
            cart.total += price;
        }
    }

    @Trace(track = "cart")
    static void check(Cart cart) {
        if (cart.total == 0) {
            throw new IllegalStateException("an empty cart");
        }
    }
}
