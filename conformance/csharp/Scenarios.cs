// The scenarios of conformance/scenarios/, written the usual way for C#.
using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using GNP50.Spanscope;
using GNP50.Spanscope.Internal;

internal static class Scenarios
{
    private static void Advance(long nanoseconds) => Clock.Advance(nanoseconds);

    [Trace(Root = true, Name = "run")]
    private static void Nested()
    {
        Advance(100);
        for (int number = 0; number < 3; number++)
        {
            NestedParse();
        }
        using (Spanscope.Span("report"))
        {
            Advance(400);
        }
        Advance(7);
    }

    [Trace(Name = "parse", Tags = ["text", "cpu"])]
    private static void NestedParse()
    {
        Advance(200);
        NestedToken();
        NestedToken();
    }

    [Trace(Name = "token")]
    private static void NestedToken() => Advance(50);

    [Trace(Root = true, Name = "run")]
    private static void Recursion()
    {
        Visit(40);
        Visit(2);
    }

    [Trace(Name = "visit")]
    private static void Visit(int depth)
    {
        Advance(10);
        if (depth > 1)
        {
            Visit(depth - 1);
        }
        Advance(1);
    }

    private static void Errors()
    {
        ErrorsRun(true);
        try
        {
            ErrorsRun(false);
        }
        catch (InvalidOperationException)
        {
        }
    }

    [Trace(Root = true, Name = "run")]
    private static void ErrorsRun(bool isCaught)
    {
        Advance(10);
        try
        {
            Outer();
        }
        catch (InvalidOperationException) when (isCaught)
        {
        }
        Advance(10);
    }

    [Trace(Name = "outer")]
    private static void Outer()
    {
        Advance(20);
        Inner();
        Advance(1_000);
    }

    [Trace(Name = "inner")]
    private static void Inner()
    {
        Advance(30);
        throw new InvalidOperationException("expected");
    }

    private static void Metrics()
    {
        for (int number = 0; number < 3; number++)
        {
            MetricsRun(number);
        }
    }

    [Trace(Root = true, Name = "run")]
    private static void MetricsRun(int number)
    {
        Spanscope.Metric("rows", 10 * number);
        Spanscope.Metric("ratio", 0.5);
        Spanscope.Metric("invalid", double.NaN);
        Spanscope.Attribute("source", "csv");
        Spanscope.Attribute("città", "Milano");
        Inside();
        Spanscope.Outcome(number == 0 ? "empty" : "ok");
        Advance(10);
    }

    [Trace(Name = "inside")]
    private static void Inside()
    {
        Advance(10);
        Spanscope.Metric("ratio", 0.75);
        Spanscope.Attribute("long", new string('x', 5_000));
    }

    [Trace(Root = true, Name = "run")]
    private static void Growth()
    {
        foreach (int size in new[] { 8, 16, 32, 64, 128, 256 })
        {
            for (int number = 0; number < 3; number++)
            {
                Search(size);
            }
        }
    }

    [Trace(Name = "search", Size = "size")]
    private static void Search(int size) => Advance(100L * size * size);

    [Trace(Root = true, Name = "run")]
    private static void Repeated()
    {
        for (int call = 0; call < 30; call++)
        {
            Eta(1.5, call % 3);
        }
    }

    [Trace(Name = "eta", MemoProbe = true, ProbeResult = true)]
    private static double Eta(double length, int rate)
    {
        Advance(1_000);
        return length * rate;
    }

    [Trace(Root = true, Name = "run")]
    private static void Inconsistent()
    {
        for (int call = 0; call < 20; call++)
        {
            NextId("order", call);
        }
    }

    [Trace(Name = "next_id", MemoProbe = true, Key = ["kind"], ProbeResult = true)]
    private static string NextId(string kind, int counter)
    {
        Advance(1_000);
        return $"{kind}-{counter}";
    }

    private static double[] Numbers(int start) => Enumerable.Range(0, 8).Select(at => (double)(start * 10 + at)).ToArray();

    private static void Parallel()
    {
        for (int number = 1; number < 13; number++)
        {
            ParallelRun(Numbers(number));
        }
    }

    [Trace(Root = true, Name = "run")]
    private static void ParallelRun(double[] order)
    {
        Advance(10);
        double[] stock = Stock(order);
        double[] rates = Rates(order);
        Combine(stock, rates);
        Advance(10);
    }

    [Trace(Name = "stock", Reads = ["order"])]
    private static double[] Stock(double[] order)
    {
        Advance(4_000);
        return order.Select(value => value + 1).ToArray();
    }

    [Trace(Name = "rates", Reads = ["order"])]
    private static double[] Rates(double[] order)
    {
        Advance(3_000);
        return order.Select(value => value * 2).ToArray();
    }

    [Trace(Name = "combine", Reads = ["stock", "rates"])]
    private static double[] Combine(double[] stock, double[] rates)
    {
        Advance(1_000);
        return stock.Zip(rates, (left, right) => left * right).ToArray();
    }

    private static void Conflict()
    {
        for (int number = 1; number < 13; number++)
        {
            ConflictRun(Numbers(number));
        }
    }

    [Trace(Root = true, Name = "run")]
    private static void ConflictRun(double[] totals)
    {
        Add(totals);
        Scale(totals);
    }

    [Trace(Name = "add", Reads = ["totals"], Writes = ["totals"])]
    private static void Add(double[] totals)
    {
        Advance(2_000);
        for (int at = 0; at < totals.Length; at++)
        {
            totals[at]++;
        }
    }

    [Trace(Name = "scale", Reads = ["totals"], Writes = ["totals"])]
    private static void Scale(double[] totals)
    {
        Advance(2_000);
        for (int at = 0; at < totals.Length; at++)
        {
            totals[at] *= 3;
        }
    }

