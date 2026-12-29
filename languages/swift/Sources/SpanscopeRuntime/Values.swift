import Foundation

/// A type whose changes `track` follows and that `flow` knows by an identity. The macro
/// `@Tracked` writes it.
public protocol SpanscopeTracked {
    /// The name of the stored property that identifies an object, if there is one.
    static var spanscopeID: String? { get }
    /// Stored properties to leave out.
    static var spanscopeIgnored: [String] { get }
}

extension SpanscopeTracked {
    public static var spanscopeID: String? { nil }
    public static var spanscopeIgnored: [String] { [] }
}

// The engine refuses values nested deeper than 64.
private let maxDepth = 60
// Comparing larger values would cost more than it tells.
private let maxBytes = 256 << 20

/// Writes values in the form that every language shares, so that equal values have equal
/// bytes. It reads through `Mirror`, and consumes nothing.
struct Encoder {
    var bytes: [UInt8] = []
    private var depth = 0
    /// Also gives objects without a declared identity one: their address.
    var isTracking = false

    /// Ends the reading at any depth.
    struct Unobservable: Error {}

    /// The bytes of a value, or `nil` when a part of it cannot be read.
    static func encode(_ value: Any, isTracking: Bool = false) -> [UInt8]? {
        var encoder = Encoder()
        encoder.isTracking = isTracking
        do {
            try encoder.any(value)
            return encoder.bytes
        } catch {
            return nil
        }
    }

    mutating func tag(_ tag: UInt32) throws {
        if bytes.count > maxBytes {
            throw Unobservable()
        }
        bytes.append(UInt8(tag))
    }

    mutating func count(_ count: Int) {
        append(UInt32(truncatingIfNeeded: count))
    }

    private mutating func append<T: FixedWidthInteger>(_ number: T) {
        withUnsafeBytes(of: number.littleEndian) { bytes.append(contentsOf: $0) }
    }

    /// A length and text without a type, as in names.
    mutating func raw(_ text: String) throws {
        let utf8 = text.utf8
        if utf8.count > maxBytes {
            throw Unobservable()
        }
        count(utf8.count)
        bytes.append(contentsOf: utf8)
    }

    mutating func text(_ value: String) throws {
        try tag(Wire.tagText)
        try raw(value)
    }

    mutating func address(_ address: UInt64) throws {
        try tag(Wire.tagAddress)
        append(address)
    }

    mutating func float(_ value: Double) throws {
        try tag(Wire.tagFloat)
        append(value.isNaN ? 0x7ff8_0000_0000_0000 : value.bitPattern)
    }

    mutating func integer(_ value: Int64) throws {
        let magnitude = value.magnitude
        let length = (64 - magnitude.leadingZeroBitCount) / 8 + 1
        try tag(Wire.tagInteger)
        count(length)
        for at in 0..<length {
            bytes.append(UInt8(truncatingIfNeeded: value >> min(8 * at, 63)))
        }
    }

    private mutating func unsigned(_ value: UInt64) throws {
        if value <= UInt64(Int64.max) {
            return try integer(Int64(value))
        }
        try tag(Wire.tagInteger)
        count(9)
        append(value)
        bytes.append(0)
    }

    private mutating func object(_ name: String, fields: Int) throws {
        try tag(Wire.tagObject)
        try raw(name)
        try tag(Wire.tagNull)
        count(fields)
    }

    private mutating func nested<T>(_ body: (inout Encoder) throws -> T) throws -> T {
        // Also ends at an object that contains itself.
        if depth >= maxDepth {
            throw Unobservable()
        }
        depth += 1
        defer { depth -= 1 }
        return try body(&self)
    }

    mutating func any(_ value: Any) throws {
        // The exact types first: a cast of a collection would convert its elements.
        let type = Swift.type(of: value)
        if type == Int.self { return try integer(Int64(value as! Int)) }
        if type == String.self { return try text(value as! String) }
        if type == Double.self { return try float(value as! Double) }
        if type == Bool.self { return try tag(value as! Bool ? Wire.tagTrue : Wire.tagFalse) }
        if type == [UInt8].self { return try raw(bytes: value as! [UInt8]) }
        if type == Data.self { return try raw(bytes: value as! Data) }
        if type == [Int].self { return try buffer("i64", value as! [Int]) }
        if type == [Double].self { return try buffer("f64", value as! [Double]) }
        if type == [Float].self { return try buffer("f32", value as! [Float]) }
        if type == [Int64].self { return try buffer("i64", value as! [Int64]) }
        if type == [Int32].self { return try buffer("i32", value as! [Int32]) }
        if type == [Int16].self { return try buffer("i16", value as! [Int16]) }
        if type == [Int8].self { return try buffer("i8", value as! [Int8]) }
        if type == [UInt64].self { return try buffer("u64", value as! [UInt64]) }
        if type == [UInt32].self { return try buffer("u32", value as! [UInt32]) }
        if type == [UInt16].self { return try buffer("u16", value as! [UInt16]) }
        switch value {
        case let number as any FixedWidthInteger:
            if let small = Int64(exactly: number) {
                return try integer(small)
            }
            if let large = UInt64(exactly: number) {
                return try unsigned(large)
            }
            // Wider than 64 bits.
            throw Unobservable()
        case let number as Float:
            return try float(Double(number))
        case let text as Substring:
            return try self.text(String(text))
        case let character as Character:
            return try self.text(String(character))
        case is any Actor, is any AsyncSequence, is any IteratorProtocol:
            // Reading an actor is not safe, and reading the others would consume them.
            throw Unobservable()
        case let date as Date:
            try object("Date", fields: 1)
            try raw("value")
            return try float(date.timeIntervalSinceReferenceDate)
        default:
            try reflected(value, type: type)
        }
    }

