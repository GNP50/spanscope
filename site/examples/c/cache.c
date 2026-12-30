#include <string.h>
#include <unistd.h>
#include "spanscope.h"

static int shipping_cost(const char country[3], int kilograms) {
    static spanscope_cache cache = SPANSCOPE_CACHE("shipping_cost", sizeof(int), 1000);
    SPANSCOPE_SPAN("shipping_cost");
    /* Everything that the result depends on, without the padding of a struct. */
    char key[3 + sizeof kilograms];
    memcpy(key, country, 3);
    memcpy(key + 3, &kilograms, sizeof kilograms);
    int cost;
    if (spanscope_cache_get(&cache, key, sizeof key, &cost)) return cost;
    usleep(1000); /* a slow lookup */
    cost = (int)strlen(country) * kilograms;
    spanscope_cache_put(&cache, key, sizeof key, &cost);
    return cost;
}

static void run(void) {
    SPANSCOPE_ROOT("run");
    const char countries[][3] = {"IT", "FR", "DE"};
    for (int order = 0; order < 60; order++) shipping_cost(countries[order % 3], 2);
}

int main(void) {
    run();
    return 0;
}
