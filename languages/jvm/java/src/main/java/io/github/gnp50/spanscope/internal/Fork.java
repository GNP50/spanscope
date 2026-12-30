package io.github.gnp50.spanscope.internal;

import static io.github.gnp50.spanscope.internal.Wire.*;

/** Work that begins elsewhere, for a call that is open here. */
public final class Fork {
    final long id;
    final long parentId;
    private final Frame parent;
    private final Recorder from;
    private final long generation;
    /** Where the work ended last. */
    private Recorder end;
    private long endGeneration;
    private int attached;
    private boolean isReleased;

    private Fork(Frame parent, Local local) {
        this.parent = parent;
        parentId = parent.id;
        from = local.recorder;
        id = from.newId();
        from.put(local.stream, KIND_SPAWN, 0, id, parentId, Clock.now());
        generation = from.generation;
    }

    /** Announces work for the innermost open call, or returns null without one. */
    public static Fork begin() {
        Local held = Allocations.hold();
        try {
            if (!Collector.isReady()) {
                return null;
            }
            Local local = Local.current();
            Frame parent = local.top();
            if (parent == null) {
                return null;
            }
            synchronized (local.recorder) {
                return new Fork(parent, local);
            }
        } finally {
            Allocations.release(held);
        }
    }

    /** What {@link #detach} needs. */
    public static final class Attachment {
        long id;
        Local local;
        Frame outside;
        Frame bottom;
    }

    /** Lets the calls of this thread belong to the call that asked for the work. */
    public Attachment attach() {
        Local held = Allocations.hold();
        try {
            Attachment attachment = new Attachment();
            Local local = Local.current();
            attach(attachment, local, 0);
            attachment.outside = local.top();
            attachment.bottom = new Frame(parentId, attachment.outside);
            local.top = attachment.bottom;
            return attachment;
        } finally {
            Allocations.release(held);
        }
    }

    /** With `Frame.ASYNC` it comes and goes with the steps of a coroutine. */
    void attach(Attachment attachment, Local local, int flags) {
        local.acquire();
        Recorder recorder = local.recorder;
        // The engine must know the start of the work before the work.
        if (recorder != from && attachment.id == 0) {
            from.deliver(generation);
        }
        synchronized (this) {
            if (attachment.id == 0) {
                attached++;
            }
        }
        synchronized (recorder) {
            if (attachment.id == 0) {
                attachment.id = recorder.newId();
            }
            recorder.put(local.stream, KIND_ATTACH | flags, 0, attachment.id, id, Clock.now());
        }
        attachment.local = local;
    }

    /** Ends the work, on the thread that did it, before anyone is told. */
    public void detach(Attachment attachment) {
        Local held = Allocations.hold();
        try {
            Local local = attachment.local;
            detach(attachment, local, true);
            attachment.bottom.hasEnded = true;
            local.top = attachment.outside;
            local.release();
        } finally {
            Allocations.release(held);
        }
    }

    void detach(Attachment attachment, Local local, boolean isLast) {
        Recorder recorder = local.recorder;
        long now = Clock.now();
        long delivered;
        synchronized (recorder) {
            recorder.put(local.stream, KIND_DETACH | (isLast ? Frame.LAST : 0), 0, attachment.id, 0, now);
            delivered = recorder.generation;
        }
        if (isLast) {
            synchronized (this) {
                attached--;
                Recorder before = end;
                if (before != null && before != recorder) {
                    // Several threads did it: only the last end is remembered.
                    before.deliver(endGeneration);
                }
                end = recorder;
                endGeneration = delivered;
            }
        }
    }

    /** The call has waited for the end of the work. */
    public void join() {
        Local held = Allocations.hold();
        try {
            Local local = Local.current();
            synchronized (this) {
                if (isReleased || attached > 0) {
                    return;
                }
                isReleased = true;
            }
            local.acquire();
            Recorder recorder = local.recorder;
            if (end != null && end != recorder) {
                end.deliver(endGeneration);
            }
            synchronized (recorder) {
                long now = Clock.now();
                if (!parent.hasEnded) {
                    recorder.put(local.stream, KIND_JOIN, 0, id, parentId, now);
                }
                recorder.put(local.stream, KIND_RELEASE, 0, id, 0, now);
            }
            local.release();
        } finally {
            Allocations.release(held);
        }
    }

    /** Nobody will wait for it, and it is done. */
    public void release() {
        Local held = Allocations.hold();
        try {
            synchronized (this) {
                if (isReleased || attached > 0) {
                    return;
                }
                isReleased = true;
            }
            Local local = Local.current();
            local.acquire();
            synchronized (local.recorder) {
                local.recorder.put(local.stream, KIND_RELEASE, 0, id, 0, Clock.now());
            }
            local.release();
        } finally {
            Allocations.release(held);
        }
    }
}
