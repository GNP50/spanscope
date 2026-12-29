package io.github.gnp50.spanscope.internal;

import static io.github.gnp50.spanscope.internal.Wire.*;

import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.ref.WeakReference;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Iterator;
import java.util.List;

/** What a thread knows about its open calls. */
public final class Local {
    private static final ThreadLocal<Local> LOCAL = new ThreadLocal<>();
    private static final MethodHandle IS_VIRTUAL = isVirtual();
    /** Those of platform threads, to notice when a thread has ended. */
    private static final List<Local> PLATFORM = new ArrayList<>();
    private static int nextCheck = 64;

    private static final int SHARED = Math.min(4 * Runtime.getRuntime().availableProcessors(), 64);
    private static final List<Recorder> RECORDERS = new ArrayList<>();
    private static final ArrayDeque<Local> IDLE = new ArrayDeque<>();
    private static int chosen;

    final WeakReference<Thread> thread;
    Recorder recorder;
    /** The sequence on the track of the recorder, 0 for the only one. */
    long stream;
    /** The innermost open call. Only its own thread changes it. */
    Frame top;
    /** The coroutine that runs. */
    Fiber fiber;
    /** Fields of {@link Allocations}. */
    long counted;
    int holds;
    boolean hasCounted;
    boolean isVirtual;

    private Local(Thread thread, Recorder recorder, long stream) {
        this.thread = new WeakReference<>(thread);
        this.recorder = recorder;
        this.stream = stream;
    }

    /** One that measures what tracing costs. */
    static Local apart() {
        return new Local(null, new Recorder(null, true), 0);
    }

    static Local existing() {
        return LOCAL.get();
    }

    static Local replace(Local local) {
        Local before = LOCAL.get();
        LOCAL.set(local);
        return before;
    }

    static Local current() {
        Local local = LOCAL.get();
        return local != null ? local : create();
    }

    private static MethodHandle isVirtual() {
        try {
            return MethodHandles.publicLookup()
                    .findVirtual(Thread.class, "isVirtual", MethodType.methodType(boolean.class));
        } catch (ReflectiveOperationException error) {
            // Before Java 21.
            return null;
        }
    }

    private static Local create() {
        Thread thread = Thread.currentThread();
        Local local;
        if (isVirtual(thread)) {
            // It gets its sequence at its first call.
            local = new Local(thread, null, 0);
            local.isVirtual = true;
        } else {
            local = new Local(thread, new Recorder(thread.getName(), false), 0);
            synchronized (PLATFORM) {
                if (PLATFORM.size() >= nextCheck) {
                    closeEnded();
                    nextCheck = Math.max(64, 2 * PLATFORM.size());
                }
                PLATFORM.add(local);
            }
        }
        LOCAL.set(local);
        return local;
    }

    private static boolean isVirtual(Thread thread) {
        try {
            return IS_VIRTUAL != null && (boolean) IS_VIRTUAL.invokeExact(thread);
        } catch (Throwable error) {
            return false;
        }
    }

    private static void closeEnded() {
        for (Iterator<Local> all = PLATFORM.iterator(); all.hasNext(); ) {
            Local local = all.next();
            Thread thread = local.thread.get();
            if (thread == null || !thread.isAlive()) {
                synchronized (local.recorder) {
                    local.recorder.close();
                }
                all.remove();
            }
        }
    }

    static void submitAll() {
        List<Recorder> all;
        synchronized (PLATFORM) {
            closeEnded();
            all = new ArrayList<>(PLATFORM.stream().map(local -> local.recorder).toList());
        }
        synchronized (IDLE) {
            all.addAll(RECORDERS);
        }
        for (Recorder recorder : all) {
            synchronized (recorder) {
                recorder.submit();
            }
        }
    }

    /** Gives a virtual thread a sequence, if possible one that another has left. */
    void acquire() {
        if (recorder != null) {
            return;
        }
        synchronized (IDLE) {
            Local free = IDLE.pollLast();
            if (free != null) {
                recorder = free.recorder;
                stream = free.stream;
                return;
            }
            if (RECORDERS.size() < SHARED) {
                RECORDERS.add(new Recorder(null, false));
            }
            recorder = RECORDERS.get(chosen++ % RECORDERS.size());
        }
        synchronized (recorder) {
            stream = recorder.newId();
        }
    }

    /** Gives it back when nothing is open. */
    void release() {
        if (stream != 0 && top == null) {
            Local free = new Local(null, recorder, stream);
            recorder = null;
            stream = 0;
            synchronized (IDLE) {
                IDLE.addLast(free);
            }
        }
    }

    /** The innermost open call, or null. */
    Frame top() {
        Frame found = top;
        while (found != null && found.hasEnded) {
            found = found.below;
        }
        top = found;
        return found;
    }

    /** Counts what happened in a cache. */
    static void count(int cache, int operation, long amount) {
        Local local = current();
        local.acquire();
        synchronized (local.recorder) {
            local.recorder.put(local.stream, KIND_MEMO, cache, operation, amount, Clock.now());
        }
        local.release();
    }
}
