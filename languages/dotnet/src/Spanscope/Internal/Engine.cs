using System;
using System.Runtime.InteropServices;
using uniffi.spanscope_ffi;

namespace GNP50.Spanscope.Internal;

/// <summary>The only place that talks to the generated code.</summary>
internal static class Engine
{
    public static uint ContractVersion() => SpanscopeFfiMethods.ContractVersion();

    public static void Start(Config config, uniffi.spanscope_ffi.Runtime runtime) =>
        SpanscopeFfiMethods.Start(config, runtime);

    public static uint Site(string name, string file, int line, string[] tags) =>
        SpanscopeFfiMethods.Site(name, file, (uint)Math.Max(line, 0), tags);

    public static uint Intern(string text) => SpanscopeFfiMethods.Intern(text);

    public static uint OpenTrack(string? name) => SpanscopeFfiMethods.TrackOpen(name);

    public static void CloseTrack(uint track)
    {
        try
        {
            SpanscopeFfiMethods.TrackClose(track);
        }
        catch (Exception)
        {
            // It is closed.
        }
    }

    /// <summary>Hands over the start of a pinned block, which nobody changes until this returns.</summary>
    public static void Submit(uint track, byte[] block, int length) =>
        SpanscopeFfiMethods.SubmitAt(track,
            (ulong)Marshal.UnsafeAddrOfPinnedArrayElement(block, 0).ToInt64(), (ulong)length);

    public static void Lose(int events) => SpanscopeFfiMethods.Lose((ulong)events);

    public static void Calibrate(long inner, long outer) =>
        SpanscopeFfiMethods.Calibrate((ulong)inner, (ulong)outer, (ulong)inner, (ulong)outer);

    public static string Flush(uint? current, long now) => SpanscopeFfiMethods.Flush(current, (ulong)now);

    public static ReportOutcome Report(string[] options) => SpanscopeFfiMethods.Report(options);
}
