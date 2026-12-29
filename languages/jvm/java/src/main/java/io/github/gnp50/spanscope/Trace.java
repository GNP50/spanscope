package io.github.gnp50.spanscope;

import java.lang.annotation.ElementType;
import java.lang.annotation.Retention;
import java.lang.annotation.RetentionPolicy;
import java.lang.annotation.Target;

/**
 * Measures each call of a method. Needs the agent: {@code java -javaagent:spanscope-agent.jar}.
 *
 * <p>Where a text names a value, it is a parameter or {@code this}, and may go on to fields:
 * {@code "order"}, {@code "this.rows"}. A name that does not exist fails at the first call.
 */
@Retention(RetentionPolicy.RUNTIME)
@Target({ElementType.METHOD, ElementType.CONSTRUCTOR})
public @interface Trace {
    /** Each call is a run of its own, to compare with other runs. */
    boolean root() default false;

    /** Class and method when left out. */
    String name() default "";

    /** Texts to group functions by. */
    String[] tags() default {};

    /** The input whose size matters: a collection, a map, an array, a text, or a number. */
    String size() default "";

    /** Compares the arguments of all calls, to see whether a cache would help. */
    boolean memoProbe() default false;

    /** What the result depends on, when that is not every argument. */
    String[] key() default {};

    /** Compares the results as well, to see whether the function always gives the same one. */
    boolean probeResult() default false;

    /**
     * Writes the most frequent arguments into the profile. Leave it out where they may hold
     * passwords or personal data.
     */
    boolean showArguments() default false;

    /** Every argument is read, and the result is new: to see which calls could run at once. */
    boolean flow() default false;

    /** Only these are read. */
    String[] reads() default {};

    /** These are changed or filled. */
    String[] writes() default {};

    /** Objects whose changes are recorded, with the fields that changed. */
    String[] track() default {};
}
