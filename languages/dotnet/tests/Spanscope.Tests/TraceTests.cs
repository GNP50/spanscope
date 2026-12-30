using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using GNP50.Spanscope;
using Xunit;

[assembly: CollectionBehavior(DisableTestParallelization = true)]

namespace Tests;

/// <summary>One collection for the process; each test uses names of its own.</summary>
public sealed class Profile
{
    public static readonly string Output = Path.Combine(Path.GetTempPath(), $"spanscope-{Environment.ProcessId}.json");

    static Profile()
    {
        try
        {
            Spanscope.Configure().Output(Output).Overwrite(true).AutoFlush(false).Start();
        }
        catch (InvalidOperationException)
        {
        }
    }

    public static void Start() { }

    public static JsonElement Read()
    {
        Spanscope.Flush();
        return JsonDocument.Parse(File.ReadAllText(Output)).RootElement;
    }

    /// <summary>`outer/inner` paths of the chains below <paramref name="root"/>, with their counts.</summary>
    public static Dictionary<string, int> Chains(string root)
    {
        JsonElement profile = Read();
        Dictionary<int, string> names = profile.GetProperty("spans").EnumerateArray()
            .ToDictionary(span => span.GetProperty("id").GetInt32(), span => span.GetProperty("name").GetString()!);
        return profile.GetProperty("chains").EnumerateArray()
            .Select(chain => (Path: chain.GetProperty("path").EnumerateArray().Select(id => names[id.GetInt32()]).ToArray(),
                Count: chain.GetProperty("count").GetInt32()))
            .Where(chain => chain.Path[0] == root)
            .ToDictionary(chain => string.Join('/', chain.Path), chain => chain.Count);
    }

    public static long Dropped() => Read().GetProperty("meta").GetProperty("capture")
        .GetProperty("dropped_records").GetInt64();
}

public class Box<T>
{
    private readonly List<T> _items = [];

    [Trace(Name = "box.add")]
    public void Add<TOther>(T item, TOther other) => _items.Add(item);

    [Trace(Name = "box.first")]
    public async Task<T> FirstAsync()
    {
        await Task.Yield();
        return _items[0];
    }

    [Trace(Name = "box.all")]
    public IEnumerable<T> All()
    {
        foreach (T item in _items)
        {
            yield return item;
        }
    }
}

public struct Counter
{
    public int Value;

    [Trace(Name = "counter.next", MemoProbe = true)]
    public int Next() => ++Value;
}

public class TraceTests
{
    public TraceTests() => Profile.Start();

    private sealed class Expected(string text) : Exception(text);

    [Trace(Name = "throws.run", Root = true)]
    private static void Throws() => throw new Expected("boom");

    [Fact]
    public void AnExceptionStaysWhatItWas()
    {
        Expected error = Assert.Throws<Expected>(Throws);
        Assert.Equal("boom", error.Message);
        Assert.Contains(nameof(Throws), error.StackTrace);
        Assert.Equal(1, Profile.Chains("throws.run")["throws.run"]);
    }

    [Trace(Name = "swap", ProbeResult = true, MemoProbe = true)]
    private static bool Swap(ref int left, ref int right, out string? shown, Span<byte> scratch)
    {
        (left, right) = (right, left);
        shown = $"{left},{right}";
        scratch.Clear();
        return left > right;
    }

    [Trace(Name = "signatures.run", Root = true)]
    private static void Signatures()
    {
        int left = 1, right = 2;
        Assert.True(Swap(ref left, ref right, out string? shown, stackalloc byte[4]));
        Assert.Equal("2,1", shown);
        var box = new Box<string>();
        box.Add("a", 1);
        box.Add("b", "c");
        Assert.Equal("a,b", string.Join(',', box.All()));
        Assert.Equal("a", box.All().First());
        var counter = new Counter();
        counter.Next();
        Assert.Equal(2, counter.Next());

        [Trace(Name = "local")]
        static int Local(int value) => value + 1;

        Assert.Equal(3, Local(2));
        Func<int, int> method = Local;
        Assert.Equal(4, method(3));
    }

