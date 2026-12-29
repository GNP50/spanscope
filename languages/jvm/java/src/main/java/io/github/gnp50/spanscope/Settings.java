package io.github.gnp50.spanscope;

import io.github.gnp50.spanscope.internal.Collector;
import java.util.HashMap;
import java.util.Map;

/**
 * Settings of the collection. What is left out comes from the environment variables
 * {@code SPANSCOPE_*}, then from the defaults.
 *
 * <pre>{@code
 * Spanscope.settings().output("checkout.json").sampleRate(0.1).start();
 * }</pre>
 */
public final class Settings {
    /** How the profile is written. */
    public enum Format {
        /** JSON. */
        JSON,
        /** JSON, compressed with gzip. */
        GZIP,
        /** A summary to read in a terminal. */
        TEXT
    }

    private final Map<String, Object> values = new HashMap<>();

    Settings() {}

    private Settings with(String name, Object value) {
        values.put(name, value);
        return this;
    }

    /** The file to write. */
    public Settings output(String path) {
        return with("output", path);
    }

    /** How it is written. */
    public Settings format(Format format) {
        return with("format", format.name());
    }

    /** The share of runs to keep, between 0 and 1. */
    public Settings sampleRate(double rate) {
        return with("sampleRate", rate);
    }

    /** How many runs are kept with all details. */
    public Settings maxRoots(int count) {
        return with("maxRoots", count);
    }

    /** Whether the cost of tracing is taken out of the times of functions. */
    public Settings subtractOverhead(boolean isSubtracted) {
        return with("subtractOverhead", isSubtracted);
    }

    /** Whether an existing file is replaced. */
    public Settings overwrite(boolean isReplaced) {
        return with("overwrite", isReplaced);
    }

    /** The name of the program. */
    public Settings program(String name) {
        return with("program", name);
    }

    /** The version of the program. */
    public Settings version(String version) {
        return with("version", version);
    }

    /** The Git revision of the program. */
    public Settings gitSha(String revision) {
        return with("gitSha", revision);
    }

    /** Whether the profile is written when the program ends. */
    public Settings autoFlush(boolean isFlushing) {
        return with("autoFlush", isFlushing);
    }

    /**
     * Starts the collection.
     *
     * @throws IllegalStateException when it has already started, or a setting is not valid
     */
    public void start() {
        boolean hasBegun;
        try {
            hasBegun = Collector.start(values);
        } catch (RuntimeException error) {
            throw error;
        } catch (Exception error) {
            throw new IllegalStateException(error.getMessage(), error);
        }
        if (!hasBegun) {
            throw new IllegalStateException("spanscope already collects: call start() before the first span");
        }
    }
}
