using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Threading.Tasks;
using GNP50.Spanscope.Internal;

namespace GNP50.Spanscope.Weaving;

/// <summary>A method that the build has changed. Not for use in programs.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public sealed class Place
{
    private readonly string _name;
    private readonly string _file;
    private readonly int _line;
    private readonly RuntimeMethodHandle _method;
    private readonly RuntimeTypeHandle _type;
    private long _site = long.MinValue;
    private Declared? _declared;
    /// <summary>Filled before the method can run.</summary>
    internal readonly List<Access> Accesses = [];

    /// <summary>Called by the changed code, once for each method.</summary>
    public Place(string name, string file, int line, RuntimeMethodHandle method, RuntimeTypeHandle type)
    {
        _name = name;
        _file = file;
        _line = line;
        _method = method;
        _type = type;
    }

    /// <summary>Called by the changed code for each place that reaches a field of a tracked argument.</summary>
    public void Access(int argument, string path, int how, int line) =>
        Accesses.Add(new Access(argument, path, how, line));

    internal Declared Options => _declared ??= Declared.Of(_name, MethodBase.GetMethodFromHandle(_method, _type)!);

    internal long Site
    {
        get
        {
            if (_site == long.MinValue)
            {
                TraceAttribute? mark = Options.Mark;
                _site = Collector.Site(mark?.Name ?? _name, _file, _line, mark?.Tags);
            }
            return _site;
        }
    }
}

/// <summary>What <see cref="TraceAttribute"/> says, in the form that each call needs.</summary>
internal sealed class Declared
{
    public TraceAttribute? Mark;
    private Path? _size;
    private Path[] _key = [];
    private Path[] _track = [];
    private readonly List<(Path Path, bool IsRead, bool IsWritten)> _data = [];
    private int[] _arguments = [];

    public bool IsProbing => Mark is { MemoProbe: true } || _key.Length > 0;

    public static Declared Of(string name, MethodBase method)
    {
        var mark = method.GetCustomAttribute<TraceAttribute>();
        var found = new Declared { Mark = mark };
        if (mark == null)
        {
            return found;
        }
        ParameterInfo[] parameters = method.GetParameters();
        var names = new string[parameters.Length];
        var key = new List<int>();
        for (int at = 0; at < parameters.Length; at++)
        {
            names[at] = parameters[at].Name ?? $"argument{at}";
            // A token to cancel with is no part of what the function computes.
            if (parameters[at].ParameterType != typeof(System.Threading.CancellationToken))
            {
                key.Add(at + 1);
            }
        }
        found._arguments = [.. key];
        Path Named(string text) => new(name, text, names, method);
        found._size = mark.Size == null ? null : Named(mark.Size);
        found._key = Array.ConvertAll(mark.Key ?? [], Named);
        found._track = Array.ConvertAll(mark.Track ?? [], Named);
        var reads = new List<string>(mark.Reads ?? []);
        var writes = new List<string>(mark.Writes ?? []);
        if (mark.Flow && reads.Count == 0 && writes.Count == 0)
        {
            reads.AddRange(names);
        }
        foreach (string one in reads)
        {
            found._data.Add((Named(one), true, writes.Contains(one)));
        }
        foreach (string one in writes)
        {
            if (!reads.Contains(one))
            {
                found._data.Add((Named(one), false, true));
            }
        }
        return found;
    }

    private List<Datum> Read(object?[] values)
    {
        var data = new List<Datum>(_data.Count);
        foreach (var (path, isRead, isWritten) in _data)
        {
            data.Add(new Datum(path.Text, path.In(values), isRead, isWritten));
        }
        return data;
    }

    /// <summary>The first of <paramref name="values"/> is the object, or null in a static method.</summary>
    public void Begin(long call, ref Data? data, object?[] values, List<Access> accesses)
    {
        if (_size != null)
        {
            Data.Event(call, Wire.KindSize, 0, Math.Max(_size.Measure(values), 0));
        }
        if (IsProbing)
        {
            object?[] key = _key.Length > 0
                ? Array.ConvertAll(_key, one => one.In(values))
                : Array.ConvertAll(_arguments, at => values[at]);
            Data.Arguments(call, data ??= new Data(), key, Mark!.ShowArguments);
        }
        if (Mark!.Flow || _data.Count > 0)
        {
            data ??= new Data();
            data.Flow(call, Read(values));
            // The changed code writes `ref` and `out` parameters into the values again.
            data.Refresh = () => Read(values).FindAll(datum => datum.IsWritten);
        }
        if (_track.Length > 0)
        {
            (data ??= new Data()).Track(call, Array.ConvertAll(_track, one => one.In(values)), accesses);
        }
    }

