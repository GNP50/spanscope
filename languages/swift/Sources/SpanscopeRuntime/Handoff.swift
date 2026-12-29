/// Connects work that runs elsewhere with the call that asked for it. Tasks find their
/// caller by themselves; use this with threads, queues, and pools of workers.
///
///     let handoff = Spanscope.propagate()       // the caller
///     queue.async {
///         handoff.run { work() }                // the worker
///         done.signal()
///     }
///     done.wait()
///     handoff.join()                            // the caller has waited
///
/// A handoff is for one piece of work.
///
/// Unchecked: what changes is guarded by `lock`.
public final class Handoff: @unchecked Sendable {
    private let lock = Lock()
    private let fork: Fork?
    private let caller: Stream?
    private let collector: Collector?
    private var isReleased = false

    init() {
        guard let collector = Collector.shared, let call = innermostCall() else {
            fork = nil
            caller = nil
            self.collector = nil
            return
        }
        self.collector = collector
        caller = call.stream
        fork = call.stream.recorder.lock.with { Fork(parent: call.id, stream: call.stream) }
    }

    /// Runs work as part of the call.
    public func run<T, E: Error>(_ work: () throws(E) -> T) throws(E) -> T {
        guard let fork, let collector else { return try work() }
        let attached = Attached(fork: fork, caller: nil, collector: collector)
        let thread = ThreadState.current
        thread.stack.append(Frame(id: fork.parent, stream: attached.stream, task: currentTask()))
        let depth = thread.stack.count
        defer {
            thread.stack.removeSubrange((depth - 1)...)
            attached.detach(collector)
        }
        return try work()
    }

    /// Runs asynchronous work as part of the call.
    public nonisolated(nonsending) func run<T, E: Error>(
        _ work: nonisolated(nonsending) () async throws(E) -> T
    ) async throws(E) -> T {
        guard let fork, let collector else { return try await work() }
        let attached = Attached(fork: fork, caller: nil, collector: collector)
        let frame = AsyncFrame(id: fork.parent, stream: attached.stream, task: currentTask())
        let result: Result<T, E> = await Context.$current.withValue(frame) {
            do throws(E) {
                return .success(try await work())
            } catch {
                return .failure(error)
            }
        }
        let recorder = frame.stream.recorder
        let left = recorder.lock.with { frame.close() } ?? []
        for child in left {
            child.fork.release(on: frame.stream)
        }
        attached.detach(collector)
        return try result.get()
    }

    /// Declares that the call has waited for the end of the work.
    public func join() {
        release(joined: true)
    }

    private func release(joined: Bool) {
        lock.lock()
        defer { lock.unlock() }
        guard let fork, let caller, !isReleased else { return }
        isReleased = true
        fork.release(on: caller, joined: joined)
    }

    deinit {
        release(joined: false)
    }
}
