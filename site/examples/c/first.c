#include <stdio.h>
#include <stdlib.h>
#include "spanscope.h"

static int add_up(const int *numbers, int count) {
    SPANSCOPE_SPAN("add_up"); /* ends with the block */
    int total = 0;
    for (int at = 0; at < count; at++) total += numbers[at];
    return total;
}

static int run(const char **lines, int count) {
    SPANSCOPE_ROOT("run"); /* each call is a run in the report */
    int numbers[16];
    {
        SPANSCOPE_SPAN("parse");
        for (int at = 0; at < count; at++) numbers[at] = atoi(lines[at]);
    }
    SPANSCOPE_METRIC("lines", count);
    return add_up(numbers, count);
}

int main(void) {
    const char *lines[] = {"10", "20", "12"};
    printf("%d\n", run(lines, 3));
    return 0;
}
