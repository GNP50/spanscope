using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.CompilerServices;
using System.Threading;
using System.Threading.Tasks;
using GNP50.Spanscope.Internal;

namespace GNP50.Spanscope;

/// <summary>Measures blocks and functions. The first use starts the collection.</summary>
public static class Spanscope
{
    private static readonly ConcurrentDictionary<string, long> Sites = new();

    internal static long SiteOf(string name, string[]? tags, string file, int line) =>
        Sites.TryGetValue(name, out long found) ? found : Register(name, tags, file, line);

    // Apart from SiteOf: what a lambda captures is allocated where its method begins.
    private static long Register(string name, string[]? tags, string file, int line) =>
        Sites.GetOrAdd(name, _ => Collector.Site(name, file, line, tags));

    /// <summary>
    /// Begins a block: <c>using (Spanscope.Span("parse")) { … }</c>. The compiler refuses an
    /// <c>await</c> inside of it; use <see cref="AsyncSpan"/> there. One name is one function in
    /// the report, so choose names that differ.
    /// </summary>
    public static Block Span(string name, bool root = false, string[]? tags = null,
        [CallerFilePath] string file = "", [CallerLineNumber] int line = 0)
    {
        if (!Collector.IsReady())
        {
            return default;
        }
        using var held = Allocations.Hold(Local.Current);
        long site = SiteOf(name, tags, file, line);
        if (site < 0)
        {
            return default;
        }
        Local local = Local.Current;
        long id = Tracer.Enter(local, (uint)site, root, out int depth);
        return new Block(local, id, depth);
    }

    /// <summary>A block that may contain <c>await</c>, ended in the method that began it.</summary>
    public static AsyncBlock AsyncSpan(string name, bool root = false, string[]? tags = null,
        [CallerFilePath] string file = "", [CallerLineNumber] int line = 0)
    {
        if (!Collector.IsReady())
        {
            return default;
        }
        using var held = Allocations.Hold(Local.Current);
        long site = SiteOf(name, tags, file, line);
        if (site < 0)
        {
            return default;
        }
        Origin? before = Tracer.Context.Value;
        AsyncFrame frame = Tracer.BeginBlock(Local.Current, (uint)site, root);
        Tracer.Context.Value = frame;
        return new AsyncBlock(frame, before);
    }

    /// <summary>Measures some work. A call that ends with an exception counts as cancelled.</summary>
    public static void Trace(string name, Action work,
        [CallerFilePath] string file = "", [CallerLineNumber] int line = 0) =>
        Trace(name, () => { work(); return 0; }, file, line);

    /// <inheritdoc cref="Trace(string, Action, string, int)"/>
    public static T Trace<T>(string name, Func<T> work,
        [CallerFilePath] string file = "", [CallerLineNumber] int line = 0)
    {
        using var span = Span(name, file: file, line: line);
        try
        {
            return work();
        }
        catch
        {
            span.Fail();
            throw;
        }
    }

    /// <summary>Tells the open call how large its input is.</summary>
    public static void Size(long size)
    {
        if (Target(out long call))
        {
            Data.Event(call, Wire.KindSize, 0, Math.Max(size, 0));
        }
    }

    /// <summary>Adds a number to the open runs.</summary>
    public static void Metric(string name, double value)
    {
        using var held = Allocations.Hold(Local.Current);
        if (Target(out long call) && Collector.Name(name) is >= 0 and var id)
        {
            Data.Event(call, Wire.KindMetric, (uint)id, BitConverter.DoubleToInt64Bits(value));
        }
    }

    /// <summary>Adds a text to the open runs.</summary>
    public static void Attribute(string name, string value)
    {
        using var held = Allocations.Hold(Local.Current);
        if (Target(out long call) && Collector.Name(name) is >= 0 and var id)
        {
            Data.Text(call, Wire.KindAttribute, (uint)id, value ?? "");
        }
    }

    /// <summary>Says how the run ended.</summary>
    public static void Outcome(string value)
    {
        if (Target(out long call))
        {
            Data.Text(call, Wire.KindOutcome, 0, value ?? "");
        }
    }

