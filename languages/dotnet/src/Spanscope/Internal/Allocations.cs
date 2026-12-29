using System;
using System.Runtime.CompilerServices;

namespace GNP50.Spanscope.Internal;

/// <summary>
/// Counts the bytes that the calls allocate, with the counter that .NET keeps for each thread.
/// What spanscope allocates is left out: everything of its own runs while it holds. The counter
/// is read at the start, for what the program has allocated since the last time, and again at
/// the end, to forget what happened in between.
/// </summary>
internal static class Allocations
{
    /// <summary>Work of spanscope begins on this thread. It ends when the result is disposed.</summary>
    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    public static Held Hold(Local local)
    {
        if (local.Holds++ == 0 && local.Depth > 0)
        {
            Record(local);
        }
        return new Held(local);
    }

    /// <summary>Ends it, for code that did not keep what <see cref="Hold"/> returned.</summary>
    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    public static void Release(Local local)
    {
        // Without an open call nobody asks, and the next call begins with a hold.
        if (local.Holds > 0 && --local.Holds == 0 && local.Depth > 0)
        {
            local.Counted = GC.GetAllocatedBytesForCurrentThread();
        }
    }

    private static void Record(Local local)
    {
        long bytes = GC.GetAllocatedBytesForCurrentThread() - local.Counted;
        // The first one also tells that bytes are counted at all.
        if (bytes <= 0 && local.HasCounted)
        {
            return;
        }
        local.HasCounted = true;
        Recorder recorder = local.Recorder;
        using (recorder.Gate.Enter())
        {
            recorder.Put(Wire.KindAllocated, 0, 0, Math.Max(bytes, 0), 0);
        }
    }

    public readonly ref struct Held(Local local)
    {
        public void Dispose() => Release(local);
    }
}
