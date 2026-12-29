package io.github.gnp50.spanscope.internal;

import static io.github.gnp50.spanscope.internal.Wire.*;

/**
 * The open calls of a coroutine. It takes them along from thread to thread: they go on when it
 * runs, and stop when it waits.
 */
public final class Fiber {
    /** The innermost call while it does not run. */
    private Frame top;
    /** The thread that it runs on. */
    private volatile Local owner;
    /** For a coroutine that another one has started. */
    private final Fork fork;
    /** The coroutine that started it. */
    private final Fiber starter;
    private final Fork.Attachment attachment = new Fork.Attachment();
    private boolean hasEnded;
    private Recorder last;
    private long generation;

    private Fiber(Frame base, Fork fork, Fiber starter) {
        top = base;
        this.starter = starter;
        this.fork = fork;
    }

    /** What a thread did before a coroutine began to run on it. */
    public record Outside(Frame top, Fiber fiber, boolean hasStopped) {}

    /** One whose calls belong to the innermost open call of this thread. */
    public static Fiber here() {
        Local held = Allocations.hold();
        try {
            Frame above = Local.current().top();
            return new Fiber(above == null ? null : new Frame(above.id, null), null, null);
        } finally {
            Allocations.release(held);
        }
    }

    /** One that starts below the open call of this one, or null when there is none. */
    public Fiber child() {
        Local held = Allocations.hold();
        try {
            Fork fork = isHere() ? Fork.begin() : null;
            return fork == null ? null : new Fiber(new Frame(fork.parentId, null), fork, this);
        } finally {
            Allocations.release(held);
        }
    }

    /** Whether it runs on this thread. */
    public boolean isHere() {
        return owner != null && owner == Local.current();
    }

    boolean isOn(Local local) {
        return owner == local;
    }

    /**
     * The coroutine goes on, on this thread. Returns what {@link #suspend} needs, or null when it
     * already ran here.
     */
    public Outside resume() {
        Local held = Allocations.hold();
        try {
            Local local = Local.current();
            if (owner == local) {
                return null;
            }
            // A coroutine without a dispatcher can go on inside another one, and even wait for its end.
            Fiber around = local.fiber;
            // One that begins inside its starter is work of the starter as well.
            boolean stops = around != null && around != starter && around.stopOn(local);
            Outside outside = new Outside(local.top(), around, stops);
            start(local);
            return outside;
        } finally {
            Allocations.release(held);
        }
    }

    private synchronized void start(Local local) {
        if (owner != null) {
            // It was sent on before its last thread has put it away.
            stop();
        }
        local.acquire();
        Recorder recorder = local.recorder;
        if (last != null && last != recorder) {
            last.deliver(generation);
        }
        if (fork != null && !hasEnded) {
            fork.attach(attachment, local, Frame.ASYNC);
        }
        synchronized (recorder) {
            resume(top, local);
        }
        local.top = top;
        local.fiber = this;
        owner = local;
    }

    private void resume(Frame frame, Local local) {
        if (frame != null) {
            resume(frame.below, local);
            if (frame.fiber == this && !frame.hasEnded) {
                frame.local = local;
                local.recorder.put(local.stream, KIND_RESUME, 0, frame.id, 0, Clock.now());
                Allocations.markUncounted(local);
            }
        }
    }

    /** It waits, on the same thread as {@link #resume}. */
    public void suspend(Outside outside) {
        Local held = Allocations.hold();
        try {
            Local local = Local.current();
            stopOn(local);
            local.top = outside.top;
            local.fiber = outside.fiber;
            if (outside.hasStopped) {
                outside.fiber.start(local);
            }
            local.release();
        } finally {
            Allocations.release(held);
        }
    }

    private synchronized boolean stopOn(Local local) {
        boolean isHere = owner == local;
        if (isHere) {
            stop();
        }
        return isHere;
    }

    private void stop() {
        Local local = owner;
        Recorder recorder = local.recorder;
        top = local.top();
        Allocations.recordFor(local);
        synchronized (recorder) {
            for (Frame frame = top; frame != null; frame = frame.below) {
                if (frame.fiber == this && !frame.hasEnded) {
                    recorder.put(local.stream, KIND_SUSPEND, 0, frame.id, 0, Clock.now());
                }
            }
        }
        if (fork != null && !hasEnded) {
            fork.detach(attachment, local, false);
        }
        last = recorder;
        generation = recorder.generation;
        owner = null;
    }

    /** It is done. The one that waits for it may say so first. */
    public synchronized void finish() {
        Local held = Allocations.hold();
        try {
            if (fork == null || hasEnded) {
                return;
            }
            hasEnded = true;
            if (attachment.id != 0) {
                Local here = Local.current();
                Local local = owner != null ? owner : here;
                local.acquire();
                if (owner == null) {
                    // Only what runs can end.
                    if (last != null && last != local.recorder) {
                        last.deliver(generation);
                    }
                    fork.attach(attachment, local, Frame.ASYNC);
                }
                fork.detach(attachment, local, true);
                if (local == here) {
                    local.release();
                }
            }
        } finally {
            Allocations.release(held);
        }
    }

    /** The open call of this thread has waited for its end. */
    public void join() {
        Local held = Allocations.hold();
        try {
            finish();
            if (fork != null) {
                fork.join();
            }
        } finally {
            Allocations.release(held);
        }
    }

    /** Nobody will wait for it. */
    public void release() {
        Local held = Allocations.hold();
        try {
            finish();
            if (fork != null) {
                fork.release();
            }
        } finally {
            Allocations.release(held);
        }
    }
}
