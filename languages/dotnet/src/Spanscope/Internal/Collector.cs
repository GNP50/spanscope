using System;
using System.Collections.Concurrent;
using System.IO;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Text.RegularExpressions;
using uniffi.spanscope_ffi;

namespace GNP50.Spanscope.Internal;

/// <summary>Starts the collection, registers places and names, and writes the profile.</summary>
internal static class Collector
{
    public const string Version = "0.1.0";

    /// <summary>False with SPANSCOPE_ENABLED=0. Then nothing is loaded or recorded.</summary>
    public static readonly bool IsEnabled = !Regex.IsMatch(
        Environment.GetEnvironmentVariable("SPANSCOPE_ENABLED") ?? "", @"^\s*(0|false|off)\s*$", RegexOptions.IgnoreCase);

    public static volatile bool IsCollecting;
    private static volatile bool _hasStarted = !IsEnabled;
    private static readonly object Starting = new();
    private static readonly ConcurrentDictionary<string, long> Names = new();
    private static int _hasMeasured;

    /// <summary>Whether events are recorded. Starts that at the first call.</summary>
    public static bool IsReady() => IsCollecting || (!_hasStarted && Begin());

    [MethodImpl(MethodImplOptions.NoInlining)]
    private static bool Begin()
    {
        try
        {
            Start(new Config(), autoFlush: true);
        }
        catch (Exception error)
        {
            Warn($"{Message(error)}; the program runs without a profile");
        }
        return IsCollecting;
    }

    private static string Message(Exception error)
    {
        while (error is TypeInitializationException && error.InnerException != null)
        {
            error = error.InnerException;
        }
        return error is DllNotFoundException ? "could not load the library spanscope_ffi" : error.Message;
    }

    /// <summary>Tells the person who runs the program.</summary>
    public static void Warn(string message) => Console.Error.WriteLine($"spanscope: {message}");

    /// <summary>Begins the collection. Returns false when it had begun before.</summary>
    public static bool Start(Config config, bool autoFlush)
    {
        lock (Starting)
        {
            if (_hasStarted)
            {
                return !IsEnabled;
            }
            try
            {
                if (Engine.ContractVersion() != Wire.ContractVersion)
                {
                    throw new InvalidOperationException("the library has another version of the event format");
                }
                config = config with
                {
                    Program = config.Program ?? Assembly.GetEntryAssembly()?.GetName().Name ?? "dotnet",
                    OriginNs = Clock.IsFake ? 0 : (ulong)Clock.Now(),
                };
                Engine.Start(config, new uniffi.spanscope_ffi.Runtime("csharp", Environment.Version.ToString(),
                    "spanscope-csharp", Version, Parallelism.Threads));
            }
            finally
            {
                _hasStarted = true;
            }
            if (!Clock.IsFake)
            {
                Calibration.Run();
                _hasMeasured = 0;
            }
            if (autoFlush)
            {
                AppDomain.CurrentDomain.ProcessExit += (_, _) => FlushAtEnd();
                AppDomain.CurrentDomain.UnhandledException += (_, _) => FlushAtEnd();
            }
            IsCollecting = true;
            return true;
        }
    }

    private static bool _hasFlushedAtEnd;

    private static void FlushAtEnd()
    {
        if (_hasFlushedAtEnd)
        {
            return;
        }
        _hasFlushedAtEnd = true;
        if (_hasMeasured == 0)
        {
            Warn("no call was measured; [Trace] needs the build step of the package spanscope-csharp");
        }
        try
        {
            Flush();
        }
        catch (Exception error)
        {
            Warn($"could not write the profile: {error.Message}");
        }
    }

    /// <summary>Writes everything recorded until now, or returns null without a collection.</summary>
    public static string? Flush()
    {
        if (!IsReady())
        {
            return null;
        }
        Local.SubmitAll();
        return Engine.Flush(Local.Existing?.Recorder.Track, Clock.Now());
    }

    /// <summary>The number of a place in the code, or -1 when it was refused.</summary>
    public static long Site(string name, string file, int line, string[]? tags)
    {
        _hasMeasured = 1;
        try
        {
            return Engine.Site(name, file, line, tags ?? []);
        }
        catch (SpanscopeException)
        {
            return -1;
        }
    }

    /// <summary>The number of the name of a metric, a datum, or a cache, or -1.</summary>
    public static long Name(string text) => Names.GetOrAdd(text, static text =>
    {
        try
        {
            return Engine.Intern(text);
        }
        catch (SpanscopeException)
        {
            return -1;
        }
    });
}
