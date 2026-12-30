package io.github.gnp50.spanscope;

import java.lang.annotation.ElementType;
import java.lang.annotation.Inherited;
import java.lang.annotation.Retention;
import java.lang.annotation.RetentionPolicy;
import java.lang.annotation.Target;

/** Says how to recognize the objects of a class, and what of them to compare. */
@Inherited
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.TYPE)
public @interface Tracked {
    /** The field that names an object. Without it an object is recognized as long as it lives. */
    String id() default "";

    /** Fields to leave out. */
    String[] skip() default {};
}
