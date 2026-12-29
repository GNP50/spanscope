#include <stddef.h>
#include "spanscope.h"

static size_t unique(const int *items, size_t count, int *seen) {
    SPANSCOPE_SPAN("unique");
    SPANSCOPE_SIZE(count);
    size_t found = 0;
    for (size_t at = 0; at < count; at++) {
        size_t known = 0;
        while (known < found && seen[known] != items[at]) known++;
        if (known == found) seen[found++] = items[at];
    }
    return found;
}

static void run(void) {
    SPANSCOPE_ROOT("run");
    static int items[8000], seen[8000];
    for (int at = 0; at < 8000; at++) items[at] = at;
    for (size_t size = 500; size <= 8000; size *= 2)
        for (int again = 0; again < 3; again++) unique(items, size, seen);
}

int main(void) {
    run();
    return 0;
}
