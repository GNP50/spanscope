package io.github.gnp50.spanscope;

import static java.util.Objects.requireNonNull;

import io.github.gnp50.spanscope.internal.Allocations;
import io.github.gnp50.spanscope.internal.Data;
import io.github.gnp50.spanscope.internal.Encoder;
import io.github.gnp50.spanscope.internal.Frame;
import io.github.gnp50.spanscope.internal.Local;
import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.Objects;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicLongArray;

/**
 * Keeps the results of a function that depends only on its key.
 *
 * <pre>{@code
 * private static final Memo<Double> COSTS = Memo.named("shippingCost").maxEntries(1000).build();
 *
 * double shippingCost(String country, double weight) {
 *     return COSTS.get(() -> lookUp(country, weight), country, weight);
 * }
 * }</pre>
 *
 * The parts of the key are compared by their content, so they can be lists, records, and other
 * objects. Callers share the stored result: nobody may change it. No lock is held while the
 * function runs, so two threads may compute the same result; both get the first one. Works with
 * and without a profile.
 */
public final class Memo<T> {
    /** A stored result differs from a new one: the function depends on something else. */
    public static final class VerifyError extends AssertionError {
        VerifyError(String name) {
            super(name + " returned another result for the same key: "
                    + "it depends on something that is not part of the key");
        }
    }

    /** What a function throws, or nothing. */
    @FunctionalInterface
    public interface Work<T, E extends Throwable> {
        /** Computes the result. */
        T compute() throws E;
    }

    /** Counters of a cache. Bytes are estimated, and only counted with a limit. */
    public record Stats(long hits, long misses, long inserts, long evictions, long bypasses,
            long verifyFailures, long entries, long bytes) {}

    /** Options of a cache. */
    public static final class Builder {
        private final String name;
        private int maxEntries = Integer.MAX_VALUE;
        private long maxBytes = Long.MAX_VALUE;
        private boolean isClearing;
        private String toggle;
        private boolean isVerifying;
        private String verifyVariable;
        private boolean keepsNull;

        private Builder(String name) {
            this.name = requireNonNull(name);
        }

        /** Stores at most this many results. */
        public Builder maxEntries(int count) {
            maxEntries = count;
            return this;
        }

        /** Stores results up to about this many bytes. */
        public Builder maxBytes(long count) {
            maxBytes = count;
            return this;
        }

        /** Forgets everything when it is full. Otherwise it stores no more. */
        public Builder clearWhenFull() {
            isClearing = true;
            return this;
        }

        /** An environment variable that switches the cache off with "0". */
        public Builder toggle(String variable) {
            toggle = variable;
            return this;
        }

        /** Computes every stored result again, and throws {@link VerifyError} when it differs. */
        public Builder verify() {
            isVerifying = true;
            return this;
        }

        /** Does that when this environment variable is "1". */
        public Builder verify(String variable) {
            verifyVariable = variable;
            return this;
        }

        /** Stores null as well. */
        public Builder keepNull() {
            keepsNull = true;
            return this;
        }

        /** Makes the cache. */
        public <T> Memo<T> build() {
            return new Memo<>(this);
        }
    }

    private static final int HIT = 0;
    private static final int MISS = 1;
    private static final int INSERT = 2;
    private static final int EVICTION = 3;
    private static final int BYPASS = 4;
    private static final int VERIFY_FAILURE = 5;
    private static final int ENTRIES = 6;
    private static final int BYTES = 7;

    private record Stored<T>(T result, long size) {}

    private final Builder options;
    private final ConcurrentHashMap<ByteBuffer, Stored<T>> results = new ConcurrentHashMap<>();
    private final AtomicLongArray counts = new AtomicLongArray(6);
    private long bytes;

    private Memo(Builder options) {
        this.options = options;
    }

    /** Begins a cache that the report calls `name`. */
    public static Builder named(String name) {
        return new Builder(name);
    }

