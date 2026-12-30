#include <unistd.h>
#include "spanscope.h"

#define ITEMS 8

static void reserve_stock(const double *order, double *stock) {
    SPANSCOPE_SPAN("reserve_stock");
    SPANSCOPE_READS(SPANSCOPE_DATA("order", order, ITEMS * sizeof *order));
    usleep(4000);
    for (int at = 0; at < ITEMS; at++) stock[at] = order[at] + 1.0;
    SPANSCOPE_WRITES(SPANSCOPE_DATA("stock", stock, ITEMS * sizeof *stock));
}

static void compute_taxes(const double *order, double *taxes) {
    SPANSCOPE_SPAN("compute_taxes");
    SPANSCOPE_READS(SPANSCOPE_DATA("order", order, ITEMS * sizeof *order));
    usleep(3000);
    for (int at = 0; at < ITEMS; at++) taxes[at] = order[at] * 0.2;
    SPANSCOPE_WRITES(SPANSCOPE_DATA("taxes", taxes, ITEMS * sizeof *taxes));
}

static double write_invoice(const double *stock, const double *taxes) {
    SPANSCOPE_SPAN("write_invoice");
    SPANSCOPE_READS(SPANSCOPE_DATA("stock", stock, ITEMS * sizeof *stock),
                    SPANSCOPE_DATA("taxes", taxes, ITEMS * sizeof *taxes));
    usleep(1000);
    double total = 0;
    for (int at = 0; at < ITEMS; at++) total += stock[at] + taxes[at];
    SPANSCOPE_WRITES(SPANSCOPE_RETURNED(&total, sizeof total));
    return total;
}

static void run(const double *order) {
    SPANSCOPE_ROOT("run");
    double stock[ITEMS], taxes[ITEMS];
    reserve_stock(order, stock);
    compute_taxes(order, taxes);
    write_invoice(stock, taxes);
}

int main(void) {
    for (int number = 1; number <= 12; number++) {
        double order[ITEMS];
        for (int item = 0; item < ITEMS; item++) order[item] = number * 10 + item;
        run(order);
    }
    return 0;
}
