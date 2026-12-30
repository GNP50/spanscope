/* What one span costs from C: see `scripts/measure_overhead.py`. */
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include "spanscope.h"

#define CALLS 20000
#define ROUNDS 201

static volatile long sink;

__attribute__((noinline)) static void plain(long value) { sink += value; }

__attribute__((noinline)) static void traced(long value) {
    SPANSCOPE_SPAN("traced");
    sink += value;
}

static double now(void) {
    struct timespec at;
    clock_gettime(CLOCK_MONOTONIC, &at);
    return at.tv_sec * 1e9 + at.tv_nsec;
}

static double run(void (*call)(long)) {
    SPANSCOPE_ROOT("run");
    double start = now();
    for (long at = 0; at < CALLS; at++) call(at);
    return now() - start;
}

static int ascending(const void *left, const void *right) {
    double difference = *(const double *)left - *(const double *)right;
    return (difference > 0) - (difference < 0);
}

int main(void) {
    double found[ROUNDS];
    for (int round = 0; round < ROUNDS; round++) {
        double before = run(plain);
        found[round] = (run(traced) - before) / CALLS;
    }
    qsort(found, ROUNDS, sizeof *found, ascending);
    printf("overhead %.1f\n", found[ROUNDS / 2]);
    return 0;
}