    /// <summary>What a text such as <c>order.Rows</c> names.</summary>
    private sealed class Path
    {
        public readonly string Text;
        private readonly string _method;
        private readonly int _position;
        private readonly string[] _members;

        public Path(string method, string text, string[] parameters, MethodBase target)
        {
            _method = method;
            Text = text;
            string[] steps = text.Split('.');
            int at = Array.IndexOf(parameters, steps[0]);
            _position = at >= 0 ? at + 1 : steps[0] == "this" && !target.IsStatic ? 0 : -1;
            _members = steps[1..];
            if (_position < 0)
            {
                throw Wrong($"no parameter \"{steps[0]}\", there are only {string.Join(", ", parameters)}");
            }
        }

        public object? In(object?[] values)
        {
            object? value = values[_position];
            foreach (string member in _members)
            {
                if (value == null)
                {
                    break;
                }
                const BindingFlags all = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;
                Type type = value.GetType();
                if (type.GetProperty(member, all) is { } property)
                {
                    value = property.GetValue(value);
                }
                else if (type.GetField(member, all) is { } field)
                {
                    value = field.GetValue(value);
                }
                else
                {
                    throw Wrong($"no member \"{member}\" in {type}");
                }
            }
            return value;
        }

        public long Measure(object?[] values) => In(values) switch
        {
            null => 0,
            string text => text.Length,
            System.Collections.ICollection items => items.Count,
            int number => number,
            long number => number,
            uint number => number,
            var other => other.GetType().GetProperty("Count")?.GetValue(other) is int count
                ? count
                : throw Wrong($"Size = \"{Text}\" is a {other.GetType()}, which has no size: name a collection, "
                    + "a text, or a number"),
        };

        private ArgumentException Wrong(string message) => new($"[Trace] on {_method}: {message}");
    }
}

/// <summary>A call of a changed method. Not for use in programs.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public struct Scope
{
    internal Local? Local;
    internal long Id;
    internal int Depth;
    internal AsyncFrame? Frame;
    internal object? Before;
    internal bool IsFailed;
    /// <summary>How often each place that reaches a field of a tracked argument was reached.</summary>
    internal long[]? Counts;
}

