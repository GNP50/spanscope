import Foundation
import SpanscopeFFI

#if canImport(Darwin)
import Darwin
#elseif canImport(Glibc)
import Glibc
#elseif canImport(Musl)
import Musl
#endif

/// The version of the package.
let packageVersion = "0.1.0"

/// The settings that a program makes. The others come from `SPANSCOPE_*`.
struct Settings: Sendable {
    var output: String?
    var format: Spanscope.Format?
    var sampleRate: Double?
    var maxRoots: Int?
    var subtractOverhead: Bool?
    var overwrite: Bool?
    var program: String?
    var version: String?
    var gitSha: String?
    var autoFlush: Bool?
}

/// Everything that lasts as long as the collection.
///
/// Unchecked: the tables change under `lock` alone.
final class Collector: @unchecked Sendable {
    private static let settingsLock = Lock()
    // Guarded by `settingsLock`, read once when the collection starts.
    nonisolated(unsafe) private static var settings = Settings()
    nonisolated(unsafe) private static var hasStarted = false

    /// Starts at its first use. `nil` when spanscope is off or cannot start.
    static let shared: Collector? = start()

    static func configure(_ made: Settings) -> Bool {
        settingsLock.with {
            if hasStarted {
                return false
            }
            settings = made
            return true
        }
    }

    private static func start() -> Collector? {
        let settings = settingsLock.with {
            hasStarted = true
            return self.settings
        }
        let off = ProcessInfo.processInfo.environment["SPANSCOPE_ENABLED"]?
            .trimmingCharacters(in: .whitespaces).lowercased()
        if off == "0" || off == "false" || off == "off" {
            return nil
        }
        let version = contractVersion()
        if version != Wire.contractVersion {
            warn(
                "the library speaks version \(version) of the event format, this package version "
                    + "\(Wire.contractVersion); the program runs without a profile")
            return nil
        }
        do {
            try SpanscopeFFI.start(config: config(settings), runtime: runtime())
        } catch {
            warn("\(describe(error)); the program runs without a profile")
            return nil
        }
        let autoFlush =
            settings.autoFlush
            ?? !["0", "false", "no"].contains(
                ProcessInfo.processInfo.environment["SPANSCOPE_AUTO_FLUSH"] ?? "1")
        if autoFlush {
            atexit {
                // The collector exists: it has registered this.
                _ = try? Collector.shared?.flush()
            }
        }
        let collector = Collector()
        collector.calibrate()
        return collector
    }

    private static func config(_ settings: Settings) -> Config {
        let format: OutputFormat? = settings.format.map {
            switch $0 {
            case .json: .json
            case .gzip: .gzip
            case .text: .text
            }
        }
        return Config(
            originNs: Clock.isFake ? 0 : Clock.now(),
            output: settings.output,
            format: format,
            sampleRate: settings.sampleRate,
            maxRoots: settings.maxRoots.map { UInt32(clamping: $0) },
            subtractOverhead: settings.subtractOverhead,
            overwrite: settings.overwrite,
            program: settings.program
                ?? CommandLine.arguments.first.map { URL(fileURLWithPath: $0).lastPathComponent },
            version: settings.version,
            gitSha: settings.gitSha)
    }

    private static func runtime() -> Runtime {
        Runtime(
            language: "swift", version: swiftVersion, package: "spanscope-swift",
            packageVersion: packageVersion, parallelism: .threads)
    }

    // Recorders that threads and tasks share. The first one has the stream of the main thread.
    let recorders: [Recorder]
    private let lock = Lock()
    private var chosen = 0
    private var idle: [Stream] = []
    private var hasMain = false
    private var sites: [String: UInt32?] = [:]
    private var names: [String: UInt32?] = [:]

    private init() {
        let count = min(max(4 * ProcessInfo.processInfo.activeProcessorCount, 4), 64)
        recorders = (0..<count).map { Recorder(number: $0, name: $0 == 0 ? "main" : nil) }
    }

