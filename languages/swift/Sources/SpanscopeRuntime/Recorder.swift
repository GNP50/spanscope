import SpanscopeFFI

/// One ordered sequence of events: what one thread, or one task, does.
struct Stream: Sendable {
    // Recorders live as long as the process.
    unowned(unsafe) let recorder: Recorder
    let id: UInt64
}

private let blockSize = 64 << 10
private let recordSize = Int(Wire.recordSize)
// Of the number of a call, the upper bits name the recorder.
private let recorderShift: UInt64 = 40

/// The flags as they are in the head of a record, above the kind.
enum Head {
    static let root = Wire.flagRoot << 8
    static let cancelled = Wire.flagCancelled << 8
    static let payload = Wire.flagPayload << 8
    static let detached = (Wire.flagAsync | Wire.flagDetached) << 8
    static let last = Wire.flagLast << 8
    static let exit = Wire.flagExit << 8
    static let more = Wire.flagMore << 8
}

/// A block of events that several streams share. All events of a stream go to the same
/// recorder, which keeps them in order, whichever thread its task runs on.
///
/// Unchecked: everything that changes is guarded by `lock`, and the methods whose names
/// say nothing else expect the caller to hold it.
final class Recorder: @unchecked Sendable {
    let lock = Lock()
    @exclusivity(unchecked) private var block: UnsafeMutableRawPointer
    @exclusivity(unchecked) private var capacity = blockSize
    @exclusivity(unchecked) private(set) var at = 0
    // The stream of the last record, 0 at the start of a block.
    @exclusivity(unchecked) private var current: UInt64 = 0
    // How many blocks were handed over.
    @exclusivity(unchecked) private(set) var generation: UInt64 = 0
    @exclusivity(unchecked) private var lastID: UInt64
    private let name: String?
    private var track: UInt32?
    // Keeps the block instead of handing it over, to measure what tracing costs.
    let isApart: Bool

    init(number: Int, name: String? = nil, isApart: Bool = false) {
        block = .allocate(byteCount: blockSize, alignment: 8)
        lastID = UInt64(number + 1) << recorderShift
        self.name = name
        self.isApart = isApart
    }

    deinit { block.deallocate() }

    func newID() -> UInt64 {
        lastID += 1
        return lastID
    }

    /// The same, for a caller without the lock.
    func nextID() -> UInt64 { lock.with { newID() } }

    @inline(__always)
    private func write(_ head: UInt32, _ site: UInt32, _ call: UInt64, _ value: UInt64, _ when: UInt64) {
        block.storeBytes(of: UInt64(head) | UInt64(site) << 32, toByteOffset: at, as: UInt64.self)
        block.storeBytes(of: call, toByteOffset: at + 8, as: UInt64.self)
        block.storeBytes(of: value, toByteOffset: at + 16, as: UInt64.self)
        block.storeBytes(of: when, toByteOffset: at + 24, as: UInt64.self)
        at += recordSize
    }

    /// Appends one event of a stream.
    @inline(__always)
    func put(_ stream: UInt64, _ head: UInt32, _ site: UInt32, _ call: UInt64, _ value: UInt64, _ when: UInt64) {
        // Room for the record that names the stream as well.
        if at + 2 * recordSize > capacity {
            makeRoom(stream, call)
        }
        if current != stream {
            write(Wire.kindStream, 0, stream, 0, when)
            current = stream
        }
        write(head, site, call, value, when)
    }

    private func makeRoom(_ stream: UInt64, _ call: UInt64) {
        let start = Clock.now()
        submit()
        // Handing over is no work of the function that filled the block.
        let spent = Clock.now() - start
        if spent > 0 && call != 0 {
            write(Wire.kindStream, 0, stream, 0, start)
            current = stream
            write(Wire.kindOverhead, 0, call, spent, Clock.now())
        }
    }

    /// Appends an event with text or a value, filled up to whole records.
    func put(_ stream: UInt64, _ head: UInt32, _ site: UInt32, _ call: UInt64, payload: [UInt8]) {
        let size = 2 * recordSize + (payload.count + recordSize - 1) / recordSize * recordSize
        if at + size > capacity {
            makeRoom(stream, call)
        }
        if at + size > capacity {
            // Larger than a block: one of its own.
            submit()
            let usual = block
            block = .allocate(byteCount: size, alignment: 8)
            capacity = size
            fill(stream, head, site, call, payload)
            submit()
            block.deallocate()
            block = usual
            capacity = blockSize
        } else {
            fill(stream, head, site, call, payload)
        }
    }

    private func fill(_ stream: UInt64, _ head: UInt32, _ site: UInt32, _ call: UInt64, _ payload: [UInt8]) {
        put(stream, head | Head.payload, site, call, UInt64(payload.count), Clock.now())
        payload.withUnsafeBytes { bytes in
            if let start = bytes.baseAddress {
                (block + at).copyMemory(from: start, byteCount: bytes.count)
            }
        }
        at += payload.count
        while at % recordSize != 0 {
            block.storeBytes(of: 0, toByteOffset: at, as: UInt8.self)
            at += 1
        }
    }

    func submit() {
        let count = at
        at = 0
        current = 0
        generation += 1
        if isApart || count == 0 {
            return
        }
        do {
            if track == nil {
                track = try trackOpen(name: name)
            }
            try submitAt(track: track!, address: UInt64(UInt(bitPattern: block)), len: UInt64(count))
        } catch {
            lose(events: UInt64(count / recordSize))
        }
    }

    /// Makes sure that the engine has everything up to `generation`. Takes the lock.
    func submitted(_ generation: UInt64) {
        lock.with {
            if self.generation == generation {
                submit()
            }
        }
    }

    /// Calls `body` for the kind and the time of every record in the block.
    func scan(_ body: (UInt8, UInt64) -> Void) {
        for offset in stride(from: 0, to: at, by: recordSize) {
            body(
                block.load(fromByteOffset: offset, as: UInt8.self),
                block.load(fromByteOffset: offset + 24, as: UInt64.self))
        }
    }

    func clear() {
        at = 0
        current = 0
    }
}
