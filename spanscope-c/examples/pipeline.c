/* A small program that uses every part of the C interface.
 *
 *   cargo build --release -p spanscope-c
 *   cc -Ispanscope-c/include spanscope-c/examples/pipeline.c \
 *      target/release/libspanscope_c.a -lpthread -ldl -lm -o pipeline
 *   ./pipeline profile.json
 */
#include <pthread.h>
#include <stdio.h>

#include "spanscope.h"

#define WORKERS 2

struct job {
    spanscope_context *parent;
    unsigned rounds;
    unsigned result;
};

static unsigned mix(unsigned value, unsigned rounds) {
    SPANSCOPE_SPAN(__func__);
    for (unsigned i = 0; i < rounds; i++) value = value * 1664525u + 1013904223u;
    return value;
}

static void *work(void *argument) {
    struct job *job = argument;
    SPANSCOPE_ATTACH(job->parent); /* this thread's spans go below "batch" */
    SPANSCOPE_SPAN("worker");
    job->result = mix(job->rounds, job->rounds);
    return NULL;
}

static int run_batch(int number) {
    SPANSCOPE_ROOT("batch");
    SPANSCOPE_ATTRIBUTE("kind", number % 2 ? "odd" : "even");
    pthread_t threads[WORKERS];
    struct job jobs[WORKERS];
    spanscope_context *here = spanscope_context_capture();
    for (int i = 0; i < WORKERS; i++) {
        jobs[i] = (struct job){here, 100000u * (unsigned)(number + 1), 0};
        if (pthread_create(&threads[i], NULL, work, &jobs[i]) != 0) return -1;
    }
    unsigned total = 0;
    {
        SPANSCOPE_SPAN("join");
        for (int i = 0; i < WORKERS; i++) {
            pthread_join(threads[i], NULL);
            total += jobs[i].result;
        }
    }
    spanscope_context_release(here);
    SPANSCOPE_METRIC("total", total);
    SPANSCOPE_OUTCOME("ok");
    return 0;
}

int main(int argc, char **argv) {
    if (spanscope_init(argc > 1 ? argv[1] : NULL) != 0) {
        fprintf(stderr, "%s\n", spanscope_last_error());
        return 1;
    }
    for (int i = 0; i < 4; i++) {
        if (run_batch(i) != 0) return 1;
    }
    return 0; /* the profile is written at exit */
}
