package io.github.gnp50.spanscope.internal;

import java.util.List;
import java.util.concurrent.ConcurrentHashMap;

/** A place in the code. One name is one place. */
public final class Site {
    private static final StackWalker WALKER = StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE);
    private static final ConcurrentHashMap<String, Site> SITES = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<String, Integer> NAMES = new ConcurrentHashMap<>();
    private static final int REFUSED = -1;

    private final int id;

    private Site(int id) {
        this.id = id;
    }

    int id() {
        return id;
    }

    /** False when the engine accepts no more names. */
    public boolean isValid() {
        return id != REFUSED;
    }

    /** The place called `name`, which is where the code outside of this package calls it. */
    public static Site of(String name, String... tags) {
        Site found = SITES.get(name);
        if (found != null) {
            return found;
        }
        StackWalker.StackFrame caller = WALKER.walk(frames -> frames
                .filter(frame -> !frame.getClassName().startsWith("io.github.gnp50.spanscope."))
                .findFirst().orElse(null));
        return caller == null ? of(name, "", 0, tags)
                : of(name, file(caller.getClassName(), caller.getFileName()), InlineLines.outside(caller), tags);
    }

    /** The path of a source file below the folder of sources. */
    public static String file(String className, String fileName) {
        int end = className.lastIndexOf('.');
        String folder = end < 0 ? "" : className.substring(0, end + 1).replace('.', '/');
        return fileName == null ? "" : folder + fileName;
    }

    public static Site of(String name, String file, int line, String... tags) {
        return of(name, name, file, line, tags);
    }

    /** One of a method. Another method may have the same name. */
    static Site ofMethod(String name, String file, int line, String... tags) {
        return of(name + '\n' + file + '\n' + line, name, file, line, tags);
    }

    /** Whether nothing but the calibration has asked for a place. */
    static boolean hasNone() {
        return SITES.size() < 2;
    }

    private static Site of(String key, String name, String file, int line, String[] tags) {
        return SITES.computeIfAbsent(key, any -> {
            try {
                return new Site(Engine.site(name, file, line, List.of(tags)));
            } catch (Exception error) {
                return new Site(REFUSED);
            }
        });
    }

    /** The number of a name, or -1. */
    static int name(String name) {
        Integer found = NAMES.get(name);
        return found != null ? found : NAMES.computeIfAbsent(name, key -> {
            try {
                return Engine.intern(key);
            } catch (Exception error) {
                return REFUSED;
            }
        });
    }
}
