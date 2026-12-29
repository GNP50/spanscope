package io.github.gnp50.spanscope;

import io.github.gnp50.spanscope.internal.Data;

/** A value that a call uses, for {@link Span#flow}. */
public final class Access {
    final Data.Datum datum;

    private Access(String name, Object value, boolean isRead, boolean isWritten) {
        datum = new Data.Datum(name, value, isRead, isWritten);
    }

    /** The call uses this value. */
    public static Access reads(String name, Object value) {
        return new Access(name, value, true, false);
    }

    /** The call fills this object, whatever it contained. */
    public static Access writes(String name, Object value) {
        return new Access(name, value, false, true);
    }

    /** The call uses this object and changes it. */
    public static Access updates(String name, Object value) {
        return new Access(name, value, true, true);
    }
}
