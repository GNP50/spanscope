/// One call, from its begin to its end. The macro `@Traced` and `withSpan` make these;
/// programs have no need to.
public struct SpanscopeCall: Sendable {
    let id: UInt64
    let stream: Stream?
    // Lives as long as the process.
    unowned(unsafe) let collector: Collector?
    /// Set for an asynchronous call.
    let frame: AsyncFrame?

    static let off = SpanscopeCall(id: 0, stream: nil, collector: nil, frame: nil)

    /// False when nothing is recorded. Then nothing needs to be read.
    public var isRecording: Bool { collector != nil }

    /// Ends the call normally.
    public func end() {
        finish(0)
    }

    /// Ends a call that threw an error.
    public func fail() {
        finish(Head.cancelled)
    }

    private func finish(_ flags: UInt32) {
        guard let collector, let stream else { return }
        let at = Clock.now()
        let recorder = stream.recorder
        if let frame {
            recorder.lock.lock()
            guard let left = frame.close() else {
                recorder.lock.unlock()
                return
            }
            if frame.isRoot {
                processor(stream)
            }
            recorder.put(stream.id, Wire.kindEnd | flags, 0, id, 0, at)
            recorder.lock.unlock()
            for work in left {
                work.fork.release(on: stream)
            }
            if let attached = frame.attached {
                attached.detach(collector)
            } else if frame.ownsStream {
                collector.release(stream)
            }
            return
        }
        let thread = ThreadState.current
        let ending: Frame
        if thread.stack.last?.id == id {
            ending = thread.stack.removeLast()
        } else if let position = thread.stack.lastIndex(where: { $0.id == id }) {
            ending = thread.stack.remove(at: position)
        } else {
            return
        }
        recorder.lock.lock()
        if ending.isRoot {
            processor(stream)
        }
        recorder.put(stream.id, Wire.kindEnd | flags, 0, id, 0, at)
        recorder.lock.unlock()
        ending.attached?.detach(collector)
    }

    /// The processor time of the process. The caller holds the lock.
    private func processor(_ stream: Stream) {
        if let used = Clock.processor() {
            stream.recorder.put(stream.id, Wire.kindProcessor, 0, 0, used, Clock.now())
        }
    }

    /// Runs the body of a `rethrows` function, which may only throw what its parameter threw.
    public func rethrowing<T>(_ body: () throws -> T, failed: () -> Void) rethrows -> T {
        do {
            return try body()
        } catch {
            failed()
            fail()
            throw error
        }
    }

    /// The same for an asynchronous `rethrows` function.
    public nonisolated(nonsending) func rethrowing<T>(
        _ body: nonisolated(nonsending) () async throws -> T, failed: () -> Void
    ) async rethrows -> T {
        do {
            guard let frame else { return try await body() }
            return try await Context.$current.withValue(frame) { try await body() }
        } catch {
            failed()
            fail()
            throw error
        }
    }

    /// Runs the body of an asynchronous call, whose tasks then find it in their context.
    public nonisolated(nonsending) func run<T, E: Error>(
        _ body: nonisolated(nonsending) () async throws(E) -> T
    ) async throws(E) -> T {
        guard let frame else { return try await body() }
        // `withValue` cannot say which errors it throws.
        let result: Result<T, E> = await Context.$current.withValue(frame) {
            do throws(E) {
                return .success(try await body())
            } catch {
                return .failure(error)
            }
        }
        return try result.get()
    }
}

/// The number of a place, from a small table of each thread and then from the collector.
@inline(__always)
private func siteID(
    _ name: StaticString, file: StaticString, line: UInt, tags: [String], thread: ThreadState,
    collector: Collector
) -> UInt32? {
    guard name.hasPointerRepresentation else {
        return collector.site(
            name.description, file: file.description, line: UInt32(clamping: line), tags: tags)
    }
    let address = UInt(bitPattern: name.utf8Start)
    let slot = Int((address ^ address >> 8) & 255)
    let found = thread.sites[slot]
    if found.address == address {
        return found.id
    }
    let id = collector.site(
        name.description, file: file.description, line: UInt32(clamping: line), tags: tags)
    if let id {
        thread.sites[slot] = (address, id)
    }
    return id
}

@inline(__always)
func beginCall(
    _ name: StaticString, file: StaticString, line: UInt, root: Bool, tags: [String],
    collector: Collector
) -> SpanscopeCall {
    let thread = ThreadState.current
    guard
        let site = siteID(
            name, file: file, line: line, tags: tags, thread: thread, collector: collector)
    else { return .off }
    let task = currentTask()
    let place =
        callerPlace(thread, task, collector)
        ?? Place(parent: 0, stream: thread.ownStream(collector))
    let stream = place.stream
    let recorder = stream.recorder
    recorder.lock.lock()
    let id = recorder.newID()
    var head = Wire.kindStart
    if root {
        head |= Head.root
        if let used = Clock.processor() {
            recorder.put(stream.id, Wire.kindProcessor, 0, 0, used, Clock.now())
        }
    }
    thread.stack.append(
        Frame(id: id, stream: stream, task: task, isRoot: root, attached: place.attached))
    recorder.put(stream.id, head, site, id, place.parent, Clock.now())
    recorder.lock.unlock()
    return SpanscopeCall(id: id, stream: stream, collector: collector, frame: nil)
}

/// Begins a synchronous call. End it on the same thread, without an `await` in between.
public func spanscopeBegin(
    _ name: StaticString, file: StaticString = #filePath, line: UInt = #line, root: Bool = false,
    tags: [String] = []
) -> SpanscopeCall {
    guard let collector = Collector.shared else { return .off }
    return beginCall(
        name, file: file, line: line, root: root, tags: tags, collector: collector)
}

/// Begins an asynchronous call. Run its body with `run`.
public func spanscopeBeginAsync(
    _ name: StaticString, file: StaticString = #filePath, line: UInt = #line, root: Bool = false,
    tags: [String] = []
) -> SpanscopeCall {
    guard let collector = Collector.shared else { return .off }
    let thread = ThreadState.current
    guard
        let site = siteID(
            name, file: file, line: line, tags: tags, thread: thread, collector: collector)
    else { return .off }
    let task = currentTask()
    let caller = callerPlace(thread, task, collector)
    let place = caller ?? Place(parent: 0, stream: collector.takeStream())
    let stream = place.stream
    let recorder = stream.recorder
    recorder.lock.lock()
    let id = recorder.newID()
    var head = Wire.kindStart | Head.detached
    if root {
        head |= Head.root
        if let used = Clock.processor() {
            recorder.put(stream.id, Wire.kindProcessor, 0, 0, used, Clock.now())
        }
    }
    recorder.put(stream.id, head, site, id, place.parent, Clock.now())
    recorder.lock.unlock()
    let frame = AsyncFrame(
        id: id, stream: stream, task: task, isRoot: root, attached: place.attached,
        ownsStream: caller == nil)
    return SpanscopeCall(id: id, stream: stream, collector: collector, frame: frame)
}

/// The innermost open call of the code that runs now.
func innermostCall() -> (id: UInt64, stream: Stream)? {
    let thread = ThreadState.current
    if let top = thread.stack.last, top.task == currentTask(), top.id != 0 {
        return (top.id, top.stream)
    }
    if let frame = Context.current, frame.stream.recorder.lock.with({ frame.isOpen }) {
        return (frame.id, frame.stream)
    }
    return nil
}
