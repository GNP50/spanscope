using System;
using System.Diagnostics;
using System.Runtime.CompilerServices;
using System.Threading;

namespace GNP50.Spanscope.Internal;

/// <summary>The time, which tests can control.</summary>
internal static class Clock
{
    public static readonly bool IsFake = Environment.GetEnvironmentVariable("SPANSCOPE_FAKE_CLOCK") != null;

    private static readonly long Frequency = Stopwatch.Frequency;
    private static readonly long Scale = 1_000_000_000 % Frequency == 0 ? 1_000_000_000 / Frequency : 0;
    private static long _fake;

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    public static long Now()
    {
        if (IsFake)
        {
            return Interlocked.Read(ref _fake);
        }
        long ticks = Stopwatch.GetTimestamp();
        return Scale != 0 ? ticks * Scale : (long)((double)ticks * 1_000_000_000 / Frequency);
    }

    /// <summary>Lets time pass in a test.</summary>
    public static void Advance(long nanoseconds)
    {
        if (IsFake)
        {
            Interlocked.Add(ref _fake, nanoseconds);
        }
    }

    /// <summary>Processor time of the process, or -1.</summary>
    public static long Processor()
    {
        if (IsFake || OperatingSystem.IsBrowser() || OperatingSystem.IsIOS() || OperatingSystem.IsTvOS())
        {
            return -1;
        }
        return Environment.CpuUsage.TotalTime.Ticks * 100;
    }
}
