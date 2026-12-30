/// For the tests of the package and the conformance programs.
@_spi(Testing)
public enum SpanscopeTesting {
    /// Moves the fake clock, which `SPANSCOPE_FAKE_CLOCK=1` selects.
    public static func advance(_ nanoseconds: UInt64) {
        Clock.advance(nanoseconds)
    }

    /// The canonical bytes of a value, `nil` when it cannot be read.
    public static func encode(_ value: Any) -> [UInt8]? {
        Encoder.encode(value)
    }
}
