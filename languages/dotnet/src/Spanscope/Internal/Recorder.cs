using System;
using System.Buffers.Binary;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Threading;

namespace GNP50.Spanscope.Internal;

/// <summary>
/// A lock for what one thread takes all the time and others rarely: a tenth of the time of
/// <see cref="Lock"/> matters in every call. Not reentrant.
/// </summary>
internal sealed class Gate
{
    private int _isHeld;

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    public Held Enter()
    {
        if (Interlocked.CompareExchange(ref _isHeld, 1, 0) != 0)
        {
            Wait();
        }
        return new Held(this);
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private void Wait()
    {
        var spin = new SpinWait();
        while (Interlocked.CompareExchange(ref _isHeld, 1, 0) != 0)
        {
            spin.SpinOnce();
        }
    }

    public readonly ref struct Held(Gate gate)
    {
        public void Dispose() => Volatile.Write(ref gate._isHeld, 0);
    }
}

/// <summary>
/// The block of events of one thread. Only its thread writes; others may hand it over, so
/// every method needs <see cref="Gate"/>.
/// </summary>
internal sealed class Recorder
{
    private const int BlockSize = 64 << 10;
    private const int Size = Wire.RecordSize;
    private static long _recorders;

    public readonly Gate Gate = new();
    private readonly string? _name;
    private byte[] _block = GC.AllocateUninitializedArray<byte>(BlockSize, pinned: true);
    private int _at;
    private long _lastId;
    private long _generation;
    private int _track = -1;
    private readonly bool _isApart;

    /// <summary>One that is apart keeps its block, to measure what tracing costs.</summary>
    public Recorder(string? name, bool isApart = false)
    {
        _name = name;
        _isApart = isApart;
        // Of the number of a call, the upper bits name the recorder.
        _lastId = Interlocked.Increment(ref _recorders) << 40;
    }

    public long Generation => Volatile.Read(ref _generation);

    public uint? Track => _track < 0 ? null : (uint)_track;

    /// <summary>The caller holds the gate.</summary>
    public long NewId() => ++_lastId;

    public void Submit()
    {
        int length = _at;
        _at = 0;
        _generation++;
        if (_isApart || length == 0)
        {
            return;
        }
        try
        {
            if (_track < 0)
            {
                _track = (int)Engine.OpenTrack(_name);
            }
            Engine.Submit((uint)_track, _block, length);
        }
        catch (Exception)
        {
            Engine.Lose(length / Size);
        }
    }

    /// <summary>Makes sure that everything up to <paramref name="generation"/> is known to the engine.</summary>
    public void Deliver(long generation)
    {
        using (Gate.Enter())
        {
            if (_generation == generation)
            {
                Submit();
            }
        }
    }

    public void Close()
    {
        Submit();
        if (_track >= 0)
        {
            Engine.CloseTrack((uint)_track);
        }
    }

    [MethodImpl(MethodImplOptions.AggressiveOptimization)]
    public void Put(int head, uint site, long call, long value, long time)
    {
        if (_at + Size > _block.Length)
        {
            MakeRoom(call);
        }
        ref byte to = ref Unsafe.Add(ref MemoryMarshal.GetArrayDataReference(_block), _at);
        ulong first = (uint)head | (ulong)site << 32;
        Unsafe.WriteUnaligned(ref to, BitConverter.IsLittleEndian ? first : BinaryPrimitives.ReverseEndianness(first));
        Unsafe.WriteUnaligned(ref Unsafe.Add(ref to, 8), call);
        Unsafe.WriteUnaligned(ref Unsafe.Add(ref to, 16), value);
        Unsafe.WriteUnaligned(ref Unsafe.Add(ref to, 24), time);
        _at += Size;
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private void MakeRoom(long call)
    {
        long start = Clock.Now();
        Submit();
        long end = Clock.Now();
        // Handing over is no work of the function that filled the block.
        if (end > start && call != 0)
        {
            Put(Wire.KindOverhead, 0, call, end - start, end);
        }
    }

    public void Payload(int head, uint site, long call, ReadOnlySpan<byte> content)
    {
        int size = Size + (content.Length + Size - 1) / Size * Size;
        if (_at + size > _block.Length)
        {
            MakeRoom(call);
        }
        byte[]? usual = null;
        if (_at + size > _block.Length)
        {
            Submit();
            usual = _block;
            _block = GC.AllocateUninitializedArray<byte>(size, pinned: true);
        }
        Put(head | Wire.FlagPayload << 8, site, call, content.Length, Clock.Now());
        content.CopyTo(_block.AsSpan(_at));
        _block.AsSpan(_at + content.Length, size - Size - content.Length).Clear();
        _at += size - Size;
        if (usual != null)
        {
            Submit();
            _block = usual;
        }
    }

    /// <summary>Time that calls take in the kept block, from start to end.</summary>
    public long Inside()
    {
        long sum = 0, started = 0;
        for (int record = 0; record < _at; record += Size)
        {
            long time = BitConverter.ToInt64(_block, record + 24);
            if (_block[record] == Wire.KindStart)
            {
                started = time;
            }
            else if (_block[record] == Wire.KindEnd)
            {
                sum += time - started;
            }
        }
        return sum;
    }

    public void Forget() => _at = 0;
}