    /**
     * Returns the stored result for a key, or computes it. An exception is not stored.
     *
     * @throws IllegalArgumentException when a part of the key cannot be compared by its content
     */
    public <E extends Throwable> T get(Work<? extends T, E> work, Object... key) throws E {
        if (options.toggle != null && "0".equals(System.getenv(options.toggle))) {
            count(BYPASS, 1);
            tell("bypass");
            return work.compute();
        }
        Local held = Allocations.hold();
        byte[] encoded;
        ByteBuffer known;
        Stored<T> found;
        try {
            encoded = Encoder.key(key);
            if (encoded == null) {
                throw new IllegalArgumentException(options.name
                        + ": a part of the key cannot be compared by its content. "
                        + "Name only what the result depends on");
            }
            known = ByteBuffer.wrap(encoded);
            found = results.get(known);
        } finally {
            Allocations.release(held);
        }
        if (found != null) {
            count(HIT, 1);
            tell("hit");
            if (options.isVerifying
                    || options.verifyVariable != null && "1".equals(System.getenv(options.verifyVariable))) {
                verify(found.result, work.compute());
            }
            return found.result;
        }
        count(MISS, 1);
        tell("miss");
        T result = work.compute();
        return result == null && !options.keepsNull ? null : insert(known, result);
    }

    private void verify(Object stored, Object again) {
        Local held = Allocations.hold();
        try {
            byte[] first = Encoder.key(stored);
            boolean isSame = first == null ? Objects.equals(stored, again) : Arrays.equals(first, Encoder.key(again));
            if (!isSame) {
                count(VERIFY_FAILURE, 1);
                throw new VerifyError(options.name);
            }
        } finally {
            Allocations.release(held);
        }
    }

    private T insert(ByteBuffer key, T result) {
        Local held = Allocations.hold();
        try {
            long size = 0;
            if (options.maxBytes != Long.MAX_VALUE) {
                byte[] content = Encoder.key(result);
                size = key.capacity() + (content == null ? 64 : content.length);
            }
            long dropped = 0;
            long entries;
            synchronized (this) {
                Stored<T> known = results.get(key);
                if (known != null) {
                    // Another thread was faster. Everybody gets the same object.
                    return known.result;
                }
                if (results.size() >= options.maxEntries || bytes + size > options.maxBytes) {
                    if (!options.isClearing || size > options.maxBytes || options.maxEntries == 0) {
                        return result;
                    }
                    dropped = results.size();
                    results.clear();
                    bytes = 0;
                }
                results.put(key, new Stored<>(result, size));
                bytes += size;
                entries = results.size();
                size = bytes;
            }
            if (dropped > 0) {
                count(EVICTION, dropped);
            }
            count(INSERT, 1);
            Data.count(options.name, ENTRIES, entries);
            Data.count(options.name, BYTES, size);
            return result;
        } finally {
            Allocations.release(held);
        }
    }

    private void count(int operation, long amount) {
        Local held = Allocations.hold();
        try {
            counts.addAndGet(operation, amount);
            Data.count(options.name, operation, amount);
        } finally {
            Allocations.release(held);
        }
    }

    /** Tells the run whether it needed the function. */
    private void tell(String what) {
        Local held = Allocations.hold();
        try {
            Frame frame = Data.innermost();
            if (frame != null) {
                Data.attribute(frame, "memo." + options.name, what);
            }
        } finally {
            Allocations.release(held);
        }
    }

    /** What happened until now. */
    public synchronized Stats stats() {
        return new Stats(counts.get(HIT), counts.get(MISS), counts.get(INSERT), counts.get(EVICTION),
                counts.get(BYPASS), counts.get(VERIFY_FAILURE), results.size(), bytes);
    }

    /** Forgets all results, and returns how many there were. */
    public int clear() {
        int dropped;
        synchronized (this) {
            dropped = results.size();
            results.clear();
            bytes = 0;
        }
        Data.count(options.name, ENTRIES, 0);
        Data.count(options.name, BYTES, 0);
        return dropped;
    }
}