    [Trace(Root = true, Name = "run")]
    private static void Threads()
    {
        Advance(100);
        for (int number = 0; number < 2; number++)
        {
            Handoff handoff = Spanscope.Propagate();
            var worker = new Thread(() => handoff.Run(Load)) { Name = "worker" };
            worker.Start();
            worker.Join();
            handoff.Join();
            Advance(50);
        }
    }

    [Trace(Name = "load")]
    private static void Load() => Advance(300);

    [Trace(Root = true, Name = "run")]
    private static async Task Interleaved()
    {
        Advance(10);
        await Task.WhenAll(LoadInSteps(1), LoadInSteps(2));
        Advance(10);
    }

    [Trace(Name = "load")]
    private static async Task LoadInSteps(int steps)
    {
        Advance(100);
        for (int step = 0; step < steps; step++)
        {
            await Task.Yield();
            Parse();
        }
    }

    [Trace(Name = "parse")]
    private static void Parse() => Advance(40);

    [Trace(Root = true, Name = "run")]
    private static async Task Cancelled()
    {
        Advance(10);
        using var stop = new CancellationTokenSource();
        Task waiting = Waiting(stop.Token);
        Advance(500);
        stop.Cancel();
        try
        {
            await waiting;
        }
        catch (OperationCanceledException)
        {
        }
        Advance(10);
    }

    [Trace(Name = "wait")]
    private static async Task Waiting(CancellationToken stop)
    {
        Advance(100);
        await Task.Delay(Timeout.Infinite, stop);
    }

    private sealed class Cart
    {
        // Lowercase, as in the reference: the profile names the fields.
        [Identity] public int id;
        public List<int> items = [];
        public int total;
    }

    private static void Objects()
    {
        for (int number = 0; number < 2; number++)
        {
            ObjectsRun([new Cart { id = 7, items = [7, 20, 30] }, new Cart { id = 8, items = [8, 20, 30] }]);
        }
    }

    [Trace(Root = true, Name = "run")]
    private static void ObjectsRun(Cart[] carts)
    {
        foreach (Cart cart in carts)
        {
            Audit(cart);
            Reprice(cart);
            Reprice(cart);
            Audit(cart);
        }
    }

    [Trace(Name = "reprice", Track = ["cart"])]
    private static void Reprice(Cart cart)
    {
        Advance(200);
        cart.total = cart.items.Sum();
    }

    [Trace(Name = "audit", Track = ["cart"])]
    private static bool Audit(Cart cart)
    {
        Advance(100);
        return cart.total > 0;
    }

    private static readonly Memo<int> Squares = new("square", maxEntries: 2);

    [Trace(Root = true, Name = "run")]
    private static void Cached()
    {
        int sum = 0;
        foreach (int value in new[] { 1, 1, 2, 3, 3, 2, 1 })
        {
            sum += Square(value);
        }
        Console.WriteLine(sum);
    }

    [Trace(Name = "square")]
    private static int Square(int value) => Squares.Get(() =>
    {
        Advance(1_000);
        return value * value;
    }, value);

    private static void Sampling()
    {
        for (int number = 0; number < 40; number++)
        {
            SamplingRun();
        }
    }

    [Trace(Root = true, Name = "run")]
    private static void SamplingRun()
    {
        Advance(10);
        SamplingInside();
    }

    [Trace(Name = "inside")]
    private static void SamplingInside() => Advance(10);

    private static void Disabled() => Console.WriteLine(DisabledRun(Enumerable.Range(1, 10).ToArray()));

    [Trace(Root = true, Name = "run", Size = "values", MemoProbe = true, ProbeResult = true)]
    private static int DisabledRun(int[] values)
    {
        Spanscope.Metric("values", values.Length);
        return values.Sum(DisabledSquare);
    }

    private static readonly Memo<int> DisabledSquares = new("square");

    [Trace(Name = "square", Reads = ["value"])]
    private static int DisabledSquare(int value) => DisabledSquares.Get(() => value * value, value);

    /// <summary>One thread that runs what waits, in the order in which it is ready.</summary>
    private sealed class Turns : SynchronizationContext
    {
        private readonly BlockingCollection<(SendOrPostCallback, object?)> _ready = [];

        public override void Post(SendOrPostCallback work, object? state) => _ready.Add((work, state));

        public static void Run(Func<Task> work)
        {
            var turns = new Turns();
            SetSynchronizationContext(turns);
            Task done = work();
            done.ContinueWith(_ => turns._ready.CompleteAdding(), TaskScheduler.Default);
            foreach (var (callback, state) in turns._ready.GetConsumingEnumerable())
            {
                callback(state);
            }
            SetSynchronizationContext(null);
            done.GetAwaiter().GetResult();
        }
    }

    private static int Main(string[] arguments)
    {
        Spanscope.Configure().Program("conformance").SubtractOverhead(false).AutoFlush(false).Start();
        var scenarios = new Dictionary<string, Action>
        {
            ["nested"] = Nested, ["recursion"] = Recursion, ["errors"] = Errors, ["metrics"] = Metrics,
            ["growth"] = Growth, ["repeated"] = Repeated, ["inconsistent"] = Inconsistent,
            ["parallel"] = Parallel, ["conflict"] = Conflict, ["threads"] = Threads,
            ["async_interleaved"] = () => Turns.Run(Interleaved), ["cancelled"] = () => Turns.Run(Cancelled),
            ["objects"] = Objects, ["memo"] = Cached, ["sampling"] = Sampling, ["disabled"] = Disabled,
        };
        scenarios[arguments[0]]();
        Spanscope.Flush();
        return 0;
    }
}
