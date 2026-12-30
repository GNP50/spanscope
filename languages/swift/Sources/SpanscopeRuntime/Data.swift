import SpanscopeFFI

/// What a call declares about its input and data. The macro `@Traced` writes these calls.
extension SpanscopeCall {
    /// How large the input is, to see how the time grows with it.
    public func size(_ size: Int) {
        guard isRecording else { return }
        event(Wire.kindSize, 0, UInt64(max(size, 0)))
    }

    /// The values by which calls are compared, to see whether a cache would help.
    public func arguments(_ values: [Any], show: Bool = false) {
        guard isRecording else { return }
        let start = Clock.now()
        // The arguments are a list, whatever their types are.
        var encoder = Encoder()
        var encoded: [UInt8]?
        do {
            try encoder.tag(Wire.tagList)
            encoder.count(values.count)
            for value in values {
                try encoder.any(value)
            }
            encoded = encoder.bytes
        } catch {}
        if let encoded {
            payload(Wire.kindProbeArguments, 0, encoded)
            if show {
                let text = values.map { String(reflecting: $0) }.joined(separator: ", ")
                payload(Wire.kindProbeText, 0, Array(text.prefix(1000).utf8))
            }
        } else {
            event(Wire.kindProbeArguments, 0, 0)
        }
        worked(since: start)
    }

    /// The result of the call, to compare with those of equal arguments.
    public func probeResult(_ value: Any) {
        guard isRecording else { return }
        let start = Clock.now()
        if let encoded = Encoder.encode(value) {
            payload(Wire.kindProbeResult, 0, encoded)
        }
        worked(since: start)
    }

    /// Data that the call reads, or with `exit` data that it has written or returned.
    public func flow(_ data: [(String, Any)], exit: Bool = false) {
        guard isRecording else { return }
        let start = Clock.now()
        for (position, datum) in data.enumerated() {
            guard let name = collector?.name(datum.0) else { continue }
            var head = Wire.kindFlow
            if exit {
                head |= Head.exit
            }
            if position < data.count - 1 {
                head |= Head.more
            }
            payload(head, name, encodeDatum(datum.1))
        }
        worked(since: start)
    }

    /// The state of objects, before the call and with `exit` after it.
    public func track(_ objects: [Any], exit: Bool = false) {
        guard isRecording else { return }
        let start = Clock.now()
        for object in objects {
            if let encoded = Encoder.encode(object, isTracking: true) {
                payload(Wire.kindTrack | (exit ? Head.exit : 0), 0, encoded)
            }
        }
        worked(since: start)
    }

    /// Says that reading data took this long, which is no work of the call.
    private func worked(since start: UInt64) {
        let spent = Clock.now() - start
        if spent > 0 {
            event(Wire.kindOverhead, 0, spent)
        }
    }

    func event(_ head: UInt32, _ site: UInt32, _ value: UInt64) {
        guard let stream else { return }
        stream.recorder.lock.with {
            stream.recorder.put(stream.id, head, site, id, value, Clock.now())
        }
    }

    private func payload(_ head: UInt32, _ site: UInt32, _ content: [UInt8]) {
        guard let stream else { return }
        stream.recorder.lock.with {
            stream.recorder.put(stream.id, head, site, id, payload: content)
        }
    }
}

/// `(type name, address, size, value)`. The address shows that two calls wrote to the same
/// place, whatever it contained.
private func encodeDatum(_ value: Any) -> [UInt8] {
    var encoder = Encoder()
    let type = Swift.type(of: value)
    do {
        try encoder.tag(Wire.tagList)
        encoder.count(4)
        try encoder.text(String(describing: type))
        if let region = region(of: value) {
            try encoder.address(region.start)
            try encoder.integer(Int64(region.size))
        } else {
            try encoder.tag(Wire.tagNull)
            try encoder.tag(Wire.tagNull)
        }
    } catch {
        return [UInt8(Wire.tagUnobservable)]
    }
    encoder.bytes.append(contentsOf: Encoder.encode(value) ?? [UInt8(Wire.tagUnobservable)])
    return encoder.bytes
}

/// Where the data of a value lies: the storage of an array, or an object. Other values have
/// no place of their own.
private func region(of value: Any) -> (start: UInt64, size: Int)? {
    if Swift.type(of: value) is AnyClass {
        let address = ObjectIdentifier(value as AnyObject).hashValue
        return (UInt64(UInt(bitPattern: address)), 1)
    }
    func array<E>(_ values: [E]) -> (start: UInt64, size: Int)? {
        values.withUnsafeBytes { bytes in
            // An empty array has no storage of its own.
            guard let base = bytes.baseAddress, !bytes.isEmpty else { return nil }
            return (UInt64(UInt(bitPattern: base)), bytes.count)
        }
    }
    if let values = value as? any ArrayValue {
        func open(_ values: some ArrayValue) -> (start: UInt64, size: Int)? {
            array(values.elements)
        }
        return open(values)
    }
    return nil
}

private protocol ArrayValue {
    associatedtype Element
    var elements: [Element] { get }
}

extension Array: ArrayValue {
    fileprivate var elements: [Element] { self }
}