    /// A stream of which nobody else uses the number.
    func takeStream(isMain: Bool = false) -> Stream {
        lock.lock()
        defer { lock.unlock() }
        if isMain && !hasMain {
            // Number 0 is the stream of the recorder itself, the only one with a name.
            hasMain = true
            return Stream(recorder: recorders[0], id: 0)
        }
        if let stream = idle.popLast() {
            return stream
        }
        chosen += 1
        let recorder = recorders[chosen % recorders.count]
        return Stream(recorder: recorder, id: recorder.nextID())
    }

    func release(_ stream: Stream) {
        if stream.id != 0 {
            lock.with { idle.append(stream) }
        }
    }

    /// The number of a place in the code. One name is one place. `nil` when the engine
    /// accepts no more names.
    func site(_ name: String, file: String, line: UInt32, tags: [String]) -> UInt32? {
        lock.with {
            if let found = sites[name] {
                return found
            }
            let id = try? SpanscopeFFI.site(name: name, file: file, line: line, tags: tags)
            sites[name] = id
            return id
        }
    }

    /// The number of the name of a metric, a datum, or a cache.
    func name(_ text: String) -> UInt32? {
        lock.with {
            if let found = names[text] {
                return found
            }
            let id = try? intern(text: text)
            names[text] = id
            return id
        }
    }

    func flush() throws -> String {
        for recorder in recorders {
            recorder.lock.with { recorder.submit() }
        }
        return try SpanscopeFFI.flush(current: nil, nowNs: Clock.now())
    }

    /// Finds what a call costs, inside of its own time and to its caller.
    private func calibrate() {
        if Clock.isFake {
            return
        }
        let thread = ThreadState.current
        let recorder = Recorder(number: recorders.count, isApart: true)
        let stream = Stream(recorder: recorder, id: recorder.newID())
        let calls = 400
        var least: (inner: UInt64, outer: UInt64) = (.max, .max)
        for _ in 0..<12 {
            var start = Clock.now()
            for _ in 0..<calls {
                empty()
            }
            let expected = Clock.now() - start
            recorder.clear()
            thread.stack.append(Frame(id: 1, stream: stream, task: currentTask()))
            start = Clock.now()
            for _ in 0..<calls {
                traced()
            }
            let total = Clock.now() - start
            thread.stack.removeLast()
            var inside: UInt64 = 0
            var started: UInt64 = 0
            recorder.scan { kind, when in
                if UInt32(kind) == Wire.kindStart {
                    started = when
                } else if UInt32(kind) == Wire.kindEnd {
                    inside += when - started
                }
            }
            least.inner = min(least.inner, (inside - min(expected, inside)) / UInt64(calls))
            least.outer = min(least.outer, (total - min(expected, total)) / UInt64(calls))
        }
        withExtendedLifetime(recorder) {}
        let outer = least.outer - min(least.inner, least.outer)
        SpanscopeFFI.calibrate(
            innerNs: least.inner, outerNs: outer, rootInnerNs: least.inner, rootOuterNs: outer)
    }

    @inline(never) private func empty() {}

    @inline(never) private func traced() {
        let call = beginCall(
            "spanscope.calibrate", file: #filePath, line: #line, root: false, tags: [], collector: self)
        call.end()
    }
}

/// The text of an error of the engine, without the names that UniFFI puts around it.
func describe(_ error: any Error) -> String {
    switch error {
    case SpanscopeError.Config(let message), SpanscopeError.Export(let message): message
    case SpanscopeError.NotCollecting: "spanscope does not collect in this process"
    default: "\(error)"
    }
}

/// The version of the compiler, which is the version of the runtime it links.
private var swiftVersion: String {
    #if compiler(>=6.5)
    "6.5 or later"
    #elseif compiler(>=6.4)
    "6.4"
    #elseif compiler(>=6.3)
    "6.3"
    #else
    "6.2"
    #endif
}
