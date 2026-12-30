using System;
using System.Collections.Generic;
using System.Diagnostics.CodeAnalysis;
using System.Threading;
using GNP50.Spanscope.Internal;

namespace GNP50.Spanscope;

/// <summary>A stored result differs from a new one: the function depends on something else.</summary>
public sealed class VerifyException(string name) : InvalidOperationException(
    $"{name} returned another result for the same key: it depends on something that is not part of the key");

/// <summary>Counters of a cache. Bytes are estimated, and only counted with a limit.</summary>
public readonly record struct MemoStats(long Hits, long Misses, long Inserts, long Evictions, long Bypasses,
    long VerifyFailures, long Entries, long Bytes);

/// <summary>
/// Keeps the results of a function that depends only on its key:
/// <c>costs.Get(() =&gt; LookUp(country, weight), country, weight)</c>. The parts of the key are
/// compared by their content. Callers share the stored result, and no lock is held while the
/// function runs. Works with and without a profile.
/// </summary>
public sealed class Memo<T>(string name, int maxEntries = int.MaxValue, long maxBytes = long.MaxValue,
    bool clearWhenFull = false, string? toggle = null, bool verify = false, string? verifyVariable = null,
    bool keepNull = false)
{
    private const int Hit = 0;
    private const int Miss = 1;
    private const int Insert = 2;
    private const int Eviction = 3;
    private const int Bypass = 4;
    private const int VerifyFailure = 5;
    private const int Entries = 6;
    private const int Size = 7;

    private sealed class Content : IEqualityComparer<byte[]>
    {
        public bool Equals(byte[]? first, byte[]? second) => first.AsSpan().SequenceEqual(second);

        public int GetHashCode(byte[] bytes)
        {
            var hash = new HashCode();
            hash.AddBytes(bytes);
            return hash.ToHashCode();
        }
    }

    private readonly Dictionary<byte[], (T Result, long Size)> _results = new(new Content());
    private readonly long[] _counts = new long[6];
    private long _bytes;

    /// <summary>Returns the stored result for a key, or computes it. An exception is not stored.</summary>
    /// <exception cref="ArgumentException">A part of the key cannot be compared by its content.</exception>
    [RequiresUnreferencedCode("Keys are compared by the members that reflection finds; trimming removes "
        + "members, and two different objects can then pass for the same key.")]
    public T Get(Func<T> work, params object?[] key)
    {
        if (toggle != null && Environment.GetEnvironmentVariable(toggle) == "0")
        {
            Count(Bypass, 1);
            Tell("bypass");
            return work();
        }
        byte[] known;
        bool isFound;
        (T Result, long Size) found;
        using (Allocations.Hold(Local.Current))
        {
            Encoder encoder = Encoder.Arguments(key) ?? throw new ArgumentException(
                $"{name}: a part of the key cannot be compared by its content. Name only what the result depends on");
            known = encoder.Bytes.ToArray();
            lock (_results)
            {
                isFound = _results.TryGetValue(known, out found);
            }
        }
        if (isFound)
        {
            Count(Hit, 1);
            Tell("hit");
            if (verify || (verifyVariable != null && Environment.GetEnvironmentVariable(verifyVariable) == "1"))
            {
                Verify(found.Result, work());
            }
            return found.Result;
        }
        Count(Miss, 1);
        Tell("miss");
        T result = work();
        return result == null && !keepNull ? result : Store(known, result);
    }

    private void Verify(T stored, T again)
    {
        using var held = Allocations.Hold(Local.Current);
        Encoder? first = Encoder.Encode(stored);
        bool isSame = first == null || Encoder.Encode(again) is not { } second
            ? Equals(stored, again)
            : first.Bytes.SequenceEqual(second.Bytes);
        if (!isSame)
        {
            Count(VerifyFailure, 1);
            throw new VerifyException(name);
        }
    }

    private T Store(byte[] key, T result)
    {
        using var held = Allocations.Hold(Local.Current);
        long size = 0;
        if (maxBytes != long.MaxValue)
        {
            size = key.Length + (Encoder.Encode(result)?.Bytes.Length ?? 64);
        }
        long dropped = 0;
        long entries, total;
        lock (_results)
        {
            if (_results.TryGetValue(key, out var known))
            {
                // Another thread was faster. Everybody gets the same object.
                return known.Result;
            }
            if (_results.Count >= maxEntries || _bytes + size > maxBytes)
            {
                if (!clearWhenFull || size > maxBytes || maxEntries == 0)
                {
                    return result;
                }
                dropped = _results.Count;
                _results.Clear();
                _bytes = 0;
            }
            _results[key] = (result, size);
            _bytes += size;
            entries = _results.Count;
            total = _bytes;
        }
        if (dropped > 0)
        {
            Count(Eviction, dropped);
        }
        Count(Insert, 1);
        Report(Entries, entries);
        Report(Size, total);
        return result;
    }

    private void Count(int operation, long amount)
    {
        Interlocked.Add(ref _counts[operation], amount);
        Report(operation, amount);
    }

    private void Report(int operation, long amount)
    {
        if (!Collector.IsReady())
        {
            return;
        }
        using var held = Allocations.Hold(Local.Current);
        if (Collector.Name(name) is >= 0 and var id)
        {
            // Caches belong to no call: the number of the call says what happened.
            Data.Event(operation, Wire.KindMemo, (uint)id, amount);
        }
    }

    /// <summary>Tells the run whether it needed the function.</summary>
    private void Tell(string what)
    {
        using var held = Allocations.Hold(Local.Current);
        Spanscope.Attribute("memo." + name, what);
    }

    /// <summary>What happened until now.</summary>
    public MemoStats Stats()
    {
        lock (_results)
        {
            return new MemoStats(Interlocked.Read(ref _counts[Hit]), Interlocked.Read(ref _counts[Miss]),
                Interlocked.Read(ref _counts[Insert]), Interlocked.Read(ref _counts[Eviction]),
                Interlocked.Read(ref _counts[Bypass]), Interlocked.Read(ref _counts[VerifyFailure]),
                _results.Count, _bytes);
        }
    }

    /// <summary>Forgets all results, and returns how many there were.</summary>
    public int Clear()
    {
        int dropped;
        lock (_results)
        {
            dropped = _results.Count;
            _results.Clear();
            _bytes = 0;
        }
        Report(Entries, 0);
        Report(Size, 0);
        return dropped;
    }
}
