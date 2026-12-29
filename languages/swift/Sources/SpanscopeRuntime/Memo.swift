import Foundation

/// The result of a function differs from the stored one: it depends on something that is not
/// part of the key.
public struct MemoVerifyError: Error, CustomStringConvertible {
    public let name: String
    public var description: String { "spanscope: \(name): another result for the same key" }
}

/// Keeps the results of a function that depends only on its key.
///
///     let areas = Memo<Size, Double>("area", maxEntries: 1000)
///
///     func area(_ size: Size) -> Double {
///         areas.value(for: size) { size.width * size.height }
///     }
///
/// No lock is held while the function runs: two callers may compute the same result, and the
/// first one is kept. Works with and without a profile.
///
/// Unchecked: what changes is guarded by `lock`.
public final class Memo<Key: Hashable & Sendable, Value: Sendable>: @unchecked Sendable {
    public struct Stats: Sendable, Equatable {
        public var hits = 0, misses = 0, inserts = 0, evictions = 0, bypasses = 0
        public var verifyFailures = 0, entries = 0
        /// Estimated, and only counted with `maxBytes`.
        public var bytes = 0
    }

    private let name: String
    private let maxEntries: Int?
    private let maxBytes: Int?
    private let clearWhenFull: Bool
    private let toggle: String?
    private let verify: Bool
    private let verifyWith: String?
    private let lock = Lock()
    private var results: [Key: Value] = [:]
    private var counts = Stats()

    /// `maxBytes` limits keys and results, as estimated from their content. A full cache
    /// keeps what it has, or with `clearWhenFull` starts again from empty. `toggle` names an
    /// environment variable that switches the cache off when it is 0, and `verifyWith` one
    /// that makes it compute every result again while it is 1.
    public init(
        _ name: String, maxEntries: Int? = nil, maxBytes: Int? = nil, clearWhenFull: Bool = false,
        toggle: String? = nil, verify: Bool = false, verifyWith: String? = nil
    ) {
        self.name = name
        self.maxEntries = maxEntries
        self.maxBytes = maxBytes
        self.clearWhenFull = clearWhenFull
        self.toggle = toggle
        self.verify = verify
        self.verifyWith = verifyWith
    }

    /// The result for a key, computed if there is none. An error is thrown on and nothing is
    /// stored. With `verify` this traps on a stale result; `verified` throws instead.
    public func value<E: Error>(for key: Key, _ compute: () throws(E) -> Value) throws(E) -> Value {
        let found = lookup(key)
        if case .hit(let stored) = found {
            if isVerifying {
                let again = try compute()
                if differ(stored, again) {
                    count(Wire.memoVerifyFailure, 1)
                    preconditionFailure(MemoVerifyError(name: name).description)
                }
            }
            return stored
        }
        let result = try compute()
        if case .bypass = found {
            return result
        }
        return insert(key, result)
    }

    /// The same for a function with an `await`.
    public nonisolated(nonsending) func value<E: Error>(
        for key: Key, _ compute: nonisolated(nonsending) () async throws(E) -> Value
    ) async throws(E) -> Value {
        let found = lookup(key)
        if case .hit(let stored) = found {
            if isVerifying {
                let again = try await compute()
                if differ(stored, again) {
                    count(Wire.memoVerifyFailure, 1)
                    preconditionFailure(MemoVerifyError(name: name).description)
                }
            }
            return stored
        }
        let result = try await compute()
        if case .bypass = found {
            return result
        }
        return insert(key, result)
    }

    /// `value`, which throws `MemoVerifyError` when a stored result differs from a new one.
    public func verified(for key: Key, _ compute: () throws -> Value) throws -> Value {
        let found = lookup(key)
        if case .hit(let stored) = found {
            if differ(stored, try compute()) {
                count(Wire.memoVerifyFailure, 1)
                throw MemoVerifyError(name: name)
            }
            return stored
        }
        let result = try compute()
        if case .bypass = found {
            return result
        }
        return insert(key, result)
    }

    public var stats: Stats {
        lock.with {
            var stats = counts
            stats.entries = results.count
            return stats
        }
    }

    /// Empties the cache and returns how many results it held.
    @discardableResult
    public func clear() -> Int {
        let held = lock.with {
            let held = results.count
            results = [:]
            counts.bytes = 0
            return held
        }
        event(Wire.memoEntries, 0)
        event(Wire.memoBytes, 0)
        return held
    }

    private enum Lookup {
        case hit(Value)
        case miss
        case bypass
    }

    private var isVerifying: Bool {
        verify || verifyWith.map { environment($0) == "1" } ?? false
    }

    private func lookup(_ key: Key) -> Lookup {
        if let toggle, environment(toggle) == "0" {
            count(Wire.memoBypass, 1)
            Spanscope.attribute("memo.\(name)", "bypass")
            return .bypass
        }
        if let found = lock.with({ results[key] }) {
            count(Wire.memoHit, 1)
            Spanscope.attribute("memo.\(name)", "hit")
            return .hit(found)
        }
        count(Wire.memoMiss, 1)
        Spanscope.attribute("memo.\(name)", "miss")
        return .miss
    }

    private func environment(_ variable: String) -> String? {
        getenv(variable).map { String(cString: $0) }
    }

    private func differ(_ stored: Value, _ again: Value) -> Bool {
        guard let one = Encoder.encode(stored), let other = Encoder.encode(again) else {
            return false
        }
        return one != other
    }

    private func insert(_ key: Key, _ result: Value) -> Value {
        let size =
            maxBytes == nil
            ? 0 : (Encoder.encode(key)?.count ?? 0) + (Encoder.encode(result)?.count ?? 0)
        lock.lock()
        if let found = results[key] {
            lock.unlock()
            return found
        }
        var dropped = 0
        let isFull =
            maxEntries.map { results.count >= $0 } ?? false
            || maxBytes.map { counts.bytes + size > $0 } ?? false
        if isFull {
            if !clearWhenFull || maxEntries == 0 || maxBytes.map({ size > $0 }) ?? false {
                lock.unlock()
                return result
            }
            dropped = results.count
            results = [:]
            counts.bytes = 0
        }
        results[key] = result
        counts.bytes += size
        let (entries, bytes) = (results.count, counts.bytes)
        lock.unlock()
        if dropped > 0 {
            count(Wire.memoEviction, UInt64(dropped))
        }
        count(Wire.memoInsert, 1)
        event(Wire.memoEntries, UInt64(entries))
        event(Wire.memoBytes, UInt64(bytes))
        return result
    }

    private func count(_ operation: UInt32, _ amount: UInt64) {
        let number = Int(clamping: amount)
        lock.with {
            switch operation {
            case Wire.memoHit: counts.hits += number
            case Wire.memoMiss: counts.misses += number
            case Wire.memoInsert: counts.inserts += number
            case Wire.memoEviction: counts.evictions += number
            case Wire.memoBypass: counts.bypasses += number
            default: counts.verifyFailures += number
            }
        }
        event(operation, amount)
    }

    private func event(_ operation: UInt32, _ amount: UInt64) {
        guard let collector = Collector.shared, let id = collector.name(name) else { return }
        let recorder = collector.recorders[Int(id) % collector.recorders.count]
        recorder.lock.with {
            // Caches belong to no thread: any stream carries them.
            recorder.put(0, Wire.kindMemo, id, UInt64(operation), amount, Clock.now())
        }
    }
}