    [Fact]
    public void GenericsStructsReferencesAndDelegates()
    {
        Signatures();
        var chains = Profile.Chains("signatures.run");
        Assert.Equal(1, chains["signatures.run/swap"]);
        Assert.Equal(2, chains["signatures.run/box.add"]);
        Assert.Equal(2, chains["signatures.run/box.all"]);
        Assert.Equal(2, chains["signatures.run/counter.next"]);
        Assert.Equal(2, chains["signatures.run/local"]);
    }

    [Trace(Name = "leaf")]
    private static void Leaf() { }

    // Not marked: what it calls belongs to its caller, also after it has waited.
    private static async Task Helper()
    {
        await Task.Delay(5);
        Leaf();
    }

    [Trace(Name = "value")]
    private static async ValueTask<int> Value()
    {
        await Task.Delay(1);
        Leaf();
        return 3;
    }

    [Trace(Name = "numbers")]
    private static async IAsyncEnumerable<int> Numbers()
    {
        for (int at = 0; at < 3; at++)
        {
            await Task.Delay(1);
            Leaf();
            yield return at;
        }
    }

    [Trace(Name = "given")]
    private static Task Given() => Task.Delay(5);

    [Trace(Name = "async.run", Root = true)]
    private static async Task<int> Asynchronous()
    {
        var box = new Box<int>();
        box.Add(1, 2);
        int sum = await box.FirstAsync() + await Value();
        await Helper();
        await foreach (int number in Numbers())
        {
            sum += number;
        }
        await Given();
        using (var block = Spanscope.AsyncSpan("block"))
        {
            await Task.Delay(1);
            Leaf();
        }
        await Spanscope.Trace("explicit", () => Task.FromResult(1));
        return sum;
    }

    [Fact]
    public async Task CallsKeepTheirCallerAcrossAwait()
    {
        long before = Profile.Dropped();
        Assert.Equal(7, await Asynchronous());
        var chains = Profile.Chains("async.run");
        Assert.Equal(1, chains["async.run/box.first"]);
        Assert.Equal(1, chains["async.run/value/leaf"]);
        Assert.Equal(1, chains["async.run/leaf"]);
        Assert.Equal(3, chains["async.run/numbers/leaf"]);
        Assert.Equal(1, chains["async.run/given"]);
        Assert.Equal(1, chains["async.run/block/leaf"]);
        Assert.Equal(before, Profile.Dropped());
        JsonElement run = Profile.Read().GetProperty("roots").EnumerateArray()
            .Last(root => root.GetProperty("completion").GetString() != null);
        Assert.Equal("complete", run.GetProperty("completion").GetString());
    }

    [Trace(Name = "pool.run", Root = true)]
    private static async Task Pool()
    {
        await Spanscope.Run(Leaf);
        Assert.Equal(2, Spanscope.Run(() => { Leaf(); return 2; }).Result);
        await Spanscope.Run(async () => { await Task.Delay(1); Leaf(); });
        await Task.Run(Leaf);
        await Spanscope.ForEachAsync(Enumerable.Range(0, 20), async (item, stop) =>
        {
            await Task.Delay(1, stop);
            Leaf();
        });
        Spanscope.ForEach(Enumerable.Range(0, 20), item => Leaf());
        var (first, second) = await Spanscope.WhenAll(Value().AsTask(), Task.FromResult("x"));
        Assert.Equal((3, "x"), (first, second));
        var handoff = Spanscope.Propagate();
        var thread = new Thread(() => handoff.Run(Leaf));
        thread.Start();
        thread.Join();
        handoff.Join();
    }

