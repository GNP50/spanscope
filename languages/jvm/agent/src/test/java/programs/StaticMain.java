package programs;

/** A static main without arguments, as Java 21 allows. */
public final class StaticMain {
    static void main() {
        Other.main();
    }

    /** Its main is an ordinary method. */
    static final class Other {
        static void main() {
            Programs.plain(1);
        }
    }
}