    private static bool Target(out long call)
    {
        call = 0;
        if (!Collector.IsReady() || Local.Existing is not { } local)
        {
            return false;
        }
        call = Tracer.Innermost(local).Id;
        return call != 0;
    }

    /// <summary>Remembers the open call for work that runs elsewhere and that it will wait for.</summary>
    public static Handoff Propagate() => new(Tracer.Propagate());

    /// <summary>Runs work on the thread pool as part of the open call. Wait for it through the result.</summary>
    public static Work Run(Action work) => Work.Start(handoff => Task.Run(() => handoff.Run(work)));

    /// <inheritdoc cref="Run(Action)"/>
    public static Work Run(Func<Task> work) => Work.Start(handoff => Task.Run(() => handoff.RunAsync(work)));

    /// <inheritdoc cref="Run(Action)"/>
    public static Work<T> Run<T>(Func<T> work) => Work<T>.Start(handoff => Task.Run(() => handoff.Run(work)));

    /// <inheritdoc cref="Run(Action)"/>
    public static Work<T> Run<T>(Func<Task<T>> work) =>
        Work<T>.Start(handoff => Task.Run(() => handoff.RunAsync(work)));

    /// <summary><see cref="Task.WhenAll(Task[])"/>. The calls that the tasks come from count as waited for.</summary>
    public static Task WhenAll(params Task[] tasks) => Task.WhenAll(tasks);

    /// <inheritdoc cref="WhenAll(Task[])"/>
    public static Task<T[]> WhenAll<T>(params Task<T>[] tasks) => Task.WhenAll(tasks);

    /// <summary>Waits for two tasks with results of different types.</summary>
    public static async Task<(T1, T2)> WhenAll<T1, T2>(Task<T1> first, Task<T2> second)
    {
        await Task.WhenAll(first, second).ConfigureAwait(false);
        return (await first.ConfigureAwait(false), await second.ConfigureAwait(false));
    }

    /// <summary>Waits for three tasks with results of different types.</summary>
    public static async Task<(T1, T2, T3)> WhenAll<T1, T2, T3>(Task<T1> first, Task<T2> second, Task<T3> third)
    {
        await Task.WhenAll(first, second, third).ConfigureAwait(false);
        return (await first.ConfigureAwait(false), await second.ConfigureAwait(false),
            await third.ConfigureAwait(false));
    }

    /// <summary><see cref="Parallel.ForEach{T}(IEnumerable{T}, Action{T})"/> as part of the open call.</summary>
    public static void ForEach<T>(IEnumerable<T> source, Action<T> body, ParallelOptions? options = null)
    {
        Handoff handoff = Propagate();
        try
        {
            Parallel.ForEach(source, options ?? new ParallelOptions(), item => handoff.Run(() => body(item)));
        }
        finally
        {
            handoff.Join();
        }
    }

    /// <summary><see cref="Parallel.ForEachAsync{T}(IEnumerable{T}, Func{T, CancellationToken, ValueTask})"/>
    /// as part of the open call.</summary>
    public static Work ForEachAsync<T>(IEnumerable<T> source, Func<T, CancellationToken, ValueTask> body,
        ParallelOptions? options = null) =>
        Work.Start(handoff => Parallel.ForEachAsync(source, options ?? new ParallelOptions(),
            (item, token) => handoff.InContext(() => body(item, token))));

    /// <summary>Settings to start the collection with.</summary>
    public static Settings Configure() => new();

    /// <summary>
    /// Writes everything recorded until now, and returns the path. It also happens when the
    /// program ends. Returns null when nothing is recorded in this process.
    /// </summary>
    public static string? Flush() => Collector.Flush();

    /// <summary>Runs the command <c>spanscope report</c> with these arguments.</summary>
    /// <returns>The path of the report.</returns>
    public static string Report(params string[] arguments)
    {
        var outcome = Engine.Report(arguments);
        return outcome.Success
            ? outcome.Output.Trim()
            : throw new InvalidOperationException(outcome.Errors.Trim());
    }
}
