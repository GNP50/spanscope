package io.github.gnp50.spanscope.internal;

import java.io.InputStream;
import java.nio.charset.StandardCharsets;

/**
 * Kotlin copies an inline function to where it is called and gives the copy lines behind the end
 * of the file. The class file says which line of the caller each of them stands for.
 */
public final class InlineLines {
    private InlineLines() {}

    static int outside(StackWalker.StackFrame frame) {
        int line = frame.getLineNumber();
        String file = frame.getFileName();
        if (file == null || !file.endsWith(".kt")) {
            return line;
        }
        Class<?> type = frame.getDeclaringClass();
        String name = type.getName();
        try (InputStream content = type.getResourceAsStream(name.substring(name.lastIndexOf('.') + 1) + ".class")) {
            return content == null ? line
                    : outside(new String(content.readAllBytes(), StandardCharsets.ISO_8859_1), line);
        } catch (java.io.IOException error) {
            return line;
        }
    }

    /** `text` has a table with lines like {@code 26#1:338,12}: line 26 stands for 12 from 338 on. */
    public static int outside(String text, int line) {
        int start = text.indexOf("*S KotlinDebug\n");
        int from = text.indexOf("*L\n", start);
        int end = text.indexOf("*E\n", from);
        if (start < 0 || from < 0 || end < 0) {
            return line;
        }
        for (String entry : text.substring(from + 3, end).split("\n")) {
            String[] sides = entry.split(":");
            String[] range = sides[sides.length - 1].split(",");
            int first = Integer.parseInt(range[0]);
            int count = range.length > 1 ? Integer.parseInt(range[1]) : 1;
            if (line >= first && line < first + count) {
                return Integer.parseInt(sides[0].split("[#,]")[0]);
            }
        }
        return line;
    }
}
