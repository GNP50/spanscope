package io.github.gnp50.spanscope.internal;

import static io.github.gnp50.spanscope.internal.Wire.*;

/** An open call, or the one that work on this thread belongs to. */
public class Frame {
    public static final int ROOT = FLAG_ROOT << 8;
    public static final int CANCELLED = FLAG_CANCELLED << 8;
    /** It can stop and go on with its coroutine. */
    public static final int ASYNC = FLAG_ASYNC << 8;
    static final int EXIT = FLAG_EXIT << 8;
    static final int MORE = FLAG_MORE << 8;
    static final int LAST = FLAG_LAST << 8;

    long id;
    Frame below;
    /** The thread that it runs on, or ran on last. */
    Local local;
    /** The coroutine that it stops and goes on with. */
    Fiber fiber;
    volatile boolean hasEnded;
    private boolean isRoot;
    private boolean isAsync;
    private boolean isPaused;

    protected Frame() {}

    /** Stands for a call that is open elsewhere. */
    Frame(long id, Frame below) {
        this.id = id;
        this.below = below;
    }

    /** Begins a call of `site` below the innermost open one. */
    protected final void start(Site site, int flags) {
        start(site, flags, Local.current());
    }

    final void start(Site site, int flags, Local local) {
        Local held = Allocations.hold();
        try {
            Frame above = local.top();
            this.local = local;
            below = above;
            isRoot = (flags & ROOT) != 0;
            local.acquire();
            isAsync = (flags & ASYNC) != 0;
            if (isAsync) {
                fiber = local.fiber;
            }
            Recorder recorder = local.recorder;
            synchronized (recorder) {
                id = recorder.newId();
                processor(recorder, local.stream);
                long at = Clock.now();
                recorder.put(local.stream, KIND_START | flags, site.id(), id, above == null ? 0 : above.id, at);
                if (isAsync) {
                    recorder.put(local.stream, KIND_RESUME, 0, id, 0, at);
                }
                Allocations.markUncounted(local);
            }
            local.top = this;
        } finally {
            Allocations.release(held);
        }
    }

    private void processor(Recorder recorder, long stream) {
        if (isRoot) {
            long used = Clock.processor();
            if (used >= 0) {
                recorder.put(stream, KIND_PROCESSOR, 0, 0, used, Clock.now());
            }
        }
    }

    /** Ends it, once. */
    protected final void end(int flags) {
        Local held = Allocations.hold();
        try {
            long at = Clock.now();
            Local here = Local.current();
            // A call of a coroutine ends where the coroutine runs, or is cancelled.
            Local local = fiber != null ? here : this.local;
            if (local == here) {
                local.acquire();
            }
            Recorder recorder = local.recorder;
            if (recorder == null) {
                hasEnded = true;
                return;
            }
            synchronized (recorder) {
                if (hasEnded) {
                    return;
                }
                hasEnded = true;
                processor(recorder, local.stream);
                // What it allocated on the thread that opened it can no longer be read.
                if (fiber == null && local != here && local.top == this) {
                    recorder.put(local.stream, KIND_ALLOCATED | FLAG_DETACHED << 8, 0, 0, 0, 0);
                }
                if (isAsync && !isPaused && (fiber == null || fiber.isOn(local))) {
                    recorder.put(local.stream, KIND_SUSPEND, 0, id, 0, at);
                }
                recorder.put(local.stream, KIND_END | flags, 0, id, 0, isRoot && !Clock.IS_FAKE ? Clock.now() : at);
            }
            if (local == here) {
                local.top();
                local.release();
            }
        } finally {
            Allocations.release(held);
        }
    }

    /** Whether events about it still count. */
    public final boolean isOpen() {
        return !hasEnded;
    }

    /** Lets it go on after {@link #pause}. */
    public final void resume() {
        Local held = Allocations.hold();
        try {
            Local here = Local.current();
            Local before = local;
            here.acquire();
            if (before != here && before.recorder != null && before.recorder != here.recorder) {
                before.recorder.deliver(pausedAt);
            }
            isPaused = false;
            local = here;
            fiber = here.fiber;
            below = here.top();
            event(KIND_RESUME, 0, 0);
            if (here.recorder != null) {
                synchronized (here.recorder) {
                    Allocations.markUncounted(here);
                }
            }
            here.top = this;
        } finally {
            Allocations.release(held);
        }
    }

    private long pausedAt;

    /** Stops it. What runs until {@link #resume} belongs to its caller. */
    public final void pause() {
        Local held = Allocations.hold();
        try {
            event(KIND_SUSPEND, 0, 0);
            isPaused = true;
            pausedAt = local.recorder.generation;
            if (local.top == this) {
                local.top = below;
            }
        } finally {
            Allocations.release(held);
        }
    }

    final void event(int head, int site, long value) {
        Recorder recorder = local.recorder;
        if (recorder == null) {
            return;
        }
        synchronized (recorder) {
            if (!hasEnded) {
                recorder.put(local.stream, head, site, id, value, Clock.now());
            }
        }
    }

    /** An {@code ACCESS} record, whose last field is not a time. */
    final void access(int path, long count, long where) {
        Recorder recorder = local.recorder;
        if (recorder == null) {
            return;
        }
        synchronized (recorder) {
            if (!hasEnded) {
                recorder.put(local.stream, KIND_ACCESS, path, id, count, where);
            }
        }
    }

    final void payload(int head, int site, byte[] content, int length) {
        Recorder recorder = local.recorder;
        if (recorder == null) {
            return;
        }
        synchronized (recorder) {
            if (!hasEnded) {
                recorder.putPayload(local.stream, head, site, id, content, length);
            }
        }
    }

    /** Reading data took the time since `start`, which is no work of the call. */
    final void worked(long start) {
        long spent = Clock.now() - start;
        if (spent > 0) {
            event(KIND_OVERHEAD, 0, spent);
        }
    }
}
