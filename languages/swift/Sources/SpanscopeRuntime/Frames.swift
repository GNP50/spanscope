import Foundation

#if canImport(Darwin)
import Darwin
#elseif canImport(Glibc)
import Glibc
#elseif canImport(Musl)
import Musl
#endif

/// Which task runs, or 0 outside of any task.
@inline(__always) func currentTask() -> Int {
    // The value of an `UnsafeCurrentTask` is the address of the task. Hashing it, which is
    // the public way to compare tasks outside of the closure, costs as much as the rest.
    withUnsafeCurrentTask { $0.map { unsafeBitCast($0, to: Int.self) } ?? 0 }
}

/// Work that a call started elsewhere.
///
/// Unchecked: the two recorders are written by the only one who ends the work, before the
/// caller can learn of the end, under the lock of the recorder of the caller.
final class Fork: @unchecked Sendable {
    let id: UInt64
    let parent: UInt64
    let spawned: (recorder: Recorder, generation: UInt64)
    var ended: (recorder: Recorder, generation: UInt64)?

    /// The caller holds the lock of the recorder of `stream`.
    init(parent: UInt64, stream: Stream) {
        let recorder = stream.recorder
        id = recorder.newID()
        self.parent = parent
        recorder.put(stream.id, Wire.kindSpawn, 0, id, parent, Clock.now())
        spawned = (recorder, recorder.generation)
    }
}

extension Fork {
    /// Lets the engine forget the fork, after it has learnt everything about it.
    func release(on stream: Stream, joined: Bool = false) {
        let recorder = stream.recorder
        if let ended, ended.recorder !== recorder {
            ended.recorder.submitted(ended.generation)
        }
        if spawned.recorder !== recorder {
            spawned.recorder.submitted(spawned.generation)
        }
        recorder.lock.lock()
        let now = Clock.now()
        if joined {
            recorder.put(stream.id, Wire.kindJoin, 0, id, parent, now)
        }
        recorder.put(stream.id, Wire.kindRelease, 0, id, 0, now)
        recorder.lock.unlock()
    }
}

/// Work of a fork that runs on a stream of its own.
struct Attached: Sendable {
    let fork: Fork
    let attachment: UInt64
    let stream: Stream
    /// The call to tell that the work has ended.
    let caller: AsyncFrame?

    init(fork: Fork, caller: AsyncFrame?, collector: Collector) {
        self.fork = fork
        self.caller = caller
        stream = collector.takeStream()
        let recorder = stream.recorder
        if recorder !== fork.spawned.recorder {
            // The engine must know the start of the work before the work.
            fork.spawned.recorder.submitted(fork.spawned.generation)
        }
        recorder.lock.lock()
        attachment = recorder.newID()
        recorder.put(stream.id, Wire.kindAttach, 0, attachment, fork.id, Clock.now())
        recorder.lock.unlock()
    }

    /// Ends the work. The caller learns of it afterwards.
    func detach(_ collector: Collector) {
        let recorder = stream.recorder
        recorder.lock.lock()
        recorder.put(stream.id, Wire.kindDetach | Head.last, 0, attachment, 0, Clock.now())
        let end = (recorder, recorder.generation)
        recorder.lock.unlock()
        fork.ended = end
        if let caller, !caller.adopt(finished: self) {
            // Nobody will wait for it any more.
            fork.release(on: stream)
        }
        collector.release(stream)
    }
}

/// An open synchronous call of a thread, or the work of another call that it runs.
struct Frame {
    var id: UInt64
    var stream: Stream
    var task: Int
    var isRoot = false
    /// Ends with this frame.
    var attached: Attached?
}

/// An open asynchronous call. Tasks that it starts find it in their context.
///
/// Unchecked: what changes is guarded by the lock of the recorder of its stream.
final class AsyncFrame: @unchecked Sendable {
    let id: UInt64
    let stream: Stream
    let task: Int
    let isRoot: Bool
    let attached: Attached?
    /// Whether the stream is given back with the call.
    let ownsStream: Bool
    private var hasEnded = false
    private var finished: [Attached] = []

