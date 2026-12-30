#include <assert.h>
#include <stddef.h>
#include "spanscope.h"

typedef struct {
    int number;
    int *prices;
    size_t count;
    int total;
} cart;

/* The fields to compare, and what identifies a cart. */
static void describe_cart(const void *object, spanscope_state *state) {
    const cart *seen = object;
    spanscope_state_id(state, (uint64_t)seen->number);
    spanscope_state_field(state, "prices", seen->prices, seen->count * sizeof *seen->prices);
    spanscope_state_field(state, "total", &seen->total, sizeof seen->total);
}

static void add_up(cart *basket) {
    SPANSCOPE_SPAN("add_up");
    SPANSCOPE_TRACK("Cart", describe_cart, basket); /* compared again at the end */
    int total = 0;
    for (size_t at = 0; at < basket->count; at++) total += basket->prices[at];
    basket->total = total;
}

static void check(const cart *basket) {
    SPANSCOPE_SPAN("check");
    SPANSCOPE_TRACK("Cart", describe_cart, basket);
    assert(basket->total > 0);
    (void)basket;
}

static void run(cart *basket) {
    SPANSCOPE_ROOT("run");
    add_up(basket);
    add_up(basket); /* changes nothing */
    check(basket);
}

int main(void) {
    int prices[] = {10, 20};
    cart basket = {7, prices, 2, 0};
    run(&basket);
    return 0;
}
