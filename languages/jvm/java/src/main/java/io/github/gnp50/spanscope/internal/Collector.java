package io.github.gnp50.spanscope.internal;

import java.util.HashMap;
import java.util.Map;

/** Starts the collection and writes the profile. */
public final class Collector {
    private Collector() {}

    public static final String VERSION = "0.1.0";

    /** False with SPANSCOPE_ENABLED=0. Then nothing is loaded or recorded. */
    public static final boolean IS_ENABLED = !isOff(System.getenv("SPANSCOPE_ENABLED"));

    private static volatile boolean isCollecting;
    private static volatile boolean hasStarted = !IS_ENABLED;

    private static boolean isOff(String value) {
        return value != null && value.strip().matches("(?i)0|false|off");
    }

    /** Whether events are recorded. Starts that at the first call. */
    public static boolean isReady() {
        return isCollecting || !hasStarted && begin();
    }

    private static boolean begin() {
        try {
            start(Map.of());
        } catch (Exception error) {
            warn(message(error) + "; the program runs without a profile");
        }
        return isCollecting;
    }

    static String message(Throwable error) {
        return error.getMessage() != null ? error.getMessage() : error.toString();
    }

    /** Tells the person who runs the program. */
    public static void warn(String message) {
        System.err.println("spanscope: " + message);
    }

    /** Begins the collection. Returns false when it had begun before. */
    public static synchronized boolean start(Map<String, Object> given) throws Exception {
        if (hasStarted) {
            return !IS_ENABLED;
        }
        Map<String, Object> settings = new HashMap<>(given);
        Object isFlushing = settings.remove("autoFlush");
        settings.putIfAbsent("program", program());
        try {
            Engine.load();
            int spoken = Engine.contractVersion();
            if (spoken != Wire.CONTRACT_VERSION) {
                throw new IllegalStateException("the library speaks version " + spoken
                        + " of the event format, this package version " + Wire.CONTRACT_VERSION
                        + "; reinstall spanscope-java");
            }
            Engine.start(settings, Clock.IS_FAKE ? 0 : Clock.now(), VERSION);
        } catch (LinkageError error) {
            throw new IllegalStateException("could not load the library: " + message(error), error);
        } finally {
            hasStarted = true;
        }
        if (!Clock.IS_FAKE) {
            Calibration.run();
        }
        if (isFlushing != Boolean.FALSE) {
            Runtime.getRuntime().addShutdownHook(new Thread(Collector::flushAtEnd, "spanscope"));
        }
        isCollecting = true;
        return true;
    }

    private static String program() {
        String command = System.getProperty("sun.java.command", "java").split(" ", 2)[0];
        String name = command.substring(Math.max(command.lastIndexOf('/'), command.lastIndexOf('\\')) + 1);
        return name.endsWith(".jar") ? name.substring(0, name.length() - 4)
                : name.substring(name.lastIndexOf('.') + 1);
    }

    private static void flushAtEnd() {
        if (Site.hasNone()) {
            warn("no call was measured; @Trace needs java -javaagent:spanscope-agent-" + VERSION + ".jar");
        }
        try {
            flush();
        } catch (Exception error) {
            warn("could not write the profile: " + message(error));
        }
    }

    /** Writes everything recorded until now and returns the path, or null without a collection. */
    public static String flush() throws Exception {
        if (!isReady()) {
            return null;
        }
        Local.submitAll();
        Local here = Local.existing();
        return Engine.flush(here == null || here.recorder == null ? -1 : here.recorder.track(), Clock.now());
    }
}
