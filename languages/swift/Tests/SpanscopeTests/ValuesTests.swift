import Foundation
import Testing

@testable import SpanscopeRuntime

/// The examples that every package encodes, from conformance/values.json.
@Suite struct ValuesTests {
    private func hex(_ bytes: [UInt8]) -> String {
        bytes.map { String(format: "%02x", $0) }.joined()
    }

    private func bytes(_ hex: String) -> [UInt8] {
        stride(from: 0, to: hex.count, by: 2).map {
            let start = hex.index(hex.startIndex, offsetBy: $0)
            return UInt8(hex[start...hex.index(after: start)], radix: 16)!
        }
    }

    private struct NotExpressible: Error {}

    /// The Swift value of an example, where Swift has one of its own.
    private func value(_ example: [Any]) throws -> Any {
        switch example[0] as! String {
        case "null": return Optional<Int>.none as Any
        case "bool": return example[1] as! Bool
        case "integer":
            let text = example[1] as! String
            if let number = Int(text) { return number }
            if let number = UInt64(text) { return number }
            throw NotExpressible()
        case "float": return Double(bitPattern: UInt64(example[1] as! String, radix: 16)!)
        case "text": return example[1] as! String
        case "bytes": return bytes(example[1] as! String)
        case "list": return try (example[1] as! [[Any]]).map(value)
        case "set":
            let items = try (example[1] as! [[Any]]).map(value)
            if let numbers = items as? [Int] { return Set(numbers) }
            if let texts = items as? [String] { return Set(texts) }
            throw NotExpressible()
        case "map":
            var entries: [AnyHashable: Any] = [:]
            for pair in example[1] as! [[[Any]]] {
                entries[try value(pair[0]) as! AnyHashable] = try value(pair[1])
            }
            return entries
        default: throw NotExpressible()
        }
    }

    @Test func examplesOfEveryLanguage() throws {
        let file = URL(fileURLWithPath: #filePath)
            .appendingPathComponent("../../../../../conformance/values.json").standardized
        let examples =
            try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as! [[String: Any]]
        var checked = 0
        for example in examples {
            let described = example["value"] as! [Any]
            // `AnyHashable` keys are a detail of this test; a map of the program has one type.
            guard let found = try? value(described) else { continue }
            var encoded = Encoder.encode(found)
            if described[0] as! String == "map", let entries = found as? [AnyHashable: Any] {
                if let texts = entries as? [String: Int] {
                    encoded = Encoder.encode(texts)
                } else if let numbers = entries as? [Int: Any] {
                    encoded = Encoder.encode(numbers)
                }
            }
            #expect(encoded.map(hex) == example["bytes"] as? String, "\(described)")
            checked += 1
        }
        #expect(checked >= 45, "only \(checked) of \(examples.count) examples")
    }

    @Test func objectsBuffersAndWhatCannotBeRead() {
        struct Point {
            var x = 1.0
            var y = 2.0
        }
        #expect(
            Encoder.encode(Point()).map(hex)
                == "0b05000000506f696e740002000000010000007804000000000000f03f0100000079040000000000000040")
        #expect(
            Encoder.encode([1.0]).map(hex) == "0c0300000066363408000000000000000000f03f")
        #expect(Encoder.encode({ 1 }) == nil)
        #expect(Encoder.encode([{ 1 }]) == nil)
        #expect(Encoder.encode(AsyncStream<Int> { _ in }) == nil)
        #expect(Encoder.encode([1, 2].makeIterator()) == nil)
        final class Node { var next: Node? }
        let loop = Node()
        loop.next = loop
        #expect(Encoder.encode(loop) == nil)
        loop.next = nil
        enum Kind { case one, two }
        #expect(Encoder.encode(Kind.one) != Encoder.encode(Kind.two))
        #expect(Encoder.encode(Kind.one) == Encoder.encode(Kind.one))
        // A tuple, a list, and a set with the same content differ.
        #expect(Encoder.encode((1, 2)) != Encoder.encode([1, 2] as [Any]))
        #expect(Encoder.encode(Set([1])) != Encoder.encode([1] as [Any]))
    }
}
