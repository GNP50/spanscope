// The C++ helpers of the header.
#include <cassert>
#include <numeric>
#include <string>
#include <vector>

#include "spanscope.h"

static double total(const std::vector<double> &values, const std::string &unit, int round) {
    SPANSCOPE_SPAN("total");
    SPANSCOPE_PROBE_CHECK();
    spanscope::probe_arg(values);
    spanscope::probe_arg(unit);
    spanscope::probe_arg(round);
    SPANSCOPE_SIZE(values.size());
    SPANSCOPE_READS(SPANSCOPE_DATA("values", values.data(), values.size() * sizeof(double)),
                    SPANSCOPE_VALUE("round", &round, sizeof round));
    double sum = std::accumulate(values.begin(), values.end(), 0.0);
    SPANSCOPE_WRITES(SPANSCOPE_RETURNED(&sum, sizeof sum));
    return spanscope::probe_return(sum);
}

static std::string name(const std::string &text) {
    SPANSCOPE_SPAN("name");
    SPANSCOPE_PROBE_CHECK();
    spanscope::probe_arg(text);
#ifndef SPANSCOPE_DISABLED
    std::vector<int> numbers(3, 1);
    spanscope_data found = spanscope::data("numbers", numbers);
    spanscope_reads(&found, 1);
    SPANSCOPE_WRITES_NOTHING();
#endif
    return spanscope::probe_return(text + "!");
}

struct Point {
    int x;
};

static void describe_point(const void *object, spanscope_state *state) {
    const Point *point = static_cast<const Point *>(object);
    spanscope_state_field(state, "x", &point->x, sizeof point->x);
}

// An exception ends the span and compares the object, which is still alive.
static void move(Point &point) {
    SPANSCOPE_SPAN("move");
    SPANSCOPE_TRACK("Point", describe_point, &point);
    point.x++;
    throw std::string("moved");
}

int main() {
    SPANSCOPE_ROOT("run");
    std::vector<double> values(8, 1.5);
    for (int call = 0; call < 3; call++) {
        double sum = total(values, "m", 1);
        assert(sum == 12.0);
        (void)sum;
        assert(name("a") == "a!");
    }
    Point point = {0};
    try {
        move(point);
    } catch (const std::string &) {
    }
    assert(point.x == 1);
    return 0;
}
