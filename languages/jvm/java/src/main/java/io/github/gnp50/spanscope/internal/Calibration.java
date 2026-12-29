package io.github.gnp50.spanscope.internal;

import io.github.gnp50.spanscope.Span;

/** Finds what a call costs, inside of its own time and to its caller. */
final class Calibration {
    private Calibration() {}

    private static final int CALLS = 200;
    /** Long enough for the compiler of the JVM. */
    private static final long TIME = 40_000_000;

    static void run() {
        Local local = Local.apart();
        Local before = Local.replace(local);
        try {
            Site site = Site.of("spanscope.calibrate", "", 0);
            if (!site.isValid()) {
                return;
            }
            long inner = Long.MAX_VALUE;
            long outer = Long.MAX_VALUE;
            long begin = Clock.now();
            // Most calls are inside another one, and then counting what they allocate costs more.
            Span around = Span.open(site, 0);
            while (Clock.now() - begin < TIME) {
                synchronized (local.recorder) {
                    local.recorder.forget();
                }
                long start = Clock.now();
                for (int call = 0; call < CALLS; call++) {
                    Span.open(site, 0).close();
                }
                long total = Clock.now() - start;
                long inside;
                synchronized (local.recorder) {
                    inside = local.recorder.inside();
                }
                inner = Math.min(inner, inside / CALLS);
                outer = Math.min(outer, (total - inside) / CALLS);
            }
            around.close();
            Engine.calibrate(inner, Math.max(outer, 0));
        } finally {
            Local.replace(before);
        }
    }
}
