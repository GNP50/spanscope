using System;
using System.Collections.Generic;
using System.Text;

namespace GNP50.Spanscope.Internal;

/// <summary>One value that a call uses.</summary>
internal readonly record struct Datum(string Name, object? Value, bool IsRead, bool IsWritten);

/// <summary>What a call declared, and what is read again when it ends.</summary>
internal sealed class Data
{
    private const int Exit = Wire.FlagExit << 8;
    private const int More = Wire.FlagMore << 8;
    private const int MaxText = 1000;

    private bool _isProbed;
    private List<Datum>? _written;
    private List<object>? _tracked;
    private bool _hasResult;
    private object? _result;

    /// <summary>Reads again what may have changed, when the call ends.</summary>
    public Func<List<Datum>>? Refresh;

    public static void Arguments(long call, Data data, object?[] values, bool isShown)
    {
        using var held = Allocations.Hold(Local.Current);
        long start = Clock.Now();
        data._isProbed = true;
        Encoder? encoder = Encoder.Arguments(values);
        if (encoder == null)
        {
            Event(call, Wire.KindProbeArguments, 0, 0);
        }
        else
        {
            Send(call, Wire.KindProbeArguments, 0, encoder);
            if (isShown)
            {
                var text = new StringBuilder();
                foreach (object? value in values)
                {
                    text.Append(text.Length == 0 ? "" : ", ").Append(Show(value));
                }
                Text(call, Wire.KindProbeText, 0, text.ToString(0, Math.Min(text.Length, MaxText)));
            }
        }
        Worked(call, start);
    }

    private static string Show(object? value) => value switch
    {
        null => "null",
        string text => $"\"{text}\"",
        IFormattable number => number.ToString(null, System.Globalization.CultureInfo.InvariantCulture),
        System.Collections.ICollection items => $"{Encoder.TypeName(value.GetType())} ({items.Count})",
        _ => value.ToString() ?? "",
    };

    public void Flow(long call, List<Datum> data)
    {
        using var held = Allocations.Hold(Local.Current);
        long start = Clock.Now();
        _written ??= [];
        int left = 0;
        foreach (Datum datum in data)
        {
            left += datum.IsRead ? 1 : 0;
        }
        foreach (Datum datum in data)
        {
            if (datum.IsRead)
            {
                Access(call, 0, datum.Name, datum.Value, --left > 0);
            }
            if (datum.IsWritten)
            {
                _written.Add(datum);
            }
        }
        Worked(call, start);
    }

    public void Track(long call, object value)
    {
        using var held = Allocations.Hold(Local.Current);
        long start = Clock.Now();
        (_tracked ??= []).Add(value);
        Tracked(call, 0, value);
        Worked(call, start);
    }

    public void Result(object? value)
    {
        _hasResult = true;
        _result = value;
    }

    public void End(long call, bool isFailed)
    {
        using var held = Allocations.Hold(Local.Current);
        long start = Clock.Now();
        bool isKept = _hasResult && !isFailed;
        if (_isProbed && isKept && Encoder.Encode(_result) is { } encoder)
        {
            Send(call, Wire.KindProbeResult, 0, encoder);
        }
        if (_written != null)
        {
            if (Refresh != null)
            {
                _written = Refresh();
            }
            int left = _written.Count + (isKept ? 1 : 0);
            foreach (Datum datum in _written)
            {
                Access(call, Exit, datum.Name, datum.Value, --left > 0);
            }
            if (isKept)
            {
                Access(call, Exit, "result", _result, false);
            }
        }
        if (_tracked != null)
        {
            foreach (object value in _tracked)
            {
                Tracked(call, Exit, value);
            }
        }
        Worked(call, start);
    }

    private static void Access(long call, int flags, string name, object? value, bool hasMore)
    {
        long id = Collector.Name(name);
        if (id >= 0)
        {
            Send(call, Wire.KindFlow | flags | (hasMore ? More : 0), (uint)id, Encoder.Datum(value));
        }
    }

    private static void Tracked(long call, int flags, object value)
    {
        if (Encoder.Encode(value, isTracking: true) is { } encoder)
        {
            Send(call, Wire.KindTrack | flags, 0, encoder);
        }
    }

    private static void Send(long call, int head, uint site, Encoder encoder)
    {
        Recorder recorder = Local.Current.Recorder;
        using (recorder.Gate.Enter())
        {
            recorder.Payload(head, site, call, encoder.Bytes);
        }
    }

    public static void Text(long call, int kind, uint site, string text)
    {
        using var held = Allocations.Hold(Local.Current);
        Recorder recorder = Local.Current.Recorder;
        byte[] content = Encoding.UTF8.GetBytes(text);
        using (recorder.Gate.Enter())
        {
            recorder.Payload(kind, site, call, content);
        }
    }

    public static void Event(long call, int kind, uint site, long value)
    {
        using var held = Allocations.Hold(Local.Current);
        Recorder recorder = Local.Current.Recorder;
        using (recorder.Gate.Enter())
        {
            recorder.Put(kind, site, call, value, Clock.Now());
        }
    }

    /// <summary>Reading data took the time since <paramref name="start"/>, which is no work of the call.</summary>
    private static void Worked(long call, long start)
    {
        long spent = Clock.Now() - start;
        if (spent > 0)
        {
            Event(call, Wire.KindOverhead, 0, spent);
        }
    }
}
