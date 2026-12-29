#include <string.h>
#include <unistd.h>
#include "spanscope.h"

static int shipping_cost(const char *country, int kilograms) {
    SPANSCOPE_SPAN("shipping_cost");
    SPANSCOPE_PROBE_CHECK(); /* compare the results too */
    SPANSCOPE_PROBE_ARG(country, strlen(country));
    SPANSCOPE_PROBE_ARG(&kilograms, sizeof kilograms);
    usleep(1000); /* a slow lookup */
    int cost = (int)strlen(country) * kilograms;
    SPANSCOPE_PROBE_RETURN(&cost, sizeof cost);
    return cost;
}

static void run(void) {
    SPANSCOPE_ROOT("run");
    const char *countries[] = {"IT", "FR", "DE"};
    for (int order = 0; order < 60; order++) shipping_cost(countries[order % 3], 2);
}

int main(void) {
    run();
    return 0;
}