    [Fact]
    public async Task WorkElsewhereBelongsToTheCallThatStartedIt()
    {
        long before = Profile.Dropped();
        await Pool();
        var chains = Profile.Chains("pool.run");
        Assert.Equal(45, chains["pool.run/leaf"]);
        Assert.Equal(1, chains["pool.run/value/leaf"]);
        Assert.Equal(before, Profile.Dropped());
    }

    [Trace(Name = "many.one")]
    private static async Task<int> One(int value)
    {
        await Task.Yield();
        Leaf();
        await Task.Yield();
        return value;
    }

    [Trace(Name = "many.run", Root = true)]
    private static async Task<int> Many() => (await Task.WhenAll(Enumerable.Range(0, 2000).Select(One))).Sum();

    [Fact]
    public async Task ThousandsOfCallsAtOnceLoseNothing()
    {
        long before = Profile.Dropped();
        Assert.Equal(1999 * 1000, await Many());
        var chains = Profile.Chains("many.run");
        Assert.Equal(2000, chains["many.run/many.one"]);
        Assert.Equal(2000, chains["many.run/many.one/leaf"]);
        Assert.Equal(before, Profile.Dropped());
    }

    [Trace(Name = "endless")]
    private static IEnumerable<int> Endless()
    {
        for (int at = 0; ; at++)
        {
            yield return at;
        }
    }

    [Trace(Name = "cancel")]
    private static async Task Cancel(CancellationToken stop) => await Task.Delay(Timeout.Infinite, stop);

    [Trace(Name = "early.run", Root = true)]
    private static async Task Early()
    {
        foreach (int number in Endless())
        {
            if (number == 2)
            {
                break;
            }
        }
        using var stop = new CancellationTokenSource(5);
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => Cancel(stop.Token));
    }

    [Fact]
    public async Task LeavingEarlyAndCancellingLeaveAValidProfile()
    {
        await Early();
        var chains = Profile.Chains("early.run");
        Assert.Equal(1, chains["early.run/endless"]);
        Assert.Equal(1, chains["early.run/cancel"]);
    }

    [Fact]
    public void AMemoChecksWhetherTheFunctionIsPure()
    {
        int calls = 0;
        var memo = new Memo<int>("impure", verify: true);
        Assert.Equal(1, memo.Get(() => ++calls, "key"));
        Assert.Throws<VerifyException>(() => memo.Get(() => ++calls, "key"));
        Assert.Equal(new MemoStats(1, 1, 1, 0, 0, 1, 1, 0), memo.Stats());
        Assert.Throws<ArgumentException>(() => memo.Get(() => 0, new Action(() => { })));
    }

    [Trace(Size = "missing")]
    private static void Wrong() { }

    [Fact]
    public void AMarkThatNamesNothingSaysSo()
    {
        var error = Assert.Throws<ArgumentException>(Wrong);
        Assert.Contains("missing", error.Message);
    }

    [Fact]
    public void ABlockDoesNotAllocate()
    {
        using (Spanscope.Span("warm")) { }
        for (int at = 0; at < 3000; at++)
        {
            using var span = Spanscope.Span("warm");
        }
        long before = GC.GetAllocatedBytesForCurrentThread();
        for (int at = 0; at < 500; at++)
        {
            using var span = Spanscope.Span("warm");
        }
        // Handing over a full block allocates a few hundred bytes; a span nothing.
        Assert.InRange(GC.GetAllocatedBytesForCurrentThread() - before, 0, 499);
    }
}

public class ActivityTests
{
    public ActivityTests() => Profile.Start();

    [Fact]
    public async Task ActivitiesBecomeCalls()
    {
        using var source = new System.Diagnostics.ActivitySource("tests");
        using var listening = ActivityBridge.Listen("tests");
        long before = Profile.Dropped();
        using (source.StartActivity("activity.run"))
        {
            using (source.StartActivity("activity.load"))
            {
                await Task.Delay(1);
            }
        }
        var chains = Profile.Chains("activity.run");
        Assert.Equal(1, chains["activity.run/activity.load"]);
        Assert.Equal(before, Profile.Dropped());
    }
}