    private mutating func raw<C: Collection<UInt8>>(bytes content: C) throws {
        try tag(Wire.tagBytes)
        if content.count > maxBytes {
            throw Unobservable()
        }
        count(content.count)
        bytes.append(contentsOf: content)
    }

    /// The memory as it is. NaN and -0.0 are compared by their bits as well.
    private mutating func buffer<T: BitwiseCopyable>(_ name: String, _ values: [T]) throws {
        if values.isEmpty {
            try tag(Wire.tagList)
            return count(0)
        }
        let size = values.count * MemoryLayout<T>.stride
        if size > maxBytes {
            throw Unobservable()
        }
        try tag(Wire.tagBuffer)
        try raw(name)
        count(size)
        values.withUnsafeBytes { bytes.append(contentsOf: $0) }
    }

    private mutating func list(_ tagged: UInt32, _ children: Mirror.Children) throws {
        try tag(tagged)
        count(children.count)
        try nested { encoder in
            for child in children {
                try encoder.any(child.value)
            }
        }
    }

    private mutating func reflected(_ value: Any, type: Any.Type) throws {
        let mirror = Mirror(reflecting: value)
        switch mirror.displayStyle {
        case .optional:
            if let some = mirror.children.first {
                try nested { try $0.any(some.value) }
            } else {
                try tag(Wire.tagNull)
            }
        case .collection:
            try list(Wire.tagList, mirror.children)
        case .tuple:
            try list(Wire.tagTuple, mirror.children)
        case .set, .dictionary:
            try unordered(mirror, isMap: mirror.displayStyle == .dictionary)
        case .enum:
            if let payload = mirror.children.first {
                try object(String(describing: type), fields: 1)
                try raw(payload.label ?? "value")
                try nested { try $0.any(payload.value) }
            } else {
                // Which case it is stands in its memory. No method of the program is called.
                try object(String(describing: type), fields: 1)
                try raw("case")
                try raw(bytes: memory(of: value))
            }
        case .struct, .class:
            try fields(value, mirror: mirror, type: type)
        default:
            // A function, a pointer, or a type: nobody knows what it leads to.
            throw Unobservable()
        }
    }

    private mutating func unordered(_ mirror: Mirror, isMap: Bool) throws {
        try tag(isMap ? Wire.tagMap : Wire.tagSet)
        count(mirror.children.count)
        var entries: [[UInt8]] = []
        entries.reserveCapacity(mirror.children.count)
        try nested { encoder in
            for child in mirror.children {
                var entry = Encoder()
                entry.depth = encoder.depth
                entry.isTracking = encoder.isTracking
                if isMap {
                    let pair = Mirror(reflecting: child.value).children.map(\.value)
                    try entry.any(pair[0])
                    try entry.any(pair[1])
                } else {
                    try entry.any(child.value)
                }
                entries.append(entry.bytes)
            }
        }
        // Keys differ, and none is the beginning of another: whole entries have their order.
        entries.sort { $0.lexicographicallyPrecedes($1) }
        for entry in entries {
            bytes.append(contentsOf: entry)
        }
    }

    private mutating func fields(_ value: Any, mirror: Mirror, type: Any.Type) throws {
        var children = Array(mirror.children)
        var above = mirror.superclassMirror
        while let found = above {
            children.insert(contentsOf: found.children, at: 0)
            above = found.superclassMirror
        }
        let tracked = type as? any SpanscopeTracked.Type
        var identity: Any?
        if let tracked {
            if let name = tracked.spanscopeID {
                identity = children.first { $0.label == name }?.value
            }
            let ignored = tracked.spanscopeIgnored
            children.removeAll { $0.label.map(ignored.contains) ?? false }
        }
        try tag(Wire.tagObject)
        try raw(String(describing: type))
        if let identity {
            try nested { try $0.any(identity) }
        } else if isTracking && mirror.displayStyle == .class {
            try integer(Int64(bitPattern: UInt64(UInt(bitPattern: ObjectIdentifier(value as AnyObject).hashValue))))
        } else {
            try tag(Wire.tagNull)
        }
        count(children.count)
        try nested { encoder in
            for child in children {
                try encoder.raw(child.label ?? "")
                try encoder.any(child.value)
            }
        }
    }
}

private func memory(of value: Any) -> [UInt8] {
    func read<T>(_ value: T) -> [UInt8] {
        withUnsafeBytes(of: value) { Array($0) }
    }
    return read(value)
}
