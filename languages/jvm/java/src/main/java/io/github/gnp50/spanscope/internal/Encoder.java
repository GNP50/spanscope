package io.github.gnp50.spanscope.internal;

import static io.github.gnp50.spanscope.internal.Wire.*;

import io.github.gnp50.spanscope.Tracked;
import java.io.File;
import java.lang.ref.Reference;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.WeakReference;
import java.lang.reflect.Array;
import java.lang.reflect.Field;
import java.lang.reflect.Modifier;
import java.math.BigDecimal;
import java.math.BigInteger;
import java.net.URI;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.time.temporal.Temporal;
import java.time.temporal.TemporalAmount;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collection;
import java.util.ConcurrentModificationException;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Writes values in the form that every language shares, so that equal values have equal bytes.
 * It reads fields, and runs no method of the program.
 */
public final class Encoder {
    /** The engine refuses values nested deeper than 64. */
    private static final int MAX_DEPTH = 60;
    /** Comparing larger values would cost more than it tells. */
    private static final int MAX_BYTES = 256 << 20;

    /** Ends the reading at any depth. */
    private static final class Unobservable extends RuntimeException {
        static final Unobservable FOUND = new Unobservable();

        private Unobservable() {
            super(null, null, false, false);
        }
    }

    private static final ThreadLocal<byte[]> SPARE = new ThreadLocal<>();

    byte[] bytes;
    int length;
    private int depth;
    /** Also gives objects without a declared identity one. */
    private final boolean isTracking;

    private Encoder(boolean isTracking) {
        this.isTracking = isTracking;
        bytes = SPARE.get();
        SPARE.remove();
        if (bytes == null) {
            bytes = new byte[512];
        }
    }

    void free() {
        if (bytes.length <= 1 << 20) {
            SPARE.set(bytes);
        }
    }

    /** The bytes of a value, or null when a part of it cannot be read. */
    static Encoder encode(Object value, boolean isTracking) {
        Encoder encoder = new Encoder(isTracking);
        if (encoder.tryValue(value)) {
            return encoder;
        }
        encoder.free();
        return null;
    }

    /** The key of a cache, or null. */
    public static byte[] key(Object value) {
        Encoder encoder = encode(value, false);
        if (encoder == null) {
            return null;
        }
        byte[] key = Arrays.copyOf(encoder.bytes, encoder.length);
        encoder.free();
        return key;
    }

    private boolean tryValue(Object value) {
        try {
            value(value);
            return true;
        } catch (Unobservable | ConcurrentModificationException error) {
            return false;
        }
    }

    /**
     * Name of the type, address, size, and value. The address shows that two calls wrote to the
     * same place, whatever it contained.
     */
    static Encoder datum(Object value) {
        Encoder encoder = new Encoder(false);
        encoder.tag(TAG_LIST);
        encoder.count(4);
        encoder.text(value == null ? "null" : typeName(value.getClass()));
        if (value == null || isImmutable(value) || Structure.of(value.getClass()).id != null) {
            encoder.tag(TAG_NULL);
            encoder.tag(TAG_NULL);
        } else {
            encoder.address(value);
            encoder.integer(1);
        }
        int start = encoder.length;
        if (!encoder.tryValue(value)) {
            encoder.length = start;
            encoder.tag(TAG_UNOBSERVABLE);
        }
        return encoder;
    }

    private static boolean isImmutable(Object value) {
        return value instanceof String || value instanceof Number || value instanceof Boolean
                || value instanceof Character || value instanceof Enum || value instanceof Record;
    }

    private static String typeName(Class<?> type) {
        String name = type.getCanonicalName();
        return name != null ? name : type.getName();
    }

    private void room(int count) {
        if (length + (long) count > MAX_BYTES) {
            throw Unobservable.FOUND;
        }
        if (length + count > bytes.length) {
            bytes = Arrays.copyOf(bytes, Math.max(2 * bytes.length, length + count));
        }
    }

    private void tag(int tag) {
        room(1);
        bytes[length++] = (byte) tag;
    }

