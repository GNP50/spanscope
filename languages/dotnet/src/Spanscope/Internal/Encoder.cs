using System;
using System.Buffers.Binary;
using System.Collections;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Numerics;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

namespace GNP50.Spanscope.Internal;

/// <summary>
/// Writes values in the form that every language shares, so that equal values have equal
/// bytes. It reads fields and walks collections, and runs no method of the program's types.
/// </summary>
internal sealed class Encoder
{
    /// <summary>The engine refuses values nested deeper than 64.</summary>
    private const int MaxDepth = 60;

    /// <summary>Comparing larger values would cost more than it tells.</summary>
    private const int MaxBytes = 256 << 20;

    private sealed class Unobservable : Exception;

    private static readonly ConditionalWeakTable<object, object> Addresses = new();
    private static long _addresses;

    private byte[] _bytes = new byte[256];
    private int _length;
    private int _depth;

    /// <summary>Also gives objects without a declared identity one.</summary>
    private readonly bool _isTracking;

    private Encoder(bool isTracking) => _isTracking = isTracking;

    public ReadOnlySpan<byte> Bytes => _bytes.AsSpan(0, _length);

    /// <summary>The bytes of a value, or null when a part of it cannot be read.</summary>
    public static Encoder? Encode(object? value, bool isTracking = false)
    {
        var encoder = new Encoder(isTracking);
        return encoder.TryValue(value) ? encoder : null;
    }

    /// <summary>The bytes of the arguments of a call, which form a tuple.</summary>
    public static Encoder? Arguments(object?[] values)
    {
        var encoder = new Encoder(false);
        encoder.Tag(Wire.TagTuple);
        encoder.Count(values.Length);
        foreach (object? value in values)
        {
            if (!encoder.TryValue(value))
            {
                return null;
            }
        }
        return encoder;
    }

    private bool TryValue(object? value)
    {
        try
        {
            Value(value);
            return true;
        }
        catch (Exception error) when (error is Unobservable or InvalidOperationException
            or NotSupportedException or ArgumentException)
        {
            // Changed while it was read, or not readable.
            return false;
        }
    }

    /// <summary>
    /// Name of the type, address, size, and value. The address shows that two calls wrote to
    /// the same place, whatever it contained.
    /// </summary>
    public static Encoder Datum(object? value)
    {
        var encoder = new Encoder(false);
        encoder.Tag(Wire.TagList);
        encoder.Count(4);
        encoder.Text(value == null ? "null" : TypeName(value.GetType()));
        if (value == null || IsImmutable(value) || Shape.Of(value.GetType()).Identity != null)
        {
            encoder.Tag(Wire.TagNull);
            encoder.Tag(Wire.TagNull);
        }
        else
        {
            encoder.Tag(Wire.TagAddress);
            encoder.Eight(Address(value) << 4);
            encoder.Integer(1L);
        }
        int start = encoder._length;
        if (!encoder.TryValue(value))
        {
            encoder._length = start;
            encoder.Tag(Wire.TagUnobservable);
        }
        return encoder;
    }

    /// <summary>A number that stands for where an object is; the collector may move it.</summary>
    private static long Address(object value) =>
        (long)Addresses.GetValue(value, static _ => Interlocked.Increment(ref _addresses));

    private static bool IsImmutable(object value) =>
        value is string or Enum or decimal or DateTime or DateTimeOffset or TimeSpan or Guid or Uri
        || value.GetType().IsPrimitive;

    public static string TypeName(Type type)
    {
        if (!type.IsGenericType)
        {
            return type.FullName?.Replace('+', '.') ?? type.Name;
        }
        string name = (type.GetGenericTypeDefinition().FullName ?? type.Name).Replace('+', '.');
        int tick = name.IndexOf('`');
        return $"{(tick < 0 ? name : name[..tick])}<{string.Join(", ", type.GetGenericArguments().Select(TypeName))}>";
    }

    private void Room(int count)
    {
        if (_length + (long)count > MaxBytes)
        {
            throw new Unobservable();
        }
        if (_length + count > _bytes.Length)
        {
            Array.Resize(ref _bytes, Math.Max(2 * _bytes.Length, _length + count));
        }
    }

    private void Tag(int tag)
    {
        Room(1);
        _bytes[_length++] = (byte)tag;
    }

