/* Unusual uses of the declarations. Built with AddressSanitizer and UBSan where
 * the compiler has them. */
#include <assert.h>
#include <setjmp.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "spanscope.h"

#ifndef SPANSCOPE_DISABLED
static jmp_buf escape;
#endif

typedef struct {
    int *items;
    size_t count;
} list;

static void describe_list(const void *object, spanscope_state *state) {
    const list *seen = (const list *)object;
    spanscope_state_field(state, "items", seen->items, seen->count * sizeof *seen->items);
    spanscope_state_field(state, "count", &seen->count, sizeof seen->count);
    spanscope_state_field(state, "nothing", NULL, 4); /* skipped */
    spanscope_state_field(state, NULL, NULL, 0);
}

/* The items move while the list is tracked. */
static void grow(list *values) {
    SPANSCOPE_SPAN("grow");
    SPANSCOPE_TRACK("List", describe_list, values);
    int *more = (int *)realloc(values->items, 1000 * sizeof *more);
    assert(more != NULL);
    memset(more + values->count, 0, (1000 - values->count) * sizeof *more);
    values->items = more;
    values->count = 1000;
}

#ifndef SPANSCOPE_DISABLED
/* The object is on a stack frame that longjmp() removes: it must not be read. */
static void abandoned(void) {
    list local = {0, 0};
    SPANSCOPE_BEGIN(span, "abandoned");
    spanscope_token track = spanscope_track_begin("List", describe_list, &local);
    (void)track;
    (void)span;
    longjmp(escape, 1);
}

static void jumps(void) {
    SPANSCOPE_SPAN("jumps");
    if (setjmp(escape) == 0) abandoned();
}
#endif

static int cached(int key) {
    static spanscope_cache cache = {"cached", sizeof(int), 4, 1, 0};
    int value = 0;
    if (spanscope_cache_get(&cache, &key, sizeof key, &value)) return value;
    value = key * 3;
    spanscope_cache_put(&cache, &key, sizeof key, &value);
    return value;
}

/* Declarations with nothing to declare, or wrong values. */
static void strange(void) {
    SPANSCOPE_SPAN("strange");
    int value = 1;
    SPANSCOPE_PROBE_CHECK();
    SPANSCOPE_PROBE_ARG(NULL, 0);
    SPANSCOPE_PROBE_ARG(NULL, 8);
    SPANSCOPE_PROBE_ARG(&value, (size_t)-1);
    /* No result: not compared. */
    SPANSCOPE_READS(SPANSCOPE_DATA(NULL, NULL, 8), SPANSCOPE_VALUE("v", &value, 0));
    SPANSCOPE_READS(SPANSCOPE_VALUE("again", &value, sizeof value));
    SPANSCOPE_WRITES_NOTHING();
    SPANSCOPE_WRITES(SPANSCOPE_VALUE("late", &value, sizeof value));
#ifndef SPANSCOPE_DISABLED
    spanscope_reads(NULL, 3);
#endif
}

static void writes_only(int *out) {
    SPANSCOPE_SPAN("writes_only");
    *out = 4;
    SPANSCOPE_WRITES(SPANSCOPE_DATA("out", out, sizeof *out));
}

static void run(void) {
    SPANSCOPE_ROOT("run");
    SPANSCOPE_SIZE(3);
    list values = {(int *)calloc(1, sizeof(int)), 1};
    assert(values.items != NULL);
    grow(&values);
    free(values.items);
#ifndef SPANSCOPE_DISABLED
    jumps();
#endif
    strange();
    int out = 0;
    writes_only(&out);
    for (int key = 0; key < 10; key++) {
        int value = cached(key % 6);
        assert(value == key % 6 * 3);
        (void)value;
    }
}

int main(void) {
    int value = 0;
    /* Without a span there is nothing that they could belong to. */
    SPANSCOPE_SIZE(1);
    SPANSCOPE_PROBE_ARG(&value, sizeof value);
    SPANSCOPE_PROBE_CHECK();
    SPANSCOPE_PROBE_RETURN(&value, sizeof value);
    SPANSCOPE_READS(SPANSCOPE_VALUE("v", &value, sizeof value));
    SPANSCOPE_WRITES_NOTHING();
#ifndef SPANSCOPE_DISABLED
    spanscope_track_end(0);
    spanscope_track_end(12345);
    assert(spanscope_track_begin("List", describe_list, &value) == 0);
    assert(spanscope_track_begin("List", NULL, &value) == 0);
    spanscope_state_id(NULL, 1);
    spanscope_state_field(NULL, "x", &value, sizeof value);
    spanscope_context_join(NULL);
#endif
    assert(spanscope_cache_get(NULL, &value, sizeof value, &value) == 0);
    spanscope_cache_put(NULL, &value, sizeof value, &value);
    run();
    run();
    return 0;
}