    private void count(int count) {
        room(4);
        for (int shift = 0; shift < 32; shift += 8) {
            bytes[length++] = (byte) (count >> shift);
        }
    }

    private void eight(long value) {
        room(8);
        for (int shift = 0; shift < 64; shift += 8) {
            bytes[length++] = (byte) (value >> shift);
        }
    }

    private void append(byte[] content) {
        room(content.length);
        System.arraycopy(content, 0, bytes, length, content.length);
        length += content.length;
    }

    /** A length and text without a type, as in names. */
    private void raw(String text) {
        byte[] content = text.getBytes(StandardCharsets.UTF_8);
        count(content.length);
        append(content);
    }

    private void text(String text) {
        for (int at = 0; at < text.length(); at++) {
            char unit = text.charAt(at);
            if (Character.isSurrogate(unit)) {
                if (Character.isHighSurrogate(unit) && at + 1 < text.length()
                        && Character.isLowSurrogate(text.charAt(at + 1))) {
                    at++;
                    continue;
                }
                // Half a character has no UTF-8.
                byte[] content = text.getBytes(StandardCharsets.UTF_16LE);
                tag(TAG_BYTES);
                count(content.length);
                append(content);
                return;
            }
        }
        tag(TAG_TEXT);
        raw(text);
    }

    private void address(Object object) {
        tag(TAG_ADDRESS);
        eight(Identity.of(object));
    }

    private void real(double value) {
        tag(TAG_FLOAT);
        eight(Double.doubleToLongBits(value));
    }

    private void integer(long value) {
        long magnitude = value < 0 ? -value : value;
        int size = (64 - Long.numberOfLeadingZeros(magnitude)) / 8 + 1;
        tag(TAG_INTEGER);
        count(size);
        room(size);
        for (int at = 0; at < size; at++) {
            bytes[length++] = (byte) (value >> Math.min(8 * at, 63));
        }
    }

    private void integer(BigInteger value) {
        int size = value.abs().bitLength() / 8 + 1;
        byte[] content = value.toByteArray();
        tag(TAG_INTEGER);
        count(size);
        room(size);
        for (int at = 0; at < size; at++) {
            bytes[length++] = at < content.length ? content[content.length - 1 - at]
                    : (byte) (value.signum() < 0 ? -1 : 0);
        }
    }

    /** An object of the JDK with one readable form. */
    private void simple(Object value, String text) {
        tag(TAG_OBJECT);
        raw(typeName(value.getClass()));
        tag(TAG_NULL);
        count(1);
        raw("value");
        text(text);
    }

    private void enter() {
        // Also ends at an object that contains itself.
        if (++depth > MAX_DEPTH) {
            throw Unobservable.FOUND;
        }
    }

    private void value(Object value) {
        if (value == null) {
            tag(TAG_NULL);
        } else if (value instanceof String text) {
            text(text);
        } else if (value instanceof Integer || value instanceof Long || value instanceof Short || value instanceof Byte) {
            integer(((Number) value).longValue());
        } else if (value instanceof Double || value instanceof Float) {
            real(((Number) value).doubleValue());
        } else if (value instanceof Boolean flag) {
            tag(flag ? TAG_TRUE : TAG_FALSE);
        } else if (value instanceof Character character) {
            text(character.toString());
        } else if (value.getClass().isArray()) {
            enter();
            array(value);
            depth--;
        } else if (value instanceof Enum<?> constant) {
            simple(constant.getDeclaringClass(), constant);
        } else {
            enter();
            object(value);
            depth--;
        }
    }

    private void simple(Class<?> type, Enum<?> constant) {
        tag(TAG_OBJECT);
        raw(typeName(type));
        tag(TAG_NULL);
        count(1);
        raw("name");
        text(constant.name());
    }