    private void Count(int count)
    {
        Room(4);
        BinaryPrimitives.WriteInt32LittleEndian(_bytes.AsSpan(_length), count);
        _length += 4;
    }

    private void Eight(long value)
    {
        Room(8);
        BinaryPrimitives.WriteInt64LittleEndian(_bytes.AsSpan(_length), value);
        _length += 8;
    }

    private void Append(ReadOnlySpan<byte> content)
    {
        Room(content.Length);
        content.CopyTo(_bytes.AsSpan(_length));
        _length += content.Length;
    }

    /// <summary>A length and text without a type, as in names.</summary>
    private void Raw(string text)
    {
        int size = Encoding.UTF8.GetByteCount(text);
        Count(size);
        Room(size);
        Encoding.UTF8.GetBytes(text, _bytes.AsSpan(_length));
        _length += size;
    }

    private void Text(string text)
    {
        for (int at = 0; at < text.Length; at++)
        {
            if (char.IsSurrogate(text[at]))
            {
                if (at + 1 < text.Length && char.IsSurrogatePair(text[at], text[at + 1]))
                {
                    at++;
                    continue;
                }
                // Half a character has no UTF-8.
                Tag(Wire.TagBytes);
                Count(2 * text.Length);
                Append(MemoryMarshal.AsBytes(text.AsSpan()));
                return;
            }
        }
        Tag(Wire.TagText);
        Raw(text);
    }

    private void Integer(long value)
    {
        ulong magnitude = value < 0 ? (ulong)(-(value + 1)) + 1 : (ulong)value;
        int size = (64 - BitOperations.LeadingZeroCount(magnitude)) / 8 + 1;
        Tag(Wire.TagInteger);
        Count(size);
        Room(size);
        for (int at = 0; at < size; at++)
        {
            _bytes[_length++] = (byte)(value >> Math.Min(8 * at, 63));
        }
    }

    private void Integer(BigInteger value)
    {
        int size = (int)(BigInteger.Abs(value).GetBitLength() / 8) + 1;
        byte[] content = value.ToByteArray();
        Tag(Wire.TagInteger);
        Count(size);
        Room(size);
        byte sign = value.Sign < 0 ? (byte)0xff : (byte)0;
        for (int at = 0; at < size; at++)
        {
            _bytes[_length++] = at < content.Length ? content[at] : sign;
        }
    }

    private void Float(double value)
    {
        Tag(Wire.TagFloat);
        Eight(BitConverter.DoubleToInt64Bits(value));
    }

    private void Buffer<T>(string element, T[] values) where T : unmanaged
    {
        Tag(Wire.TagBuffer);
        Raw(element);
        ReadOnlySpan<byte> content = MemoryMarshal.AsBytes(values.AsSpan());
        Count(content.Length);
        Append(content);
    }

