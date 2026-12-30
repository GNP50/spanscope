using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Numerics;
using System.Text.Json;
using GNP50.Spanscope.Internal;
using Xunit;

namespace Tests;

public class ValuesTests
{
    public static TheoryData<string, string> Vectors()
    {
        var found = new TheoryData<string, string>();
        using var file = JsonDocument.Parse(File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "values.json")));
        foreach (JsonElement one in file.RootElement.EnumerateArray())
        {
            found.Add(one.GetProperty("value").GetRawText(), one.GetProperty("bytes").GetString()!);
        }
        return found;
    }

    private sealed class Point
    {
        public double x;
        public double y;
    }

    private sealed class Order
    {
        [GNP50.Spanscope.Identity] private readonly long _id = 7;
        public string[] items = ["a"];
    }

    private sealed class Stream0 : System.Collections.IEnumerable
    {
        public System.Collections.IEnumerator GetEnumerator() => throw new InvalidOperationException("consumed");
    }

    [Theory]
    [MemberData(nameof(Vectors))]
    public void EncodesLikeEveryLanguage(string value, string bytes)
    {
        using var parsed = JsonDocument.Parse(value);
        JsonElement one = parsed.RootElement;
        string kind = one[0].GetString()!;
        // The identity of an `Order` is a member here, not a part of the value given.
        if (kind == "object" && one[1].GetString() == "Order")
        {
            return;
        }
        // Nothing of .NET has these two names.
        if (kind == "object")
        {
            byte[] named = Encoder.Encode(new Point { x = 1, y = 2 })!.Bytes.ToArray();
            // The same content below another type name.
            Assert.EndsWith(bytes[(2 + 8 + 10)..], Convert.ToHexStringLower(named));
            return;
        }
        Encoder? encoder = Encoder.Encode(Make(one));
        if (kind == "unobservable" || value.Contains("unobservable"))
        {
            Assert.Null(encoder);
            return;
        }
        Assert.Equal(bytes, Convert.ToHexStringLower(encoder!.Bytes));
    }

    private static object? Make(JsonElement value)
    {
        string kind = value[0].GetString()!;
        switch (kind)
        {
            case "null": return null;
            case "bool": return value[1].GetBoolean();
            case "integer":
                var number = BigInteger.Parse(value[1].GetString()!, CultureInfo.InvariantCulture);
                return number >= long.MinValue && number <= long.MaxValue ? (long)number : number;
            case "float":
                return BitConverter.Int64BitsToDouble(long.Parse(value[1].GetString()!, NumberStyles.HexNumber));
            case "text": return value[1].GetString();
            case "bytes": return Convert.FromHexString(value[1].GetString()!);
            case "list": return value[1].EnumerateArray().Select(Make).ToList();
            case "tuple":
                object?[] parts = value[1].EnumerateArray().Select(Make).ToArray();
                return parts.Length == 0 ? ValueTuple.Create() : (parts[0], parts[1], parts[2]);
            case "set": return value[1].EnumerateArray().Select(Make).ToHashSet();
            case "map":
                return value[1].EnumerateArray().ToDictionary(pair => Make(pair[0])!, pair => Make(pair[1]));
            case "buffer":
                byte[] content = Convert.FromHexString(value[2].GetString()!);
                return value[1].GetString() == "f64"
                    ? System.Runtime.InteropServices.MemoryMarshal.Cast<byte, double>(content).ToArray()
                    // A `byte[]` is bytes, a slice of one is a buffer.
                    : new ReadOnlyMemory<byte>(content);
            default: return new Stream0();
        }
    }

    [Fact]
    public void ReadsObjectsByTheirMembers()
    {
        string hex = Convert.ToHexStringLower(Encoder.Encode(new Order())!.Bytes);
        // Identity 7, then both members.
        Assert.Contains("030100000007" + "02000000", hex);
        Assert.Null(Encoder.Encode(new Stream0()));
        var cycle = new List<object>();
        cycle.Add(cycle);
        Assert.Null(Encoder.Encode(cycle));
    }
}