/// <summary>What changed methods call. Not for use in programs.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class Hooks
{
    /// <summary>Stands for an argument that cannot be kept, such as a <c>Span</c>.</summary>
    public static readonly object Unreadable = new System.IO.MemoryStream(0);

    /// <summary>Called first by the entry point of the program.</summary>
    public static void Entry() => Local.MainThread = Environment.CurrentManagedThreadId;

    /// <summary>Shared by the helpers that run outside of every measured function.</summary>
    private static readonly AsyncFrame Outside = new() { HasEnded = true };

    /// <summary>Before the code makes what it hands over, which is no work of the program.</summary>
    public static void Hold()
    {
        if (Collector.IsReady())
        {
            Allocations.Hold(Local.Current);
        }
    }

    /// <summary>After it has been handed over.</summary>
    public static void Release()
    {
        if (Local.Existing is { } local)
        {
            Allocations.Release(local);
        }
    }

    // Functions that return without stopping.

    /// <summary>A call begins.</summary>
    public static void Enter(ref Scope scope, Place place, object?[]? values)
    {
        try
        {
            EnterHeld(ref scope, place, values);
        }
        catch when (values != null)
        {
            // A mark is wrong: the changed code will not get to release its hold.
            Release();
            throw;
        }
    }

    private static void EnterHeld(ref Scope scope, Place place, object?[]? values)
    {
        if (!Collector.IsReady() || place.Site is not (>= 0 and var site))
        {
            return;
        }
        Local local = Local.Current;
using var held = Allocations.Hold(local);
        Declared options = place.Options;
        scope.Local = local;
        scope.Id = Tracer.Enter(local, (uint)site, options.Mark?.Root == true, out scope.Depth);
        if (values != null)
        {
            Declare(ref scope, place, options, values, ref local.Stack[scope.Depth].Data);
        }
    }

    private static void Declare(ref Scope scope, Place place, Declared options, object?[] values, ref Data? data)
    {
        try
        {
            options.Begin(scope.Id, ref data, values, place.Accesses);
            scope.Counts = data?.Counts;
        }
        catch
        {
            // A mark that names what does not exist: end the call, and say it.
            scope.IsFailed = true;
            if (scope.Frame == null)
            {
                Exit(ref scope);
            }
            throw;
        }
    }

    /// <summary>The method reached its place number <paramref name="access"/>.</summary>
    public static void Touch(int access, ref Scope scope)
    {
        if (scope.Counts is { } counts)
        {
            counts[access]++;
        }
    }

    /// <summary>The call ends with an exception.</summary>
    public static void Fail(ref Scope scope) => scope.IsFailed = true;

    /// <summary>What the call returns, where the mark compares or follows results.</summary>
    public static void Result(ref Scope scope, object? value)
    {
        if (scope.Local is { } local && scope.Depth < local.Depth && local.Stack[scope.Depth].Id == scope.Id)
        {
            local.Stack[scope.Depth].Data?.Result(value);
        }
    }

    /// <summary>A call ends.</summary>
    public static void Exit(ref Scope scope)
    {
        if (scope.Local is { } local)
        {
            Tracer.Exit(local, scope.Id, scope.Depth, scope.IsFailed);
        }
    }

    // Functions that give a task.

    /// <summary>An asynchronous call begins, and runs until it first waits.</summary>
    public static void EnterAsync(ref Scope scope, Place place, object?[]? values)
    {
        try
        {
            EnterAsyncHeld(ref scope, place, values);
        }
        catch when (values != null)
        {
            // A mark is wrong: the changed code will not get to release its hold.
            Release();
            throw;
        }
    }

    private static void EnterAsyncHeld(ref Scope scope, Place place, object?[]? values)
    {
        if (!Collector.IsReady() || place.Site is not (>= 0 and var site))
        {
            return;
        }
        Local local = Local.Current;
using var held = Allocations.Hold(local);
        Declared options = place.Options;
        scope.Local = local;
        scope.Before = Tracer.Context.Value;
        AsyncFrame frame = Tracer.Begin(local, (uint)site, options.Mark?.Root == true, isSpawned: true);
        frame.IsInline = true;
        scope.Frame = frame;
        scope.Id = frame.Id;
        Tracer.Context.Value = frame;
        local.Pending = frame;
        if (values != null)
        {
            Declare(ref scope, place, options, values, ref frame.Data);
        }
    }

    /// <summary>The method that gives the task returns.</summary>
    public static void ExitAsync(ref Scope scope, object? returned)
    {
        if (scope.Frame is not { } frame)
        {
            return;
        }
        Local local = Local.Current;
using var held = Allocations.Hold(local);
        Tracer.Context.Value = (Origin?)scope.Before;
        bool isUnwoven = local.Pending == frame;
        local.Pending = null;
        if (!frame.HasEnded && isUnwoven)
        {
            // Not a method with `await`: it gives a task that others complete.
            Task? task = returned as Task;
            if (scope.IsFailed || task == null || task.IsCompleted)
            {
                Tracer.End(local, frame, scope.IsFailed || task is { IsFaulted: true } or { IsCanceled: true });
            }
            else
            {
                Tracer.Suspend(local, frame);
                task.ContinueWith(static (done, state) =>
                    Tracer.End(Local.Current, (AsyncFrame)state!, !done.IsCompletedSuccessfully),
                    frame, default, TaskContinuationOptions.ExecuteSynchronously, TaskScheduler.Default);
            }
        }
        frame.IsInline = false;
        if (frame.HasEnded && frame.Done is { } done)
        {
            // It never waited, so its caller has nothing to wait for.
            if (frame.Waiter != null || local.Top == frame.Parent)
            {
                Tracer.Join(done);
            }
            else
            {
                Tracer.Release(done);
            }
        }
    }

    // Steps of `async` methods and iterators.

    /// <summary>A step of a state machine begins.</summary>
    public static void Step(ref object? host) => Step(ref host, hasBlocks: false);

    /// <summary>A step of a method with <c>AsyncSpan</c>, whose blocks stop and go on with it.</summary>
    public static void StepWithBlocks(ref object? host) => Step(ref host, hasBlocks: true);

    private static void Step(ref object? host, bool hasBlocks)
    {
        // A block may be the first that is measured, and needs the steps from the first one.
        if (hasBlocks ? !Collector.IsReady() : !Collector.IsCollecting)
        {
            return;
        }
        Local local = Local.Current;
using var held = Allocations.Hold(local);
        if (host == null)
        {
            if (local.Pending is { } pending)
            {
                host = pending;
                local.Pending = null;
                return;
            }
            // A method without a mark. Inside of a measured function it is a helper of it.
            (long id, AsyncFrame? frame, _) = Tracer.Innermost(local);
            var helper = !hasBlocks && id == 0 && Tracer.Context.Value == null
                ? Outside
                : new AsyncFrame { Origin = frame?.Function ?? frame };
            host = helper;
            if (helper != Outside)
            {
                Tracer.Resume(local, helper);
            }
            return;
        }
        Go(local, (AsyncFrame)host);
    }

    /// <summary>A step of an iterator with a mark begins.</summary>
    public static void StepIterator(ref object? host, Place place, bool isAsync)
    {
        if (host == null)
        {
            if (!Collector.IsReady() || place.Site is not (>= 0 and var site))
            {
                return;
            }
            // The call begins with its first element, below whoever asks for it.
            using var held = Allocations.Hold(Local.Current);
            host = Tracer.Begin(Local.Current, (uint)site, place.Options.Mark?.Root == true, isAsync);
            return;
        }
        Go(Local.Current, (AsyncFrame)host);
    }

    private static void Go(Local local, AsyncFrame frame)
    {
        if (frame == Outside || frame.HasEnded)
        {
            return;
        }
        if (frame.Id != 0)
        {
            Tracer.Resume(local, frame);
            return;
        }
        Tracer.Resume(local, frame);
        // Nobody else runs the function of this helper: it goes on as part of it.
        if (frame.Origin is AsyncFrame { IsRunning: false, HasEnded: false } function)
        {
            frame.HasBorrowed = Tracer.Resume(local, function);
        }
    }

    /// <summary>A step stops: before an <c>await</c>, or between two elements.</summary>
    public static void Suspend(object? host)
    {
        if (host is not AsyncFrame frame || frame == Outside)
        {
            return;
        }
        Local local = Local.Current;
using var held = Allocations.Hold(local);
        if (frame.HasBorrowed)
        {
            frame.HasBorrowed = false;
            Tracer.Suspend(local, (AsyncFrame)frame.Origin!);
        }
        Tracer.Suspend(local, frame);
    }

    /// <summary>The method or iterator is done. Before anyone learns it.</summary>
    public static void Complete(object? host)
    {
        if (host is not AsyncFrame frame || frame == Outside)
        {
            return;
        }
        if (frame.Id == 0)
        {
            Suspend(frame);
        }
        else
        {
            Tracer.End(Local.Current, frame, frame.IsFailed);
        }
    }

    /// <summary>It ends with an exception.</summary>
    public static void Throw(Exception error, object? host)
    {
        if (host is AsyncFrame frame && frame != Outside)
        {
            frame.IsFailed = true;
            Complete(frame);
        }
    }

    /// <summary>An iterator gives an element or says that there are none left.</summary>
    public static void Yield(bool hasElement, object? host)
    {
        if (hasElement)
        {
            Suspend(host);
        }
        else
        {
            Complete(host);
        }
    }

    /// <summary>The result of an asynchronous function, where its mark asks for it.</summary>
    public static void Returned<T>(T value, object? host)
    {
        if (host is AsyncFrame frame)
        {
            frame.Data?.Result(value);
        }
    }
}
