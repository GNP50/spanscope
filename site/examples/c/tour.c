/* The program behind the live report: a shop that handles orders. */
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <unistd.h>
#include "spanscope.h"

#define PRICES 8

typedef struct {
    int number;
    double prices[PRICES];
    double total;
} cart;

static void describe_cart(const void *object, spanscope_state *state) {
    const cart *seen = object;
    spanscope_state_id(state, (uint64_t)seen->number);
    spanscope_state_field(state, "prices", seen->prices, sizeof seen->prices);
    spanscope_state_field(state, "total", &seen->total, sizeof seen->total);
}

static size_t unique(const int *codes, size_t count, int *seen) {
    SPANSCOPE_SPAN("unique");
    SPANSCOPE_SIZE(count);
    size_t found = 0;
    for (size_t at = 0; at < count; at++) {
        size_t known = 0;
        while (known < found && seen[known] != codes[at]) known++;
        if (known == found) seen[found++] = codes[at];
    }
    return found;
}

static void add_up(cart *basket) {
    SPANSCOPE_SPAN("add_up");
    SPANSCOPE_TRACK("Cart", describe_cart, basket);
    double total = 0;
    for (int at = 0; at < PRICES; at++) total += basket->prices[at];
    basket->total = total;
}

static int shipping_cost(const char *country) {
    SPANSCOPE_SPAN("shipping_cost");
    SPANSCOPE_PROBE_CHECK();
    SPANSCOPE_PROBE_ARG(country, strlen(country));
    usleep(1000);
    int cost = (int)strlen(country);
    SPANSCOPE_PROBE_RETURN(&cost, sizeof cost);
    return cost;
}

static void reserve_stock(const double *prices, double *stock) {
    SPANSCOPE_SPAN("reserve_stock");
    SPANSCOPE_READS(SPANSCOPE_DATA("prices", prices, PRICES * sizeof *prices));
    usleep(4000);
    for (int at = 0; at < PRICES; at++) stock[at] = prices[at] + 1.0;
    SPANSCOPE_WRITES(SPANSCOPE_DATA("stock", stock, PRICES * sizeof *stock));
}

static void compute_taxes(const double *prices, double *taxes) {
    SPANSCOPE_SPAN("compute_taxes");
    SPANSCOPE_READS(SPANSCOPE_DATA("prices", prices, PRICES * sizeof *prices));
    usleep(3000);
    for (int at = 0; at < PRICES; at++) taxes[at] = prices[at] * 0.2;
    SPANSCOPE_WRITES(SPANSCOPE_DATA("taxes", taxes, PRICES * sizeof *taxes));
}

static double write_invoice(const double *stock, const double *taxes) {
    SPANSCOPE_SPAN("write_invoice");
    SPANSCOPE_READS(SPANSCOPE_DATA("stock", stock, PRICES * sizeof *stock),
                    SPANSCOPE_DATA("taxes", taxes, PRICES * sizeof *taxes));
    usleep(1000);
    double total = 0;
    for (int at = 0; at < PRICES; at++) total += stock[at] + taxes[at];
    SPANSCOPE_WRITES(SPANSCOPE_RETURNED(&total, sizeof total));
    return total;
}

static void handle_order(int number) {
    SPANSCOPE_ROOT("handle_order");
    const char *countries[] = {"IT", "FR", "DE"};
    size_t items = (size_t)250 << number % 6;
    const char *country = countries[number % 3];
    SPANSCOPE_METRIC("items", items);
    SPANSCOPE_ATTRIBUTE("country", country);

    static int codes[8000], seen[8000];
    for (size_t at = 0; at < items; at++) codes[at] = (int)at;
    unique(codes, items, seen);

    cart basket = {number % 4, {0}, 0};
    for (int at = 0; at < PRICES; at++) basket.prices[at] = codes[at] + number;
    add_up(&basket);
    shipping_cost(country);
    double stock[PRICES], taxes[PRICES];
    reserve_stock(basket.prices, stock);
    compute_taxes(basket.prices, taxes);
    write_invoice(stock, taxes);
    SPANSCOPE_OUTCOME(number % 10 == 9 ? "refused" : "paid");
}

int main(void) {
    for (int number = 0; number < 60; number++) handle_order(number);
    return 0;
}
