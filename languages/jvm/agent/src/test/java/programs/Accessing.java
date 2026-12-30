package programs;

import io.github.gnp50.spanscope.Trace;
import io.github.gnp50.spanscope.Tracked;
import java.util.ArrayList;
import java.util.List;
import java.util.Objects;
import java.util.function.IntSupplier;

/** Ways in which a method reaches the fields of what it tracks. */
public final class Accessing {
    @Tracked(id = "id")
    static final class Item {
        final int id = 1;
        int price = 3;
    }

    @Tracked(id = "id")
    static final class Order {
        final int id = 7;
        int total;
        long big;
        String name;
        Item item = new Item();
        Order next;
        int[] counts = {1, 2};
        long[][] grid = new long[2][2];
        List<Item> items = new ArrayList<>(List.of(new Item()));

        void touch() {}
    }

    public static void main(String[] arguments) {
        Order order = new Order();
        compound(order);
        paths(order);
        branches(order, true);
        branches(order, false);
        calls(order);
        nested(order);
        reassigned(order, new Order());
        new Accessing().method();
    }

    private static int sink;

    @Trace(track = "order")
    static void compound(Order order) {
        order.total += 2;
        order.total++;
        order.big += 1;
        order.counts[0] += 4;
        order.grid[1][0]++;
        order.item.price += order.total;
    }

    @Trace(track = "order")
    static void paths(Order order) {
        sink = order.item.price;
        sink = order.counts.length + order.counts[1];
        order.items.get(0).price = 5;
        order.grid[0][1] = order.big;
        for (Item one : order.items) {
            sink += one.price;
        }
        for (int at = 0; at < 3; at++) {
            sink += order.total;
        }
    }

    @Trace(track = "order")
    static void branches(Order order, boolean first) {
        sink = first ? order.total : 0;
        sink = first ? order.item.price : order.counts[0];
        if (order.name != null && order.next == null) {
            sink = 1;
        }
    }

    @Trace(track = "order")
    static void calls(Order order) {
        order.touch();
        order.items.size();
        Objects.requireNonNull(order.name == null ? "" : order.name);
        String.valueOf(order);
        Runnable later = order.item.toString()::length;
        IntSupplier bound = order.items::size;
        String text = "total " + order.total;
    }

    @Trace(track = {"order.item"})
    static void nested(Order order) {
        order.item.price = order.total;
    }

    @Trace(track = "order")
    static void reassigned(Order order, Order other) {
        order = other;
        order.total = 1;
    }

    int own;

    void method() {
        new Holder().run();
    }

    static final class Holder {
        int own = 4;

        @Trace(track = "this")
        void run() {
            own = own * 2;
        }
    }
}
