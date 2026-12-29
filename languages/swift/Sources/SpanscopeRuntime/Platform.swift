import Foundation

#if canImport(Darwin)
import Darwin
#elseif canImport(Glibc)
import Glibc
#elseif canImport(Musl)
import Musl
#endif

/// A mutex of the system. `Synchronization.Mutex` needs a newer macOS than the package does.
/// Unchecked: the mutex is what makes its users safe.
final class Lock: @unchecked Sendable {
    private let mutex: UnsafeMutablePointer<pthread_mutex_t>

    init() {
        mutex = .allocate(capacity: 1)
        pthread_mutex_init(mutex, nil)
    }

    deinit {
        pthread_mutex_destroy(mutex)
        mutex.deallocate()
    }

    @inline(__always) func lock() { pthread_mutex_lock(mutex) }
    @inline(__always) func unlock() { pthread_mutex_unlock(mutex) }

    @inline(__always) func with<T>(_ body: () -> T) -> T {
        lock()
        defer { unlock() }
        return body()
    }
}

/// The clock of the events. With `SPANSCOPE_FAKE_CLOCK=1`, which the conformance tests set,
/// only `Clock.advance` moves it.
enum Clock {
    static let isFake = ProcessInfo.processInfo.environment["SPANSCOPE_FAKE_CLOCK"] == "1"
    private static let fakeLock = Lock()
    // Guarded by `fakeLock`.
    nonisolated(unsafe) private static var fake: UInt64 = 0

    @inline(__always) static func now() -> UInt64 {
        if isFake {
            return fakeLock.with { fake }
        }
        var time = timespec()
        clock_gettime(CLOCK_MONOTONIC, &time)
        return UInt64(time.tv_sec) &* 1_000_000_000 &+ UInt64(time.tv_nsec)
    }

    static func advance(_ nanoseconds: UInt64) {
        fakeLock.with { fake += nanoseconds }
    }

    /// Processor time of the process, unless the clock is fake.
    static func processor() -> UInt64? {
        if isFake {
            return nil
        }
        var time = timespec()
        guard clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &time) == 0 else { return nil }
        return UInt64(time.tv_sec) &* 1_000_000_000 &+ UInt64(time.tv_nsec)
    }
}

func warn(_ message: String) {
    FileHandle.standardError.write(Data("spanscope: \(message)\n".utf8))
}