    init(id: UInt64, stream: Stream, task: Int, isRoot: Bool = false, attached: Attached? = nil,
        ownsStream: Bool = false)
    {
        self.id = id
        self.stream = stream
        self.task = task
        self.isRoot = isRoot
        self.attached = attached
        self.ownsStream = ownsStream
    }

    /// Whether the call is open. The caller holds the lock of the stream.
    var isOpen: Bool { !hasEnded }

    /// Remembers work that has ended, for `join`. False if this call has ended itself.
    func adopt(finished work: Attached) -> Bool {
        stream.recorder.lock.with {
            if hasEnded {
                return false
            }
            finished.append(work)
            return true
        }
    }

    func takeFinished() -> [Attached] {
        stream.recorder.lock.with {
            defer { finished = [] }
            return finished
        }
    }

    /// Marks the call as ended, once, and returns the work that nobody has joined. The
    /// caller holds the lock of the stream.
    func close() -> [Attached]? {
        if hasEnded {
            return nil
        }
        hasEnded = true
        defer { finished = [] }
        return finished
    }
}

enum Context {
    @TaskLocal static var current: AsyncFrame?
}

/// What one thread has open.
final class ThreadState {
    // Only this thread reads these, so the checks of exclusive access would cost for nothing.
    @exclusivity(unchecked) var stack: [Frame] = []
    /// The stream of the calls that have no caller.
    private var own: Stream?
    /// Places by the address of their name, which is a constant of the program.
    @exclusivity(unchecked) var sites = [(address: UInt, id: UInt32)](repeating: (0, 0), count: 256)

    private static let key: pthread_key_t = {
        var key = pthread_key_t()
        pthread_key_create(&key) { pointer in
            #if canImport(Darwin)
            let raw = pointer
            #else
            guard let raw = pointer else { return }
            #endif
            let state = Unmanaged<ThreadState>.fromOpaque(raw).takeRetainedValue()
            if let own = state.own {
                Collector.shared?.release(own)
            }
        }
        return key
    }()

    static var current: ThreadState {
        if let found = pthread_getspecific(key) {
            return Unmanaged<ThreadState>.fromOpaque(found).takeUnretainedValue()
        }
        let state = ThreadState()
        pthread_setspecific(key, Unmanaged.passRetained(state).toOpaque())
        return state
    }

    func ownStream(_ collector: Collector) -> Stream {
        if let own {
            return own
        }
        let stream = collector.takeStream(isMain: Thread.isMainThread)
        own = stream
        return stream
    }
}

/// Where a new call belongs.
struct Place {
    var parent: UInt64
    var stream: Stream
    /// Set when the call is the first one of a task that its caller has started.
    var attached: Attached?
}

/// Finds the caller of a call that starts now. `nil` when it has none.
@inline(__always)
func callerPlace(_ thread: ThreadState, _ task: Int, _ collector: Collector) -> Place? {
    // A synchronous call of this task on this thread is innermost: it cannot be suspended.
    if let top = thread.stack.last, top.task == task {
        return Place(parent: top.id, stream: top.stream)
    }
    guard let frame = Context.current else { return nil }
    let recorder = frame.stream.recorder
    recorder.lock.lock()
    if !frame.isOpen {
        // Work that outlives its caller is on its own.
        recorder.lock.unlock()
        return nil
    }
    if frame.task == task {
        recorder.lock.unlock()
        return Place(parent: frame.id, stream: frame.stream)
    }
    let fork = Fork(parent: frame.id, stream: frame.stream)
    recorder.lock.unlock()
    let attached = Attached(fork: fork, caller: frame, collector: collector)
    return Place(parent: frame.id, stream: attached.stream, attached: attached)
}
