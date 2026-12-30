package io.github.gnp50.spanscope.internal;

import io.github.gnp50.spanscope.Span;
import io.github.gnp50.spanscope.Trace;
import java.lang.reflect.Array;
import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collection;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.CopyOnWriteArrayList;

/** A method that the agent has changed. The code it inserts calls the static methods. */
public final class Place {
    private static final List<Place> ALL = new CopyOnWriteArrayList<>();

    /** How a field was reached. */
    public static final int READ = Wire.ACCESS_READ, WRITE = Wire.ACCESS_WRITE,
            CALL = Wire.ACCESS_CALL;

    private final String name;
    private final String file;
    private final int line;
    /** Null for a method without a mark. */
    private final Trace options;
    private final boolean isRoot;
    private final List<String> parameters;
    private volatile Site site;
    private volatile Declared declared;
    /** Filled while the method is changed, before it can run. */
    private final List<Data.Access> accesses = new CopyOnWriteArrayList<>();

    /** The options in the form that each call needs. */
    private record Declared(Path size, boolean isProbing, Path[] key, List<Item> data, Path[] track) {}

    private record Item(Path path, boolean isRead, boolean isWritten) {}

    /** Remembers a method, and returns its number. */
    public static synchronized int add(String name, String file, int line, Trace options, boolean isRoot,
            List<String> parameters) {
        ALL.add(new Place(name, file, line, options, isRoot, parameters));
        return ALL.size() - 1;
    }

    private Place(String name, String file, int line, Trace options, boolean isRoot, List<String> parameters) {
        this.name = name;
        this.file = file;
        this.line = line;
        this.options = options;
        this.isRoot = isRoot;
        this.parameters = parameters;
    }

    /** Remembers a place that accesses a field of the tracked argument `argument`, and returns its number. */
    public static synchronized int access(int place, int argument, String path, int how, int line) {
        List<Data.Access> accesses = ALL.get(place).accesses;
        accesses.add(new Data.Access(argument, path, how, line));
        return accesses.size() - 1;
    }

    /** The code of a method reaches its place number `access`. */
    public static void touch(int access, Span span) {
        if (span != null) {
            span.accessed(access);
        }
    }

    /** Whether the code must hand over the arguments. */
    public static boolean readsArguments(Trace options) {
        return options != null && (!options.size().isEmpty() || options.memoProbe() || options.flow()
                || options.key().length + options.reads().length + options.writes().length
                        + options.track().length > 0);
    }

    /** Whether the code must hand over the result. */
    public static boolean readsResult(Trace options) {
        return options != null && (options.probeResult() || options.flow() || options.reads().length > 0
                || options.writes().length > 0);
    }

    /** Before the code makes what it hands over, which is no work of the program. */
    public static void hold() {
        Allocations.hold();
    }

    /** After it has been handed over. */
    public static void release() {
        Allocations.release(Allocations.counting());
    }

    public static Span enter(int number) {
        Local held = Allocations.hold();
        try {
            return Collector.isReady() ? ALL.get(number).open(0) : null;
        } finally {
            Allocations.release(held);
        }
    }

    /** The first of `values` is the object, or null in a static method. */
    public static Span enter(int number, Object[] values) {
        try {
            return enterHeld(number, values);
        } catch (Throwable error) {
            // A mark is wrong: the changed method will not get to release its hold.
            release();
            throw error;
        }
    }

    private static Span enterHeld(int number, Object[] values) {
        Local held = Allocations.hold();
        try {
            if (!Collector.isReady()) {
                return null;
            }
            Place place = ALL.get(number);
            Span span = place.open(0);
            if (span != null) {
                try {
                    place.declare(span, values);
                } catch (Throwable error) {
                    span.fail(error);
                    span.close();
                    throw error;
                }
            }
            return span;
        } finally {
            Allocations.release(held);
        }
    }

    /** For functions that can stop and go on. */
    public static Span enterAsync(int number, Object[] values) {
        try {
            return enterAsyncHeld(number, values);
        } catch (Throwable error) {
            // A mark is wrong: the changed method will not get to release its hold.
            release();
            throw error;
        }
    }

    private static Span enterAsyncHeld(int number, Object[] values) {
        Local held = Allocations.hold();
        try {
            Place place = ALL.get(number);
            Trace options = place.options;
            if (options != null && (!options.size().isEmpty() || options.memoProbe() || options.key().length > 0
                    || options.track().length > 0)) {
                throw place.wrong("size, memoProbe, and track need a function that returns without stopping; "
                        + "use them on the normal functions it calls");
            }
            Span span = place.open(Frame.ASYNC);
            if (span != null && values != null) {
                place.declare(span, values);
            }
            return span;
        } finally {
            Allocations.release(held);
        }
    }

    public static void exit(Span span) {
        Local held = Allocations.hold();
        try {
            if (span != null) {
                span.close();
            }
        } finally {
            Allocations.release(held);
        }
    }

    public static void exit(Object result, Span span) {
        Local held = Allocations.hold();
        try {
            if (span != null) {
                span.result(result);
                span.close();
            }
        } finally {
            Allocations.release(held);
        }
    }

