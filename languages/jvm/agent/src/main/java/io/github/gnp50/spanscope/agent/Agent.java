package io.github.gnp50.spanscope.agent;

import java.lang.instrument.Instrumentation;
import java.util.ArrayList;
import java.util.List;

/**
 * Starts with {@code java -javaagent:spanscope-agent.jar}. After a {@code =} it takes options,
 * separated by semicolons:
 *
 * <ul>
 *   <li>{@code auto} measures the methods of the program without marks,
 *   <li>{@code include=com.example.*,org.other.Shop} measures these instead,
 *   <li>{@code exclude=com.example.generated.*} leaves these out.
 * </ul>
 */
public final class Agent {
    private Agent() {}

    /** Called by the JVM before the program. */
    public static void premain(String options, Instrumentation instrumentation) {
        if (!io.github.gnp50.spanscope.internal.Collector.IS_ENABLED) {
            return;
        }
        instrumentation.addTransformer(new Transformer(new Selection(options == null ? "" : options)));
    }

    /** Which classes are measured without marks. */
    static final class Selection {
        private boolean isAutomatic;
        private final List<String> include = new ArrayList<>();
        private final List<String> exclude = new ArrayList<>();

        Selection(String options) {
            for (String option : options.split(";")) {
                String[] parts = option.strip().split("=", 2);
                switch (parts[0]) {
                    case "" -> { }
                    case "auto" -> isAutomatic = true;
                    case "include" -> include.addAll(List.of(parts[1].split(",")));
                    case "exclude" -> exclude.addAll(List.of(parts[1].split(",")));
                    default -> throw new IllegalArgumentException("spanscope: unknown option " + parts[0]
                            + "; there are auto, include, and exclude");
                }
            }
        }

        private static boolean matches(List<String> patterns, String name) {
            for (String pattern : patterns) {
                String start = pattern.endsWith("*") ? pattern.substring(0, pattern.length() - 1) : pattern;
                if (pattern.endsWith("*") ? name.startsWith(start) : name.equals(start) || name.startsWith(start + "$")) {
                    return true;
                }
            }
            return false;
        }

        boolean hasAny() {
            return isAutomatic || !include.isEmpty();
        }

        /** `location` is where the class was loaded from. */
        boolean contains(String name, String location) {
            if (matches(exclude, name)) {
                return false;
            }
            return include.isEmpty() ? isAutomatic && isProgram(location) : matches(include, name);
        }

        /** Its own classes lie in folders, or in the one file that was started. */
        private static boolean isProgram(String location) {
            if (location == null) {
                return false;
            }
            String started = System.getProperty("sun.java.command", "").split(" ", 2)[0].replace('\\', '/');
            return location.endsWith("/") && !location.contains("!/") || location.contains("BOOT-INF/classes")
                    || location.contains("WEB-INF/classes")
                    || started.endsWith(".jar") && location.endsWith(started.substring(started.lastIndexOf('/') + 1));
        }
    }
}
