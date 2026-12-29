import SpanscopeFFI

/// Settings, annotations of the open runs, and the profile.
public enum Spanscope {
    /// Encoding of the profile file.
    public enum Format: Sendable {
        case json, gzip, text
    }

    /// The collection has started already, so settings come too late.
    public struct AlreadyStarted: Error, CustomStringConvertible {
        public var description: String {
            "spanscope already collects: call Spanscope.initialize before the first span"
        }
    }

    /// Why the profile was not written.
    public struct FlushFailed: Error, CustomStringConvertible {
        public let description: String
    }

    /// Settings, before the first span. What is left out comes from `SPANSCOPE_*`. With
    /// `autoFlush` false nothing is written when the program ends: call `flush`.
    public static func initialize(
        output: String? = nil, format: Format? = nil, sampleRate: Double? = nil,
        maxRoots: Int? = nil, subtractOverhead: Bool? = nil, overwrite: Bool? = nil,
        program: String? = nil, version: String? = nil, gitSha: String? = nil, autoFlush: Bool? = nil
    ) throws(AlreadyStarted) {
        let settings = Settings(
            output: output, format: format, sampleRate: sampleRate, maxRoots: maxRoots,
            subtractOverhead: subtractOverhead, overwrite: overwrite, program: program,
            version: version, gitSha: gitSha, autoFlush: autoFlush)
        if !Collector.configure(settings) {
            throw AlreadyStarted()
        }
    }

    /// Writes everything recorded until now and returns the path of the profile. It also
    /// happens by itself when the program ends. `nil` when spanscope is off.
    @discardableResult
    public static func flush() throws(FlushFailed) -> String? {
        guard let collector = Collector.shared else { return nil }
        do {
            return try collector.flush()
        } catch {
            throw FlushFailed(description: describe(error))
        }
    }

    /// Sets a number of the open runs, for example how many rows were read.
    public static func metric(_ name: String, _ value: Double) {
        annotate { collector, call, stream in
            guard let id = collector.name(name) else { return }
            stream.recorder.put(
                stream.id, Wire.kindMetric, id, call, value.bitPattern, Clock.now())
        }
    }

    /// Sets a text of the open runs, for example where the rows came from.
    public static func attribute(_ name: String, _ value: String) {
        annotate { collector, call, stream in
            guard let id = collector.name(name) else { return }
            stream.recorder.put(
                stream.id, Wire.kindAttribute, id, call, payload: Array(value.utf8))
        }
    }

    /// Says how the open runs ended, to compare runs that ended alike.
    public static func outcome(_ value: String) {
        annotate { _, call, stream in
            stream.recorder.put(stream.id, Wire.kindOutcome, 0, call, payload: Array(value.utf8))
        }
    }

    /// Declares the size of the input of the innermost call, when it is known only there.
    public static func size(_ size: Int) {
        annotate { _, call, stream in
            stream.recorder.put(
                stream.id, Wire.kindSize, 0, call, UInt64(max(size, 0)), Clock.now())
        }
    }

    private static func annotate(_ body: (Collector, UInt64, Stream) -> Void) {
        guard let collector = Collector.shared, let call = innermostCall() else { return }
        call.stream.recorder.lock.with { body(collector, call.id, call.stream) }
    }

    /// Remembers the open call for work that is started now and runs elsewhere.
    public static func propagate() -> Handoff {
        Handoff()
    }

    /// Declares that the innermost asynchronous call has waited for every task that it has
    /// started and that has ended: call it after the `await` of an `async let`, of a task
    /// group, or of a task. Without it the report cannot tell that the call waited.
    public static func join() {
        guard let collector = Collector.shared, let frame = Context.current,
            frame.task == currentTask()
        else { return }
        _ = collector
        for work in frame.takeFinished() {
            work.fork.release(on: frame.stream, joined: true)
        }
    }

    /// Runs `spanscope report` with these arguments.
    public static func report(_ arguments: [String]) -> (success: Bool, output: String, errors: String) {
        let outcome = SpanscopeFFI.report(options: arguments)
        return (outcome.success, outcome.output, outcome.errors)
    }
}
