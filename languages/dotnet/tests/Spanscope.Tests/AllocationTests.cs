using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using System.Threading.Tasks;
using GNP50.Spanscope;
using Xunit;

namespace Tests;

/// <summary>Allocations of known size. An array of bytes takes its length and 24 bytes.</summary>
public class AllocationTests
{
    private const int Calls = 1000;
    private const int Size = 1 << 20;

    /// <summary>Keeps the arrays from being left out.</summary>
    private static object? _sink;

    // Before the test method, whose steps would start the collection with other settings.
    public AllocationTests() => Profile.Start();

    private sealed class Counter
    {
        public int Calls;
    }

    [Trace]
    private static void Large() => _sink = new byte[Size];

    [Trace]
    private static void Nothing(int call) => _sink = null;

    [Trace]
    private static void Parent()
    {
        _sink = new byte[1000];
        Child();
        _sink = new byte[1000];
    }

    [Trace]
    private static void Child() => _sink = new byte[5000];

    [Trace(MemoProbe = true, ShowArguments = true, Size = "rows", Flow = true)]
    private static long Probed(int[] values, int rows) => 12345L + rows;

    [Trace(Track = ["counter"])]
    private static void Tracked(Counter counter) => counter.Calls++;

    [Trace]
    private static async Task<int> Moving()
    {
        _sink = new byte[100_000];
        await Task.Delay(5).ConfigureAwait(false);
        _sink = new byte[200_000];
        await Task.Yield();
        Large();
        _sink = new byte[300_000];
        return 0;
    }

    [Trace]
    private static async ValueTask<int> Waiting()
    {
        _sink = new byte[10_000];
        await Task.Delay(1).ConfigureAwait(false);
        _sink = new byte[20_000];
        return 0;
    }

    [Trace(Size = "nothing")]
    private static void Misnamed(int value) { }

    private static long PerCall(string root, string path)
    {
        JsonElement profile = Profile.Read();
        Dictionary<int, string> names = profile.GetProperty("spans").EnumerateArray()
            .ToDictionary(span => span.GetProperty("id").GetInt32(), span => span.GetProperty("name").GetString()!);
        JsonElement chain = profile.GetProperty("chains").EnumerateArray().Single(chain =>
            string.Join('/', chain.GetProperty("path").EnumerateArray().Select(id => names[id.GetInt32()]))
                == (path.Length == 0 ? root : $"{root}/{path}"));
        Assert.False(chain.TryGetProperty("alloc_unknown", out _), chain.ToString());
        return chain.GetProperty("alloc_bytes").GetInt64() / chain.GetProperty("count").GetInt64();
    }

    [Fact]
    public void CountsWhatCallsAllocateWithoutItsOwn()
    {
        var values = new int[1000];
        var counter = new Counter();
        using (Spanscope.Span("allocating", root: true))
        {
            // A mark that cannot be followed must not stop the counting.
            Assert.Throws<ArgumentException>(() => Misnamed(1));
            for (int call = 0; call < Calls; call++)
            {
                Large();
                Nothing(call);
                Parent();
                Probed(values, 1000);
                Tracked(counter);
                using (Spanscope.Span("block"))
                {
                    _sink = new byte[10_000];
                    Spanscope.Metric("rows", call);
                }
            }
        }
        JsonElement capture = Profile.Read().GetProperty("meta").GetProperty("capture");
        Assert.True(capture.GetProperty("alloc_bytes_tracked").GetBoolean());
        // Only bytes are counted: nothing may look like a measure of frees or peaks.
        Assert.False(capture.TryGetProperty("heap_tracked", out _));
        // Averages over all calls: what the runtime allocates once may add a few bytes.
        void Is(long expected, string path) => Assert.InRange(PerCall("allocating", path), expected, expected + 64);
        Is(Size + 24, "AllocationTests.Large");
        Is(2 * 1024, "AllocationTests.Parent");
        Is(5024, "AllocationTests.Parent/AllocationTests.Child");
        Is(10_024, "block");
        // The arguments are read, compared and written by spanscope.
        Is(0, "AllocationTests.Nothing");
        Is(0, "AllocationTests.Probed");
        Is(0, "AllocationTests.Tracked");
        Assert.Equal(0, Profile.Dropped());
    }

    [Fact]
    public async Task CountsWhatAsyncMethodsAllocateOnEveryThread()
    {
        using (Spanscope.AsyncSpan("hopping", root: true))
        {
            for (int call = 0; call < 50; call++)
            {
                await Moving();
                await Waiting();
            }
        }
        Assert.InRange(PerCall("hopping", "AllocationTests.Moving/AllocationTests.Large"), Size + 24, Size + 88);
        // Its three arrays, and the little that waiting needs.
        Assert.InRange(PerCall("hopping", "AllocationTests.Moving"), 600_072, 604_000);
        Assert.InRange(PerCall("hopping", "AllocationTests.Waiting"), 30_048, 32_000);
    }
}
