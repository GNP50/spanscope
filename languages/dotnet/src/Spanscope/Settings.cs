using System;
using GNP50.Spanscope.Internal;
using uniffi.spanscope_ffi;

namespace GNP50.Spanscope;

/// <summary>How the profile is written.</summary>
public enum Format
{
    /// <summary>JSON.</summary>
    Json,
    /// <summary>JSON, compressed with gzip.</summary>
    Gzip,
    /// <summary>A summary to read in a terminal.</summary>
    Text,
}

/// <summary>
/// Settings of the collection. What is left out comes from the environment variables
/// <c>SPANSCOPE_*</c>, then from the defaults.
/// </summary>
public sealed class Settings
{
    private Config _config = new();
    private bool _isFlushing = true;

    internal Settings() { }

    private Settings With(Config config)
    {
        _config = config;
        return this;
    }

    /// <summary>The file to write.</summary>
    public Settings Output(string path) => With(_config with { Output = path });

    /// <summary>How it is written.</summary>
    public Settings Format(Format format) => With(_config with { Format = (OutputFormat)format });

    /// <summary>The share of runs to keep, between 0 and 1.</summary>
    public Settings SampleRate(double rate) => With(_config with { SampleRate = rate });

    /// <summary>How many runs are kept with all details.</summary>
    public Settings MaxRoots(int count) => With(_config with { MaxRoots = checked((uint)count) });

    /// <summary>Whether the cost of tracing is taken out of the times of functions.</summary>
    public Settings SubtractOverhead(bool isSubtracted) => With(_config with { SubtractOverhead = isSubtracted });

    /// <summary>Whether an existing file is replaced.</summary>
    public Settings Overwrite(bool isReplaced) => With(_config with { Overwrite = isReplaced });

    /// <summary>The name of the program.</summary>
    public Settings Program(string name) => With(_config with { Program = name });

    /// <summary>The version of the program.</summary>
    public Settings Version(string version) => With(_config with { Version = version });

    /// <summary>The Git revision of the program.</summary>
    public Settings GitSha(string revision) => With(_config with { GitSha = revision });

    /// <summary>Whether the profile is written when the program ends.</summary>
    public Settings AutoFlush(bool isFlushing)
    {
        _isFlushing = isFlushing;
        return this;
    }

    /// <summary>Starts the collection, before the first call.</summary>
    /// <exception cref="InvalidOperationException">It has already started, or a setting is not valid.</exception>
    public void Start()
    {
        bool hasBegun;
        try
        {
            hasBegun = Collector.Start(_config, _isFlushing);
        }
        catch (SpanscopeException error)
        {
            throw new InvalidOperationException(error.Message, error);
        }
        catch (Exception error) when (error is DllNotFoundException or TypeInitializationException)
        {
            Collector.Warn("could not load the library spanscope_ffi; the program runs without a profile");
            return;
        }
        if (!hasBegun)
        {
            throw new InvalidOperationException("spanscope already collects: call Start() before the first span");
        }
    }
}