    public static void fail(Throwable error, Span span) {
        Local held = Allocations.hold();
        try {
            if (span != null) {
                span.fail(error);
                span.close();
            }
        } finally {
            Allocations.release(held);
        }
    }

    private Span open(int flags) {
        Site found = site;
        if (found == null) {
            found = Site.ofMethod(name, file, line, options == null ? new String[0] : options.tags());
            site = found;
        }
        return found.isValid() ? Span.open(found, isRoot ? flags | Frame.ROOT : flags) : null;
    }

    private Declared declared() {
        Declared found = declared;
        if (found == null) {
            found = new Declared(options.size().isEmpty() ? null : new Path(options.size()),
                    options.memoProbe() || options.key().length > 0, paths(options.key()), items(),
                    paths(options.track()));
            declared = found;
        }
        return found;
    }

    private Path[] paths(String[] names) {
        return Arrays.stream(names).map(Path::new).toArray(Path[]::new);
    }

    private List<Item> items() {
        if (!options.flow() && options.reads().length + options.writes().length == 0) {
            return List.of();
        }
        Set<String> reads = new LinkedHashSet<>(List.of(options.reads()));
        Set<String> writes = new LinkedHashSet<>(List.of(options.writes()));
        if (reads.isEmpty() && writes.isEmpty()) {
            reads.addAll(parameters);
        }
        Set<String> all = new LinkedHashSet<>(reads);
        all.addAll(writes);
        return all.stream().map(one -> new Item(new Path(one), reads.contains(one), writes.contains(one))).toList();
    }

    private void declare(Span span, Object[] values) {
        Declared declared = declared();
        if (declared.size != null) {
            span.size(measure(declared.size.text, declared.size.in(values)));
        }
        if (declared.isProbing) {
            Object[] key = declared.key.length == 0 ? Arrays.copyOfRange(values, 1, values.length)
                    : Arrays.stream(declared.key).map(one -> one.in(values)).toArray();
            if (options.showArguments()) {
                span.shownArguments(key);
            } else {
                span.arguments(key);
            }
        }
        if (options.flow() || !declared.data.isEmpty()) {
            List<Data.Datum> data = new ArrayList<>();
            for (Item one : declared.data) {
                data.add(new Data.Datum(one.path.text, one.path.in(values), one.isRead, one.isWritten));
            }
            span.flow(data);
        }
        if (declared.track.length > 0) {
            span.track(Arrays.stream(declared.track).map(one -> one.in(values)).toArray(), accesses);
        }
    }

    private long measure(String path, Object value) {
        if (value instanceof Collection<?> items) {
            return items.size();
        } else if (value instanceof Map<?, ?> map) {
            return map.size();
        } else if (value instanceof CharSequence text) {
            return text.length();
        } else if (value instanceof Number number) {
            return number.longValue();
        } else if (value == null) {
            return 0;
        } else if (value.getClass().isArray()) {
            return Array.getLength(value);
        }
        throw wrong("size = \"" + path + "\" is a " + value.getClass().getTypeName()
                + ", which has no size: name a collection, a map, an array, a text, or a number");
    }

    /** What a text such as "order.rows" names. */
    private final class Path {
        final String text;
        /** In the array of values, whose first is the object. */
        private final int position;
        private final String[] fields;
        /** Those of the last call: mostly they are of the same type. */
        private final Field[] known;

        Path(String text) {
            this.text = text;
            String[] steps = text.split("\\.");
            int at = parameters.indexOf(steps[0]);
            position = at >= 0 || steps[0].equals("this") ? at + 1 : -1;
            fields = Arrays.copyOfRange(steps, 1, steps.length);
            known = new Field[fields.length];
            if (position < 0) {
                throw wrong("no parameter \"" + steps[0] + "\", there are only " + parameters);
            }
        }

        Object in(Object[] values) {
            Object value = values[position];
            if (value == null && position == 0) {
                throw wrong("a static method has no \"this\"");
            }
            for (int step = 0; step < fields.length && value != null; step++) {
                Field field = known[step];
                if (field == null || !field.getDeclaringClass().isInstance(value)) {
                    field = find(value.getClass(), fields[step]);
                    known[step] = field;
                }
                try {
                    value = field.get(value);
                } catch (IllegalAccessException error) {
                    throw new AssertionError(error);
                }
            }
            return value;
        }
    }

    private Field find(Class<?> given, String name) {
        for (Class<?> type = given; type != null; type = type.getSuperclass()) {
            for (Field field : type.getDeclaredFields()) {
                if (field.getName().equals(name)) {
                    try {
                        field.setAccessible(true);
                        return field;
                    } catch (RuntimeException error) {
                        throw wrong("cannot read the field \"" + name + "\" of " + type.getTypeName());
                    }
                }
            }
        }
        throw wrong("no field \"" + name + "\" in " + given.getTypeName());
    }

    private IllegalArgumentException wrong(String message) {
        return new IllegalArgumentException("@Trace on " + name + ": " + message);
    }
}
