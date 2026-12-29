/* The scenarios of `conformance/scenarios/`, written the usual way for C.
 *
 * `scripts/check_conformance.py` builds spanscope-c with `--cfg spanscope_fake_clock`,
 * where time passes only in `spanscope_clock_advance`. C has no asynchronous
 * functions, so it has no asynchronous scenarios. The first span of a scenario must
 * come first in the file, so each `run` stands before the functions it calls. */
#define _GNU_SOURCE /* pthread_setname_np */
#include <math.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "spanscope.h"

void spanscope_clock_advance(uint64_t nanoseconds);
#define advance spanscope_clock_advance

static void nested_parse(void);
static void nested_token(void);

static void nested(void) {
    SPANSCOPE_ROOT("run");
    advance(100);
    for (int at = 0; at < 3; at++) nested_parse();
    {
        SPANSCOPE_SPAN("report");
        advance(400);
    }
    advance(7);
}

/* The C interface has no tags. */
static void nested_parse(void) {
    SPANSCOPE_SPAN("parse");
    advance(200);
    nested_token();
    nested_token();
}

static void nested_token(void) {
    SPANSCOPE_SPAN("token");
    advance(50);
}

static void visit(unsigned depth);

static void recursion(void) {
    SPANSCOPE_ROOT("run");
    visit(40);
    visit(2);
}

static void visit(unsigned depth) {
    SPANSCOPE_SPAN("visit");
    advance(10);
    if (depth > 1) visit(depth - 1);
    advance(1);
}

static int outer(void);
static int inner(void);

/* C reports a failure with a result, so every call returns as usual. */
static int errors(int caught) {
    SPANSCOPE_ROOT("run");
    advance(10);
    if (outer() != 0 && !caught) return -1;
    advance(10);
    return 0;
}

static int outer(void) {
    SPANSCOPE_SPAN("outer");
    advance(20);
    if (inner() != 0) return -1;
    advance(1000);
    return 0;
}

static int inner(void) {
    SPANSCOPE_SPAN("inner");
    advance(30);
    return -1;
}

static void inside(void);

static void metrics(unsigned round) {
    SPANSCOPE_ROOT("run");
    SPANSCOPE_METRIC("rows", 10 * round);
    SPANSCOPE_METRIC("ratio", 0.5);
    SPANSCOPE_METRIC("invalid", NAN);
    SPANSCOPE_ATTRIBUTE("source", "csv");
    SPANSCOPE_ATTRIBUTE("citt\xc3\xa0", "Milano");
    inside();
    SPANSCOPE_OUTCOME(round == 0 ? "empty" : "ok");
    advance(10);
}

static void inside(void) {
    SPANSCOPE_SPAN("inside");
    advance(10);
    SPANSCOPE_METRIC("ratio", 0.75);
    static char long_text[5001];
    memset(long_text, 'x', sizeof long_text - 1);
    SPANSCOPE_ATTRIBUTE("long", long_text);
}

static void search(uint64_t size);

static void growth(void) {
    SPANSCOPE_ROOT("run");
    for (uint64_t size = 8; size <= 256; size *= 2)
        for (int again = 0; again < 3; again++) search(size);
}

static void search(uint64_t size) {
    SPANSCOPE_SPAN("search");
    SPANSCOPE_SIZE(size);
    advance(100 * size * size);
}

static double eta(double length, int64_t rate);

static void repeated(void) {
    SPANSCOPE_ROOT("run");
    for (int call = 0; call < 30; call++) eta(1.5, call % 3);
}

static double eta(double length, int64_t rate) {
    SPANSCOPE_SPAN("eta");
    SPANSCOPE_PROBE_CHECK();
    SPANSCOPE_PROBE_ARG(&length, sizeof length);
    SPANSCOPE_PROBE_ARG(&rate, sizeof rate);
    advance(1000);
    double result = length * (double)rate;
    SPANSCOPE_PROBE_RETURN(&result, sizeof result);
    return result;
}

static void next_id(const char *kind, int64_t counter, char *id, size_t size);

static void inconsistent(void) {
    SPANSCOPE_ROOT("run");
    char id[32];
    for (int call = 0; call < 20; call++) next_id("order", call, id, sizeof id);
}

static void next_id(const char *kind, int64_t counter, char *id, size_t size) {
    SPANSCOPE_SPAN("next_id");
    SPANSCOPE_PROBE_CHECK();
    SPANSCOPE_PROBE_ARG(kind, strlen(kind)); /* the key is `kind` alone */
    advance(1000);
    snprintf(id, size, "%s-%lld", kind, (long long)counter);
    SPANSCOPE_PROBE_RETURN(id, strlen(id));
}

