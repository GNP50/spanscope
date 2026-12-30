using System;
using System.Collections.Generic;
using GNP50.Spanscope.Internal;

namespace GNP50.Spanscope;

/// <summary>An open block; disposing it ends it. It does not allocate.</summary>
public ref struct Block
{
    private readonly Local? _local;
    private readonly long _id;
    private readonly int _depth;
    private bool _isFailed;

    internal Block(Local local, long id, int depth)
    {
        _local = local;
        _id = id;
        _depth = depth;
    }

    private readonly Data? Data
    {
        get
        {
            if (_local == null || _depth >= _local.Depth || _local.Stack[_depth].Id != _id)
            {
                return null;
            }
            return _local.Stack[_depth].Data ??= new Data();
        }
    }

    /// <summary>Tells how large the input is, to see how the time grows with it.</summary>
    public readonly Block Size(long size)
    {
        if (_local != null)
        {
            Internal.Data.Event(_id, Wire.KindSize, 0, Math.Max(size, 0));
        }
        return this;
    }

    /// <summary>
    /// Compares the calls by these values, to see whether a cache would help. Name everything
    /// that the result depends on. With <see cref="Result"/> the results are compared as well.
    /// </summary>
    public readonly Block Arguments(params object?[] values)
    {
        using var held = Allocations.Hold(Local.Current);
        if (Data is { } data)
        {
            Internal.Data.Arguments(_id, data, values, false);
        }
        return this;
    }

    /// <summary>A value that the block reads, to see which calls could run at the same time.</summary>
    public readonly Block Reads(string name, object? value) => Flow(new Datum(name, value, true, false));

    /// <summary>A value that the block fills or replaces; it is read again at the end.</summary>
    public readonly Block Writes(string name, object? value) => Flow(new Datum(name, value, false, true));

    /// <summary>A value that the block reads and changes.</summary>
    public readonly Block Updates(string name, object? value) => Flow(new Datum(name, value, true, true));

    private readonly Block Flow(Datum datum)
    {
        using var held = Allocations.Hold(Local.Current);
        Data?.Flow(_id, new List<Datum> { datum });
        return this;
    }

    /// <summary>Records whether the block changes this object, and which fields.</summary>
    public readonly Block Track(object value)
    {
        using var held = Allocations.Hold(Local.Current);
        if (value != null)
        {
            Data?.Track(_id, value);
        }
        return this;
    }

    /// <summary>Returns its argument, which is the result of the block.</summary>
    public readonly T Result<T>(T value)
    {
        using var held = Allocations.Hold(Local.Current);
        Data?.Result(value);
        return value;
    }

    /// <summary>The block ends with an exception.</summary>
    public void Fail() => _isFailed = true;

    /// <summary>Ends the block, once.</summary>
    public readonly void Dispose()
    {
        if (_local != null)
        {
            Tracer.Exit(_local, _id, _depth, _isFailed);
        }
    }
}

/// <summary>An open block that may contain <c>await</c>.</summary>
public struct AsyncBlock : IDisposable
{
    private readonly AsyncFrame? _frame;
    private readonly Origin? _before;
    internal AsyncBlock(AsyncFrame frame, Origin? before)
    {
        _frame = frame;
        _before = before;
    }

    /// <summary>The block ends with an exception.</summary>
    public readonly void Fail()
    {
        if (_frame != null)
        {
            _frame.IsFailed = true;
        }
    }

    /// <summary>Ends the block, once.</summary>
    public readonly void Dispose()
    {
        if (_frame != null)
        {
            Tracer.EndBlock(Local.Current, _frame, _frame.IsFailed);
            Tracer.Context.Value = _before;
        }
    }
}
