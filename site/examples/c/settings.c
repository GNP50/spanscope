#include <stdio.h>
#include "spanscope.h"

static void run(void) { SPANSCOPE_ROOT("run"); }

int main(void) {
    spanscope_init("checkout.json"); /* the rest comes from SPANSCOPE_* */
    for (int number = 0; number < 10; number++) run();
    if (spanscope_flush() != 0) fprintf(stderr, "no profile was written\n");
    return 0;
}