typedef struct {
    double values[8];
} list;

static list stock(const list *order);
static list rates(const list *order);
static list combine(const list *stock, const list *rates);

static void parallel(const list *order) {
    SPANSCOPE_ROOT("run");
    advance(10);
    list in_stock = stock(order);
    list in_rates = rates(order);
    combine(&in_stock, &in_rates);
    advance(10);
}

static list stock(const list *order) {
    SPANSCOPE_SPAN("stock");
    SPANSCOPE_READS(SPANSCOPE_DATA("order", order, sizeof *order));
    advance(4000);
    list result;
    for (int at = 0; at < 8; at++) result.values[at] = order->values[at] + 1.0;
    SPANSCOPE_WRITES(SPANSCOPE_RETURNED(&result, sizeof result));
    return result;
}

static list rates(const list *order) {
    SPANSCOPE_SPAN("rates");
    SPANSCOPE_READS(SPANSCOPE_DATA("order", order, sizeof *order));
    advance(3000);
    list result;
    for (int at = 0; at < 8; at++) result.values[at] = order->values[at] * 2.0;
    SPANSCOPE_WRITES(SPANSCOPE_RETURNED(&result, sizeof result));
    return result;
}

static list combine(const list *stock, const list *rates) {
    SPANSCOPE_SPAN("combine");
    SPANSCOPE_READS(SPANSCOPE_DATA("stock", stock, sizeof *stock),
                    SPANSCOPE_DATA("rates", rates, sizeof *rates));
    advance(1000);
    list result;
    for (int at = 0; at < 8; at++)
        result.values[at] = stock->values[at] * rates->values[at];
    SPANSCOPE_WRITES(SPANSCOPE_RETURNED(&result, sizeof result));
    return result;
}

static void add(list *totals);
static void scale(list *totals);

static void conflict(list *totals) {
    SPANSCOPE_ROOT("run");
    add(totals);
    scale(totals);
}

static void add(list *totals) {
    SPANSCOPE_SPAN("add");
    SPANSCOPE_READS(SPANSCOPE_DATA("totals", totals, sizeof *totals));
    advance(2000);
    for (int at = 0; at < 8; at++) totals->values[at] += 1.0;
    SPANSCOPE_WRITES(SPANSCOPE_DATA("totals", totals, sizeof *totals));
}

static void scale(list *totals) {
    SPANSCOPE_SPAN("scale");
    SPANSCOPE_READS(SPANSCOPE_DATA("totals", totals, sizeof *totals));
    advance(2000);
    for (int at = 0; at < 8; at++) totals->values[at] *= 3.0;
    SPANSCOPE_WRITES(SPANSCOPE_DATA("totals", totals, sizeof *totals));
}

static void load(void);

static void *worker(void *context) {
#ifdef __APPLE__
    pthread_setname_np("worker");
#else
    pthread_setname_np(pthread_self(), "worker");
#endif
    SPANSCOPE_ATTACH((const spanscope_context *)context);
    load();
    return NULL;
}

static void threads(void) {
    SPANSCOPE_ROOT("run");
    advance(100);
    for (int round = 0; round < 2; round++) {
        spanscope_context *context = spanscope_context_capture();
        pthread_t thread;
        if (pthread_create(&thread, NULL, worker, context) != 0) exit(1);
        pthread_join(thread, NULL);
        spanscope_context_join(context);
        spanscope_context_release(context);
        advance(50);
    }
}

static void load(void) {
    SPANSCOPE_SPAN("load");
    advance(300);
}

typedef struct {
    uint64_t id;
    int64_t items[3];
    int64_t total;
} cart;

static void describe_cart(const void *object, spanscope_state *state) {
    const cart *seen = (const cart *)object;
    spanscope_state_id(state, seen->id);
    spanscope_state_field(state, "items", seen->items, sizeof seen->items);
    spanscope_state_field(state, "total", &seen->total, sizeof seen->total);
}

static void reprice(cart *basket);
static int audit(const cart *basket);

static void objects(cart *carts, size_t count) {
    SPANSCOPE_ROOT("run");
    for (size_t at = 0; at < count; at++) {
        audit(&carts[at]);
        reprice(&carts[at]); /* the second time the total is right already */
        reprice(&carts[at]);
        audit(&carts[at]);
    }
}

static void reprice(cart *basket) {
    SPANSCOPE_SPAN("reprice");
    SPANSCOPE_TRACK("Cart", describe_cart, basket);
    advance(200);
    basket->total = basket->items[0] + basket->items[1] + basket->items[2];
}

