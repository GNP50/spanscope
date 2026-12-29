package io.github.gnp50.spanscope.internal;

import static io.github.gnp50.spanscope.internal.Wire.*;

import java.lang.management.ManagementFactory;

/**
 * Counts the bytes that the calls allocate, with the counter that the JVM keeps for each platform
 * thread. What spanscope allocates is left out: everything of its own runs between {@link #hold}
 * and {@link #release}. The counter is read at the start, for what the program has allocated
 * since the last time, and again at the end, to forget what happened in between.
 *
 * <p>The JVM does not count for virtual threads, so their calls say that they are not counted.
 */
public final class Allocations {
    private Allocations() {}

    /** Null when this JVM does not count. */
    private static final com.sun.management.ThreadMXBean THREADS = find();

    private static com.sun.management.ThreadMXBean find() {
        try {
            return ManagementFactory.getThreadMXBean() instanceof com.sun.management.ThreadMXBean bean
                    && bean.isThreadAllocatedMemorySupported() && bean.isThreadAllocatedMemoryEnabled() ? bean : null;
        } catch (LinkageError | RuntimeException error) {
            // A runtime without the module jdk.management.
            return null;
        }
    }

    /** Work of spanscope begins on this thread. Returns what {@link #release} needs. */
    public static Local hold() {
        if (THREADS == null) {
            return null;
        }
        Local local = Local.current();
        if (local.holds++ == 0 && !local.isVirtual) {
            record(local);
        }
        return local;
    }

    /** What {@link #release} needs, for code that could not keep it. */
    static Local counting() {
        return THREADS == null ? null : Local.existing();
    }

    /** It ends. */
    public static void release(Local local) {
        // Without an open call nobody asks, and the next call begins with a hold.
        if (local != null && --local.holds == 0 && !local.isVirtual && local.top != null) {
            local.counted = THREADS.getCurrentThreadAllocatedBytes();
        }
    }

    /** Hands over what the innermost open call of this thread has allocated. */
    private static void record(Local local) {
        Frame top = local.top();
        if (top == null) {
            return;
        }
        Fiber fiber = top.fiber;
        if (fiber == null) {
            write(local, THREADS.getCurrentThreadAllocatedBytes());
            return;
        }
        synchronized (fiber) {
            // It may have gone on elsewhere already, which has then handed this over.
            if (fiber.isOn(local)) {
                write(local, THREADS.getCurrentThreadAllocatedBytes());
            }
        }
    }

    /**
     * A coroutine goes on here before the thread that ran it has put it away: what it allocated
     * there is read from here. The caller holds the lock of the coroutine.
     */
    static void recordFor(Local other) {
        if (THREADS == null || other.isVirtual) {
            return;
        }
        Thread thread = other.thread.get();
        if (thread != null && thread != Thread.currentThread()) {
            long used = THREADS.getThreadAllocatedBytes(thread.getId());
            if (used >= 0) {
                write(other, used);
            }
        }
    }

    private static void write(Local local, long used) {
        Recorder recorder = local.recorder;
        long bytes = used - local.counted;
        // The first one also tells that bytes are counted at all.
        if (recorder != null && (bytes > 0 || !local.hasCounted)) {
            local.hasCounted = true;
            local.counted = used;
            synchronized (recorder) {
                recorder.put(local.stream, KIND_ALLOCATED, 0, 0, Math.max(bytes, 0), 0);
            }
        }
    }

    /**
     * After a call has started or gone on: on a virtual thread nobody counts what it allocates.
     * The caller holds the lock of the recorder.
     */
    static void markUncounted(Local local) {
        if (THREADS != null && local.isVirtual) {
            local.recorder.put(local.stream, KIND_ALLOCATED | FLAG_DETACHED << 8, 0, 0, 0, 0);
        }
    }
}
