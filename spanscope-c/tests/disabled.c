/* Must compile, link and run without the library. */
#define SPANSCOPE_DISABLED
#include "spanscope.h"

int main(void) {
    int evaluated = 0;
    SPANSCOPE_ROOT("root");
    SPANSCOPE_SPAN("span");
    SPANSCOPE_BEGIN(phase, "phase");
    SPANSCOPE_METRIC("metric", evaluated++);
    SPANSCOPE_ATTRIBUTE("attribute", (evaluated++, "value"));
    SPANSCOPE_OUTCOME((evaluated++, "ok"));
    SPANSCOPE_END(phase);
    SPANSCOPE_ATTACH(0);
    return evaluated;
}