static int audit(const cart *basket) {
    SPANSCOPE_SPAN("audit");
    SPANSCOPE_TRACK("Cart", describe_cart, basket);
    advance(100);
    return basket->total > 0;
}

static int64_t square(int64_t value);

static int64_t memo(void) {
    SPANSCOPE_ROOT("run");
    static const int64_t values[] = {1, 1, 2, 3, 3, 2, 1};
    int64_t sum = 0;
    for (size_t at = 0; at < sizeof values / sizeof *values; at++)
        sum += square(values[at]);
    return sum;
}

static int64_t square(int64_t value) {
    static spanscope_cache cache = SPANSCOPE_CACHE("square", sizeof(int64_t), 2);
    SPANSCOPE_SPAN("square");
    int64_t result;
    if (spanscope_cache_get(&cache, &value, sizeof value, &result)) return result;
    advance(1000);
    result = value * value;
    spanscope_cache_put(&cache, &value, sizeof value, &result);
    return result;
}

static void sampled(void);

static void sampling(void) {
    SPANSCOPE_ROOT("run");
    advance(10);
    sampled();
}

static void sampled(void) {
    SPANSCOPE_SPAN("inside");
    advance(10);
}

static int64_t cached_square(int64_t value);

static int64_t disabled(const int64_t *values, size_t count) {
    SPANSCOPE_ROOT("run");
    SPANSCOPE_SIZE(count);
    SPANSCOPE_PROBE_CHECK();
    SPANSCOPE_PROBE_ARG(values, count * sizeof *values);
    SPANSCOPE_METRIC("values", count);
    int64_t sum = 0;
    for (size_t at = 0; at < count; at++) sum += cached_square(values[at]);
    SPANSCOPE_PROBE_RETURN(&sum, sizeof sum);
    return sum;
}

static int64_t cached_square(int64_t value) {
    static spanscope_cache cache = SPANSCOPE_CACHE("square", sizeof(int64_t), 0);
    SPANSCOPE_SPAN("square");
    SPANSCOPE_READS(SPANSCOPE_VALUE("value", &value, sizeof value));
    int64_t result;
    if (!spanscope_cache_get(&cache, &value, sizeof value, &result)) {
        result = value * value;
        spanscope_cache_put(&cache, &value, sizeof value, &result);
    }
    SPANSCOPE_WRITES(SPANSCOPE_RETURNED(&result, sizeof result));
    return result;
}

static list numbers(unsigned start) {
    list made;
    for (int at = 0; at < 8; at++) made.values[at] = (double)(start * 10 + (unsigned)at);
    return made;
}

int main(int argc, char **argv) {
    if (argc != 2) return 2;
    const char *scenario = argv[1];
    setenv("SPANSCOPE_PROGRAM", "conformance", 1);
    setenv("SPANSCOPE_SUBTRACT_OVERHEAD", "false", 1);
    setenv("SPANSCOPE_AUTO_FLUSH", "false", 1);
    if (spanscope_init(NULL) != 0) {
        fprintf(stderr, "%s\n", spanscope_last_error());
        return 1;
    }
#define IS(name) (strcmp(scenario, name) == 0)
    if (IS("nested")) {
        nested();
    } else if (IS("recursion")) {
        recursion();
    } else if (IS("errors")) {
        errors(1);
        errors(0);
    } else if (IS("metrics")) {
        for (unsigned round = 0; round < 3; round++) metrics(round);
    } else if (IS("growth")) {
        growth();
    } else if (IS("repeated")) {
        repeated();
    } else if (IS("inconsistent")) {
        inconsistent();
    } else if (IS("parallel") || IS("conflict")) {
        for (unsigned run = 1; run < 13; run++) {
            list made = numbers(run);
            if (IS("parallel"))
                parallel(&made);
            else
                conflict(&made);
        }
    } else if (IS("threads")) {
        threads();
    } else if (IS("objects")) {
        for (int round = 0; round < 2; round++) {
            cart carts[] = {{7, {7, 20, 30}, 0}, {8, {8, 20, 30}, 0}};
            objects(carts, 2);
        }
    } else if (IS("memo")) {
        printf("%lld\n", (long long)memo());
    } else if (IS("sampling")) {
        for (int run = 0; run < 40; run++) sampling();
    } else if (IS("disabled")) {
        static const int64_t values[] = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10};
        printf("%lld\n", (long long)disabled(values, 10));
    } else {
        fprintf(stderr, "no such scenario: %s\n", scenario);
        return 2;
    }
    /* Fails, as it should, when collection is switched off. */
    spanscope_flush();
    return 0;
}