    private void Value(object? value)
    {
        switch (value)
        {
            case null: Tag(Wire.TagNull); return;
            case bool flag: Tag(flag ? Wire.TagTrue : Wire.TagFalse); return;
            case int number: Integer(number); return;
            case long number: Integer(number); return;
            case uint number: Integer(number); return;
            case short number: Integer(number); return;
            case ushort number: Integer(number); return;
            case byte number: Integer(number); return;
            case sbyte number: Integer(number); return;
            case ulong number: Integer((BigInteger)number); return;
            case nint number: Integer(number); return;
            case nuint number: Integer((BigInteger)(ulong)number); return;
            case Int128 number: Integer((BigInteger)number); return;
            case BigInteger number: Integer(number); return;
            case double number: Float(number); return;
            case float number: Float(number); return;
            case Half number: Float((double)number); return;
            case char letter: Text(letter.ToString()); return;
            case string text: Text(text); return;
            case byte[] bytes:
                Tag(Wire.TagBytes);
                Count(bytes.Length);
                Append(bytes);
                return;
            case ReadOnlyMemory<byte> slice:
                Buffer("u8", slice.ToArray());
                return;
            case Memory<byte> slice:
                Buffer("u8", slice.ToArray());
                return;
            case Enum:
                Text($"{TypeName(value.GetType())}.{value}");
                return;
            case decimal or DateTime or DateTimeOffset or DateOnly or TimeOnly or TimeSpan or Guid or Uri:
                Scalar(value);
                return;
            case Delegate or Stream or Task or ValueTask or Thread or Type or Pointer or WaitHandle
                or IAsyncResult or CancellationToken or CancellationTokenSource:
                throw new Unobservable();
        }
        // Arrays of numbers, by their exact type: an `int[]` also passes for a `uint[]`.
        Type type = value.GetType();
        if (type == typeof(double[])) { Buffer("f64", (double[])value); return; }
        if (type == typeof(float[])) { Buffer("f32", (float[])value); return; }
        if (type == typeof(int[])) { Buffer("i32", (int[])value); return; }
        if (type == typeof(long[])) { Buffer("i64", (long[])value); return; }
        if (type == typeof(uint[])) { Buffer("u32", (uint[])value); return; }
        if (type == typeof(ulong[])) { Buffer("u64", (ulong[])value); return; }
        if (type == typeof(short[])) { Buffer("i16", (short[])value); return; }
        if (type == typeof(ushort[])) { Buffer("u16", (ushort[])value); return; }
        if (type == typeof(sbyte[])) { Buffer("i8", (sbyte[])value); return; }

        if (++_depth > MaxDepth)
        {
            throw new Unobservable();
        }
        Shape shape = Shape.Of(type);
        switch (shape.Kind)
        {
            case ShapeKind.Tuple:
                var tuple = (ITuple)value;
                Tag(Wire.TagTuple);
                Count(tuple.Length);
                for (int at = 0; at < tuple.Length; at++)
                {
                    Value(tuple[at]);
                }
                break;
            case ShapeKind.Map:
                Map((IEnumerable)value, shape);
                break;
            case ShapeKind.Set:
                Ordered(Wire.TagSet, ((IEnumerable)value).Cast<object?>().Select(item => Part(item)).ToList());
                break;
            case ShapeKind.List:
                Tag(Wire.TagList);
                int at0 = _length;
                Count(0);
                int count = 0;
                foreach (object? item in (IEnumerable)value)
                {
                    Value(item);
                    count++;
                }
                BinaryPrimitives.WriteInt32LittleEndian(_bytes.AsSpan(at0), count);
                break;
            case ShapeKind.Object:
                Object(value, shape);
                break;
            default:
                throw new Unobservable();
        }
        _depth--;
    }

    private void Scalar(object value)
    {
        string text = value switch
        {
            decimal number => (number / 1.0000000000000000000000000000m).ToString(CultureInfo.InvariantCulture),
            DateTime time => time.ToString("O", CultureInfo.InvariantCulture),
            DateTimeOffset time => time.ToString("O", CultureInfo.InvariantCulture),
            DateOnly date => date.ToString("O", CultureInfo.InvariantCulture),
            TimeOnly time => time.ToString("O", CultureInfo.InvariantCulture),
            _ => value.ToString() ?? "",
        };
        Tag(Wire.TagObject);
        Raw(TypeName(value.GetType()));
        Tag(Wire.TagNull);
        Count(1);
        Raw("value");
        Text(text);
    }

    /// <summary>The bytes of one part, to order parts by.</summary>
    private byte[] Part(object? value)
    {
        var part = new Encoder(_isTracking) { _depth = _depth };
        part.Value(value);
        return part.Bytes.ToArray();
    }

    private void Ordered(int tag, List<byte[]> parts)
    {
        parts.Sort(static (first, second) => first.AsSpan().SequenceCompareTo(second));
        Tag(tag);
        Count(parts.Count);
        foreach (byte[] part in parts)
        {
            Append(part);
        }
    }

    private void Map(IEnumerable map, Shape shape)
    {
        var entries = new List<(byte[] Key, byte[] Value)>();
        if (map is IDictionary dictionary)
        {
            IDictionaryEnumerator all = dictionary.GetEnumerator();
            while (all.MoveNext())
            {
                entries.Add((Part(all.Key), Part(all.Value)));
            }
        }
        else
        {
            foreach (object pair in map)
            {
                entries.Add((Part(shape.PairKey!.GetValue(pair)), Part(shape.PairValue!.GetValue(pair))));
            }
        }
        entries.Sort(static (first, second) => first.Key.AsSpan().SequenceCompareTo(second.Key));
        Tag(Wire.TagMap);
        Count(entries.Count);
        foreach (var (key, item) in entries)
        {
            Append(key);
            Append(item);
        }
    }

