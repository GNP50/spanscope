/* Unusual uses of the C interface; checks itself and leaves a profile. */
#include <pthread.h>
#include <stdio.h>
#include <string.h>

#include "spanscope.h"

#define CHECK(condition)                                                       \
    do {                                                                       \
        if (!(condition)) {                                                    \
            fprintf(stderr, "line %d: %s\n", __LINE__, #condition);            \
            return 1;                                                          \
        }                                                                      \
    } while (0)

static void *foreign(void *token) {
    spanscope_exit(*(spanscope_token *)token); /* another thread's span */
    SPANSCOPE_SPAN("foreign");
    return NULL;
}

static int early_return(int value) {
    SPANSCOPE_SPAN("early_return");
    if (value) return value;
    SPANSCOPE_SPAN("not_reached");
    return 0;
}

int main(int argc, char **argv) {
    CHECK(argc == 2);
    spanscope_exit(0);
    spanscope_exit(12345);
    CHECK(spanscope_init(argv[1]) == 0);
    CHECK(strcmp(spanscope_last_error(), "") == 0);
    CHECK(spanscope_init(NULL) == 0);
    CHECK(spanscope_init("other.json") == -1);
    CHECK(strstr(spanscope_last_error(), "already started") != NULL);

    CHECK(spanscope_enter(NULL) == 0);
    CHECK(spanscope_context_attach(NULL) == 0);
    spanscope_context_release(NULL);
    spanscope_metric(NULL, 1);
    spanscope_attribute("name", NULL);
    spanscope_outcome(NULL);

    SPANSCOPE_BEGIN_ROOT(run, "run");
    CHECK(run != 0);
    char name[] = "copied";
    SPANSCOPE_METRIC(name, 7);
    memset(name, 'x', sizeof name - 1);
    SPANSCOPE_ATTRIBUTE("bytes", "caf\xe9"); /* not UTF-8 */
    SPANSCOPE_OUTCOME("done");

    pthread_t thread;
    CHECK(pthread_create(&thread, NULL, foreign, &run) == 0);
    pthread_join(thread, NULL);
    CHECK(early_return(3) == 3);

    SPANSCOPE_BEGIN(forgotten, "forgotten");
    CHECK(forgotten != 0);
    SPANSCOPE_END(run); /* closes "forgotten" too */
    SPANSCOPE_END(forgotten);
    CHECK(spanscope_flush() == 0);
    return 0;
}