    private void object(Object value) {
        Class<?> type = value.getClass();
        if (Structure.isKnown(type)) {
            if (value instanceof Set<?> set) {
                entries(TAG_SET, set);
            } else if (value instanceof Map<?, ?> map) {
                entries(TAG_MAP, map.entrySet());
            } else if (value instanceof Collection<?> list) {
                Object[] items = list.toArray();
                tag(TAG_LIST);
                count(items.length);
                for (Object item : items) {
                    value(item);
                }
            } else if (value instanceof BigInteger number) {
                integer(number);
            } else if (value instanceof Optional<?> optional) {
                tag(TAG_LIST);
                count(optional.isPresent() ? 1 : 0);
                optional.ifPresent(this::value);
            } else if (value instanceof Class<?> literal) {
                simple(literal, literal.getName());
            } else if (value instanceof BigDecimal || value instanceof UUID || value instanceof URI
                    || value instanceof Path || value instanceof File || value instanceof Locale
                    || value instanceof Temporal || value instanceof TemporalAmount
                    || value instanceof java.time.ZoneId || value instanceof StringBuilder
                    || value instanceof java.util.Date || value instanceof Number) {
                simple(value, value.toString());
            } else {
                throw Unobservable.FOUND;
            }
            return;
        }
        fields(value, Structure.of(type));
    }

    private void fields(Object value, Structure about) {
        if (about.fields == null) {
            throw Unobservable.FOUND;
        }
        tag(TAG_OBJECT);
        raw(about.name);
        try {
            if (about.id != null) {
                value(about.id.get(value));
            } else if (isTracking) {
                address(value);
            } else {
                tag(TAG_NULL);
            }
            count(about.fields.length);
            for (Field field : about.fields) {
                raw(field.getName());
                int start = length;
                int before = depth;
                try {
                    value(field.get(value));
                } catch (Unobservable error) {
                    if (!isTracking) {
                        throw error;
                    }
                    // The rest of the object still tells which fields change.
                    length = start;
                    depth = before;
                    tag(TAG_UNOBSERVABLE);
                }
            }
        } catch (IllegalAccessException error) {
            throw Unobservable.FOUND;
        }
    }

    private void entries(int tag, Collection<?> all) {
        tag(tag);
        int at = length;
        count(0);
        int first = length;
        List<byte[]> entries = new ArrayList<>(all.size());
        for (Object one : all) {
            if (one instanceof Map.Entry<?, ?> entry && tag == TAG_MAP) {
                value(entry.getKey());
                value(entry.getValue());
            } else {
                value(one);
            }
            entries.add(Arrays.copyOfRange(bytes, first, length));
            length = first;
        }
        // Keys differ, and none is the beginning of another: whole entries have their order.
        entries.sort(Arrays::compareUnsigned);
        entries.forEach(this::append);
        int end = length;
        length = at;
        count(entries.size());
        length = end;
    }

    private void array(Object value) {
        if (value instanceof byte[] content) {
            tag(TAG_BYTES);
            count(content.length);
            append(content);
        } else if (value instanceof Object[] items) {
            tag(TAG_LIST);
            count(items.length);
            for (Object item : items) {
                value(item);
            }
        } else if (value instanceof boolean[] flags) {
            tag(TAG_LIST);
            count(flags.length);
            for (boolean flag : flags) {
                tag(flag ? TAG_TRUE : TAG_FALSE);
            }
        } else {
            numbers(value);
        }
    }

    /** The memory as it is. NaN and -0.0 are compared by their bits as well. */
    private void numbers(Object value) {
        int count = Array.getLength(value);
        String name;
        int width;
        if (value instanceof int[]) {
            name = "i32";
            width = 4;
        } else if (value instanceof long[]) {
            name = "i64";
            width = 8;
        } else if (value instanceof double[]) {
            name = "f64";
            width = 8;
        } else if (value instanceof float[]) {
            name = "f32";
            width = 4;
        } else if (value instanceof short[]) {
            name = "i16";
            width = 2;
        } else {
            name = "u16";
            width = 2;
        }
        long size = (long) count * width;
        if (size > MAX_BYTES) {
            throw Unobservable.FOUND;
        }
        tag(TAG_BUFFER);
        raw(name);
        count((int) size);
        room((int) size);
        ByteBuffer to = ByteBuffer.wrap(bytes, length, (int) size).order(ByteOrder.LITTLE_ENDIAN);
        if (value instanceof int[] all) {
            to.asIntBuffer().put(all);
        } else if (value instanceof long[] all) {
            to.asLongBuffer().put(all);
        } else if (value instanceof double[] all) {
            to.asDoubleBuffer().put(all);
        } else if (value instanceof float[] all) {
            to.asFloatBuffer().put(all);
        } else if (value instanceof short[] all) {
            to.asShortBuffer().put(all);
        } else {
            to.asCharBuffer().put((char[]) value);
        }
        length += (int) size;
    }

