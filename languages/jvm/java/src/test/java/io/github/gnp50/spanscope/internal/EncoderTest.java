package io.github.gnp50.spanscope.internal;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import io.github.gnp50.spanscope.Tracked;
import java.math.BigDecimal;
import java.math.BigInteger;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HexFormat;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.TreeMap;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import org.junit.jupiter.api.Test;

class EncoderTest {
    private static String bytes(Object value) {
        byte[] key = Encoder.key(value);
        return key == null ? "unobservable" : HexFormat.of().formatHex(key);
    }

    /** The examples in `conformance/values.json` whose types Java has. */
    @Test
    void writesWhatEveryLanguageWrites() throws Exception {
        String all = Files.readString(Path.of("../../../conformance/values.json"));
        Matcher example = Pattern.compile(
                "\\{\"value\": \\[\"(null|bool|integer|float|text|bytes)\"(?:, (\"(?:[^\"\\\\]|\\\\.)*\"|true|false))?], \"bytes\": \"([0-9a-f]*)\"}")
                .matcher(all);
        int count = 0;
        while (example.find()) {
            count++;
            String text = example.group(2);
            String content = text != null && text.startsWith("\"") ? unquote(text) : text;
            Object value = switch (example.group(1)) {
                case "null" -> null;
                case "bool" -> Boolean.valueOf(content);
                case "integer" -> new BigInteger(content);
                case "float" -> Double.longBitsToDouble(Long.parseUnsignedLong(content, 16));
                case "text" -> content;
                default -> HexFormat.of().parseHex(content);
            };
            assertEquals(example.group(3), bytes(value), example.group());
            if (value instanceof BigInteger number && number.bitLength() < 64) {
                assertEquals(example.group(3), bytes(number.longValue()), example.group());
            }
        }
        assertTrue(count > 30, count + " examples");
    }

    private static String unquote(String text) {
        StringBuilder result = new StringBuilder();
        for (int at = 1; at < text.length() - 1; at++) {
            char unit = text.charAt(at);
            if (unit != '\\') {
                result.append(unit);
            } else if (text.charAt(++at) == 'u') {
                result.append((char) Integer.parseInt(text.substring(at + 1, at + 5), 16));
                at += 4;
            } else {
                result.append(switch (text.charAt(at)) {
                    case 'n' -> '\n';
                    case 't' -> '\t';
                    case 'r' -> '\r';
                    case 'b' -> '\b';
                    case 'f' -> '\f';
                    default -> text.charAt(at);
                });
            }
        }
        return result.toString();
    }

    record Point(double x, double y) {}

    @Tracked(id = "number", skip = "cache")
    static class Order {
        final int number = 7;
        List<String> items = List.of("a");
        Runnable cache = () -> { };
        transient int scratch = 3;
    }

    static class Express extends Order {
        String carrier = "x";
    }

    enum Color { RED { } }

    @Test
    void readsTheTypesOfJava() {
        assertEquals("0701000000" + "050100000061", bytes(List.of("a")));
        assertEquals("0701000000" + "050100000061", bytes(new Object[] {"a"}));
        assertEquals("090300000005010000006105010000006205020000006161", bytes(Set.of("b", "aa", "a")));
        assertEquals("0a02000000050100000061030100000002050100000062030100000001", bytes(Map.of("b", 1, "a", 2)));

        assertEquals("0c0300000066363408000000000000000000f03f", bytes(new double[] {1}));
        assertEquals("0c03000000693332040000000100" + "0000", bytes(new int[] {1}));
        assertEquals("060100000030", bytes(new byte[] {0x30}));
        assertEquals("050100000078", bytes('x'));
        assertEquals(bytes(List.of()), bytes(Optional.empty()));
        assertEquals(bytes(new TreeMap<>(Map.of("a", 1, "b", 2))), bytes(new LinkedHashMap<>(Map.of("b", 2, "a", 1))));
        assertEquals(bytes(new BigDecimal("1.0")), bytes(new BigDecimal("1.0")));
        assertNotEquals(bytes(new BigDecimal("1.0")), bytes(new BigDecimal("1.00")));
        assertEquals(bytes(Instant.EPOCH), bytes(Instant.ofEpochSecond(0)));
        assertNotEquals(bytes(1), bytes(1.0));
        assertNotEquals(bytes(new int[] {1}), bytes(new long[] {1}));
        assertTrue(bytes(Color.RED).endsWith(HexFormat.of().formatHex("RED".getBytes())), bytes(Color.RED));
        assertTrue(bytes("\ud800").startsWith("06"));
    }

    @Test
    void readsFieldsAndRunsNothing() {
        assertEquals(bytes(new Point(1, 2)), bytes(new Point(1, 2)));
        assertNotEquals(bytes(new Point(1, 2)), bytes(new Point(2, 1)));
        String order = bytes(new Order());
        assertTrue(order.contains("030100000007" + "02000000"), order);
        assertTrue(bytes(new Express()).length() > order.length());
        assertEquals("unobservable", bytes((Runnable) () -> { }));
        assertEquals("unobservable", bytes(new Thread()));
        assertEquals("unobservable", bytes(List.of(1).iterator()));
        assertEquals("unobservable", bytes(new ArrayList<>(Arrays.asList(1, new Object()))));
        List<Object> endless = new ArrayList<>();
        endless.add(endless);
        assertEquals("unobservable", bytes(endless));
        Object own = new HashMap<String, Integer>() {
            @Override
            public Set<Map.Entry<String, Integer>> entrySet() {
                throw new AssertionError("a method of the program ran");
            }
        };
        assertEquals("unobservable", bytes(own));
    }

    @Test
    void recognizesObjectsWhileTheyLive() {
        class Plain {
            int value = 1;
        }

        Plain first = new Plain();
        Plain second = new Plain();
        byte[] before = Arrays.copyOf(Encoder.encode(first, true).bytes, 60);
        assertTrue(Arrays.equals(before, Arrays.copyOf(Encoder.encode(first, true).bytes, 60)));
        assertTrue(!Arrays.equals(before, Arrays.copyOf(Encoder.encode(second, true).bytes, 60)));
    }

    @Test
    void findsTheLineAroundAnInlineFunction() {
        String table = "SMAP\nA.kt\nKotlin\n*S Kotlin\n*F\n+ 1 A.kt\na/AKt\n*L\n1#1,50:1\n*S KotlinDebug\n"
                + "*F\n+ 1 A.kt\na/AKt\n*L\n9#1:51\n12#1:60,5\n*E\n";
        assertEquals(12, InlineLines.outside(table, 62));
        assertEquals(9, InlineLines.outside(table, 51));
        assertEquals(20, InlineLines.outside(table, 20));
        assertEquals(20, InlineLines.outside("nothing", 20));
    }
}