    private void Object(object value, Shape shape)
    {
        Tag(Wire.TagObject);
        Raw(shape.Name);
        if (shape.Identity != null)
        {
            Value(shape.Identity.GetValue(value));
        }
        else if (_isTracking && !value.GetType().IsValueType)
        {
            Integer(Address(value));
        }
        else
        {
            Tag(Wire.TagNull);
        }
        Count(shape.Fields.Length);
        foreach (var (name, field) in shape.Fields)
        {
            Raw(name);
            Value(field.GetValue(value));
        }
    }

    private enum ShapeKind { Object, Tuple, List, Set, Map, Unobservable }

    /// <summary>How values of one type are read.</summary>
    private sealed class Shape
    {
        private static readonly ConditionalWeakTable<Type, Shape> Known = new();

        public ShapeKind Kind;
        public string Name = "";
        public FieldInfo? Identity;
        public (string, FieldInfo)[] Fields = [];
        public PropertyInfo? PairKey;
        public PropertyInfo? PairValue;

        public static Shape Of(Type type) => Known.GetValue(type, Create);

        private static Shape Create(Type type)
        {
            var shape = new Shape { Name = TypeName(type) };
            Type[] interfaces = type.GetInterfaces();
            bool Has(Type generic) => interfaces.Any(one => one.IsGenericType && one.GetGenericTypeDefinition() == generic);
            if (typeof(ITuple).IsAssignableFrom(type) && type.Namespace == "System")
            {
                shape.Kind = ShapeKind.Tuple;
            }
            else if (typeof(IDictionary).IsAssignableFrom(type))
            {
                shape.Kind = ShapeKind.Map;
            }
            else if (interfaces.FirstOrDefault(one => one.IsGenericType
                && one.GetGenericTypeDefinition() == typeof(IReadOnlyDictionary<,>)) is { } map)
            {
                Type pair = typeof(KeyValuePair<,>).MakeGenericType(map.GetGenericArguments());
                shape.Kind = ShapeKind.Map;
                shape.PairKey = pair.GetProperty("Key");
                shape.PairValue = pair.GetProperty("Value");
            }
            else if (Has(typeof(ISet<>)) || Has(typeof(IReadOnlySet<>)))
            {
                shape.Kind = ShapeKind.Set;
            }
            else if (typeof(ICollection).IsAssignableFrom(type) || Has(typeof(ICollection<>))
                || Has(typeof(IReadOnlyCollection<>)))
            {
                shape.Kind = ShapeKind.List;
            }
            else if (typeof(IEnumerable).IsAssignableFrom(type) || typeof(IEnumerator).IsAssignableFrom(type)
                || interfaces.Any(one => one.Name.StartsWith("IAsyncEnumer", StringComparison.Ordinal))
                || typeof(MarshalByRefObject).IsAssignableFrom(type) || type.IsPointer)
            {
                // Reading would consume it.
                shape.Kind = ShapeKind.Unobservable;
            }
            else
            {
                shape.Read(type);
            }
            return shape;
        }

        private void Read(Type type)
        {
            var fields = new List<(string, FieldInfo)>();
            for (Type? one = type; one != null && one != typeof(object) && one != typeof(ValueType); one = one.BaseType)
            {
                foreach (FieldInfo field in one.GetFields(BindingFlags.Instance | BindingFlags.Public
                    | BindingFlags.NonPublic | BindingFlags.DeclaredOnly))
                {
                    MemberInfo member = field;
                    string name = field.Name;
                    // The field behind a property carries the name of the property.
                    if (name.StartsWith('<') && name.IndexOf('>') is var end and > 1)
                    {
                        name = name[1..end];
                        member = one.GetProperty(name, BindingFlags.Instance | BindingFlags.Public
                            | BindingFlags.NonPublic | BindingFlags.DeclaredOnly) ?? (MemberInfo)field;
                    }
                    if (member.IsDefined(typeof(NotObservedAttribute)) || field.IsDefined(typeof(NotObservedAttribute)))
                    {
                        continue;
                    }
                    if (field.FieldType.IsPointer || field.FieldType.IsByRefLike)
                    {
                        Kind = ShapeKind.Unobservable;
                        return;
                    }
                    if (member.IsDefined(typeof(IdentityAttribute)))
                    {
                        Identity = field;
                    }
                    fields.Add((name, field));
                }
            }
            Fields = [.. fields];
        }
    }
}
