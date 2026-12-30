using System;
using System.Collections.Generic;
using System.Runtime.CompilerServices;
using System.Threading;

namespace GNP50.Spanscope.Internal;

/// <summary>What a thread knows about its open calls.</summary>
internal sealed class Local
{
    [ThreadStatic] private static Local? _current;

    private static readonly List<Local> All = [];
    private static int _nextCheck = 64;

    public Recorder Recorder;
    public Entry[] Stack = new Entry[64];
    public int Depth;
    /// <summary>Handed from a woven asynchronous function to its first step.</summary>
    public AsyncFrame? Pending;
    /// <summary>Fields of <see cref="Allocations"/>.</summary>
    public long Counted;
    public int Holds;
    public bool HasCounted;
    private readonly WeakReference<Thread>? _thread;

    private Local(Recorder recorder, Thread? thread)
    {
        Recorder = recorder;
        _thread = thread == null ? null : new WeakReference<Thread>(thread);
    }

    public static Local Current
    {
        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        get => _current ?? Create();
    }

    public static Local? Existing => _current;

    /// <summary>Replaces the one of this thread with one that records apart.</summary>
    public static Local? Replace(Local? local)
    {
        Local? before = _current;
        _current = local;
        return before;
    }

    /// <summary>A program that the build has not changed has it on the first thread.</summary>
    public static int MainThread { get; set; } = 1;

    public static Local Apart() => new(new Recorder(null, isApart: true), null);

    [MethodImpl(MethodImplOptions.NoInlining)]
    private static Local Create()
    {
        Thread thread = Thread.CurrentThread;
        bool isMain = thread.ManagedThreadId == MainThread;
        var local = new Local(new Recorder(isMain ? "main" : thread.Name), thread);
        lock (All)
        {
            if (All.Count >= _nextCheck)
            {
                CloseEnded();
                _nextCheck = Math.Max(64, 2 * All.Count);
            }
            All.Add(local);
        }
        return _current = local;
    }

    private static void CloseEnded()
    {
        All.RemoveAll(local =>
        {
            if (local._thread != null && local._thread.TryGetTarget(out Thread? thread) && thread.IsAlive)
            {
                return false;
            }
            using (local.Recorder.Gate.Enter())
            {
                local.Recorder.Close();
            }
            return true;
        });
    }

    public static void SubmitAll()
    {
        Local[] all;
        lock (All)
        {
            CloseEnded();
            all = [.. All];
        }
        foreach (Local local in all)
        {
            using (local.Recorder.Gate.Enter())
            {
                local.Recorder.Submit();
            }
        }
    }

    /// <summary>The number of the innermost open call of this thread, or 0.</summary>
    public long Top => Depth == 0 ? 0 : Stack[Depth - 1].Id;

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    public ref Entry Push()
    {
        if (Depth == Stack.Length)
        {
            Array.Resize(ref Stack, 2 * Depth);
        }
        ref Entry entry = ref Stack[Depth++];
        entry = default;
        return ref entry;
    }
}
