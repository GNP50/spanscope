package programs;

/** A main that needs an object, and comes from the class above. */
public final class InstanceMain extends InstanceBase {
    /** Its main is an ordinary method. */
    static final class Other {
        void main() {
            Programs.plain(1);
        }
    }
}
