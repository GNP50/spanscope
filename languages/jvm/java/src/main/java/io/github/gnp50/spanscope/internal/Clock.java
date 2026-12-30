package io.github.gnp50.spanscope.internal;

import java.lang.management.ManagementFactory;
import java.util.concurrent.atomic.AtomicLong;

/** The time, which tests can control. */
public final class Clock {
    private Clock() {}

    static final boolean IS_FAKE = System.getenv("SPANSCOPE_FAKE_CLOCK") != null;
    private static final AtomicLong FAKE = new AtomicLong();

    static long now() {
        return IS_FAKE ? FAKE.get() : System.nanoTime();
    }

    /** Lets time pass in a test. */
    public static void advance(long nanoseconds) {
        if (IS_FAKE) {
            FAKE.addAndGet(nanoseconds);
        }
    }

    /** Processor time of the process, or -1. */
    static long processor() {
        return IS_FAKE ? -1 : Processor.used();
    }

    private static final class Processor {
        private static final com.sun.management.OperatingSystemMXBean SYSTEM = find();

        private static com.sun.management.OperatingSystemMXBean find() {
            try {
                return ManagementFactory.getPlatformMXBean(com.sun.management.OperatingSystemMXBean.class);
            } catch (LinkageError | RuntimeException error) {
                // A runtime without the module jdk.management.
                return null;
            }
        }

        static long used() {
            return SYSTEM == null ? -1 : SYSTEM.getProcessCpuTime();
        }
    }
}
