package io.github.gnp50.spanscope.internal;

import static io.github.gnp50.spanscope.internal.Wire.*;

import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;

/** What a call declared, and what is read again when it ends. */
public final class Data {
    /** One value that a call uses. */
    public record Datum(String name, Object value, boolean isRead, boolean isWritten) {}

    private static final int MAX_TEXT = 1000;

    private boolean isProbed;
    private List<Datum> written;
    private List<Object> tracked;
    private boolean hasResult;
    private Object result;

    public void arguments(Frame frame, Object[] values, boolean isShown) {
        long start = Clock.now();
        isProbed = true;
        Encoder encoder = Encoder.encode(values, false);
        if (encoder == null) {
            frame.event(KIND_PROBE_ARGUMENTS, 0, 0);
        } else {
            send(frame, KIND_PROBE_ARGUMENTS, 0, encoder);
            if (isShown) {
                StringBuilder text = new StringBuilder();
                for (Object value : values) {
                    text.append(text.isEmpty() ? "" : ", ").append(value);
                }
                text(frame, KIND_PROBE_TEXT, 0, text.substring(0, Math.min(text.length(), MAX_TEXT)));
            }
        }
        frame.worked(start);
    }

    public void flow(Frame frame, List<Datum> data) {
        long start = Clock.now();
        written = new ArrayList<>();
        long left = data.stream().filter(Datum::isRead).count();
        for (Datum datum : data) {
            if (datum.isRead) {
                access(frame, 0, datum.name, datum.value, --left > 0);
            }
            if (datum.isWritten) {
                written.add(datum);
            }
        }
        frame.worked(start);
    }

    public void track(Frame frame, Object object) {
        long start = Clock.now();
        if (tracked == null) {
            tracked = new ArrayList<>(1);
        }
        tracked.add(object);
        track(frame, 0, object);
        frame.worked(start);
    }

    public void result(Object value) {
        hasResult = true;
        result = value;
    }

    /** Reads again what may have changed. */
    public void end(Frame frame, boolean isCancelled) {
        long start = Clock.now();
        boolean isKept = hasResult && !isCancelled;
        if (isProbed && isKept) {
            Encoder encoder = Encoder.encode(result, false);
            if (encoder != null) {
                send(frame, KIND_PROBE_RESULT, 0, encoder);
            }
        }
        if (written != null) {
            int left = written.size() + (isKept ? 1 : 0);
            for (Datum datum : written) {
                access(frame, Frame.EXIT, datum.name, datum.value, --left > 0);
            }
            if (isKept) {
                access(frame, Frame.EXIT, "result", result, false);
            }
        }
        if (tracked != null) {
            for (Object object : tracked) {
                track(frame, Frame.EXIT, object);
            }
        }
        frame.worked(start);
    }

    private static void access(Frame frame, int flags, String name, Object value, boolean hasMore) {
        int id = Site.name(name);
        if (id >= 0) {
            send(frame, KIND_FLOW | flags | (hasMore ? Frame.MORE : 0), id, Encoder.datum(value));
        }
    }

    private static void track(Frame frame, int flags, Object object) {
        Encoder encoder = Encoder.encode(object, true);
        if (encoder != null) {
            send(frame, KIND_TRACK | flags, 0, encoder);
        }
    }

    private static void send(Frame frame, int head, int site, Encoder encoder) {
        frame.payload(head, site, encoder.bytes, encoder.length);
        encoder.free();
    }

    private static void text(Frame frame, int kind, int site, String text) {
        byte[] content = text.getBytes(StandardCharsets.UTF_8);
        frame.payload(kind, site, content, content.length);
    }

    public static void size(Frame frame, long size) {
        Local held = Allocations.hold();
        try {
            frame.event(KIND_SIZE, 0, Math.max(size, 0));
        } finally {
            Allocations.release(held);
        }
    }

    public static void metric(Frame frame, String name, double value) {
        Local held = Allocations.hold();
        try {
            int id = Site.name(name);
            if (id >= 0) {
                frame.event(KIND_METRIC, id, Double.doubleToLongBits(value));
            }
        } finally {
            Allocations.release(held);
        }
    }

    public static void attribute(Frame frame, String name, String value) {
        Local held = Allocations.hold();
        try {
            int id = Site.name(name);
            if (id >= 0) {
                text(frame, KIND_ATTRIBUTE, id, String.valueOf(value));
            }
        } finally {
            Allocations.release(held);
        }
    }

    public static void outcome(Frame frame, String value) {
        Local held = Allocations.hold();
        try {
            text(frame, KIND_OUTCOME, 0, String.valueOf(value));
        } finally {
            Allocations.release(held);
        }
    }

    /** Counts what happened in a cache. */
    public static void count(String cache, int operation, long amount) {
        Local held = Allocations.hold();
        try {
            if (Collector.isReady()) {
                int id = Site.name(cache);
                if (id >= 0) {
                    Local.count(id, operation, amount);
                }
            }
        } finally {
            Allocations.release(held);
        }
    }

    /** The innermost open call of this thread, or null. */
    public static Frame innermost() {
        if (!Collector.isReady()) {
            return null;
        }
        Local local = Local.existing();
        return local == null ? null : local.top();
    }

    /** Whether a coroutine runs here whose calls can stop. */
    public static boolean isInFiber() {
        Local local = Local.existing();
        return local != null && local.fiber != null;
    }
}