    /** Which fields of a class are read. */
    private static final class Structure {
        private static final ClassValue<Structure> ALL = new ClassValue<>() {
            @Override
            protected Structure computeValue(Class<?> type) {
                return new Structure(type);
            }
        };

        final String name;
        Field id;
        /** Null when they cannot be read. */
        Field[] fields;

        static Structure of(Class<?> type) {
            return ALL.get(type);
        }

        /** Classes whose methods can be called, because they are not of the program. */
        static boolean isKnown(Class<?> type) {
            return type.getClassLoader() == null || type.getName().startsWith("kotlin.collections.");
        }

        private Structure(Class<?> type) {
            Tracked options = null;
            for (Class<?> one = type; one != null && options == null; one = one.getSuperclass()) {
                options = one.getAnnotation(Tracked.class);
            }
            name = typeName(type);
            if (isKnown(type) || type.isHidden() || type.isSynthetic()
                    || type.getName().startsWith("kotlin.") && !isValue(type.getName())) {
                return;
            }
            List<Field> found = new ArrayList<>();
            for (Class<?> one = type; one != Object.class && one != Record.class; one = one.getSuperclass()) {
                if (isKnown(one)) {
                    // What the JDK keeps in a superclass cannot be seen.
                    return;
                }
                List<Field> own = new ArrayList<>();
                for (Field field : one.getDeclaredFields()) {
                    if (Modifier.isStatic(field.getModifiers()) || Modifier.isTransient(field.getModifiers())
                            || field.isSynthetic()) {
                        continue;
                    }
                    if (options != null && options.id().equals(field.getName())) {
                        id = field;
                    }
                    if (options == null || !Arrays.asList(options.skip()).contains(field.getName())) {
                        own.add(field);
                    }
                }
                found.addAll(0, own);
            }
            try {
                for (Field field : found) {
                    field.setAccessible(true);
                }
                if (id != null) {
                    id.setAccessible(true);
                }
            } catch (RuntimeException error) {
                // Its module is closed.
                id = null;
                return;
            }
            if (options != null && !options.id().isEmpty() && id == null) {
                Collector.warn("@Tracked: " + name + " has no field " + options.id());
            }
            fields = found.toArray(Field[]::new);
        }

        private static boolean isValue(String name) {
            return Set.of("kotlin.Pair", "kotlin.Triple", "kotlin.UInt", "kotlin.ULong", "kotlin.UShort",
                    "kotlin.UByte", "kotlin.time.Duration").contains(name);
        }
    }

    /** A number for each object, as long as it lives. */
    private static final class Identity extends WeakReference<Object> {
        private static final ConcurrentHashMap<Identity, Long> ALL = new ConcurrentHashMap<>();
        private static final ReferenceQueue<Object> GONE = new ReferenceQueue<>();
        private static final java.util.concurrent.atomic.AtomicLong LAST = new java.util.concurrent.atomic.AtomicLong();

        private final int hash;

        private Identity(Object object) {
            super(object, GONE);
            hash = System.identityHashCode(object);
        }

        static long of(Object object) {
            for (Reference<?> gone = GONE.poll(); gone != null; gone = GONE.poll()) {
                ALL.remove(gone);
            }
            return ALL.computeIfAbsent(new Identity(object), key -> 16 * LAST.incrementAndGet());
        }

        @Override
        public int hashCode() {
            return hash;
        }

        @Override
        public boolean equals(Object other) {
            return this == other || other instanceof Identity identity && get() != null && identity.get() == get();
        }
    }
}
