using System.Collections.Generic;

namespace GNP50.Spanscope.Internal;

/// <summary>What work that starts elsewhere belongs to. It travels with the async context.</summary>
internal abstract class Origin;

/// <summary>Work that was announced for the call <see cref="Parent"/>.</summary>
internal sealed class Fork : Origin
{
    public long Id;
    public long Parent;
    /// <summary>The asynchronous function that will wait, if it is one.</summary>
    public AsyncFrame? Waiter;
    public Recorder? From;
    public long FromGeneration;
    /// <summary>Where the work ended last.</summary>
    public Recorder? End;
    public long EndGeneration;
    public int Attached;
    public bool IsReleased;
}

/// <summary>
/// A call that can stop and go on: an asynchronous function, an iterator, or a block in
/// one. Without a number it stands for a function that is not measured but has such blocks.
/// </summary>
internal sealed class AsyncFrame : Origin
{
    public long Id;
    public bool IsRoot;
    /// <summary>The language does not show when it runs.</summary>
    public bool IsDetached;
    public bool IsFailed;
    public volatile bool HasEnded;
    public bool IsRunning;
    /// <summary>Still inside the call that created it.</summary>
    public bool IsInline;
    /// <summary>The function that this block is part of, or null for a function.</summary>
    public AsyncFrame? Function;
    /// <summary>Its open blocks, outermost first.</summary>
    public List<AsyncFrame>? Blocks;
    /// <summary>The function that waits for this one.</summary>
    public AsyncFrame? Waiter;
    /// <summary>The announced work that it is part of, or for a helper the function it was called in.</summary>
    public Origin? Origin;
    /// <summary>Set at its end, for the caller that waits.</summary>
    public Fork? Done;
    /// <summary>A helper without a number lets its function run.</summary>
    public bool HasBorrowed;
    /// <summary>The call that started it.</summary>
    public long Parent;
    public long Spawn;
    public long Attachment;
    /// <summary>Work that has ended and that this function has waited for when it goes on.</summary>
    public List<Fork>? Ended;
    public Recorder? Last;
    public long LastGeneration;
    public Data? Data;
}

/// <summary>One open call on the stack of a thread.</summary>
internal struct Entry
{
    /// <summary>What calls started now name as their parent.</summary>
    public long Id;
    public bool IsRoot;
    /// <summary>Set for an asynchronous call that runs here.</summary>
    public AsyncFrame? Frame;
    public Data? Data;
    /// <summary>The work of another call that ends with this entry.</summary>
    public Fork? Fork;
    public long Attachment;
}
