using System;
using System.Collections.Generic;
using System.Runtime.CompilerServices;
using System.Threading;

namespace GNP50.Spanscope.Internal;

/// <summary>
/// The open calls and their events. A synchronous call lives on the stack of its thread. An
/// asynchronous one is an <see cref="AsyncFrame"/>, which is on a stack while it runs.
/// </summary>
internal static class Tracer
{
    private const int Root = Wire.FlagRoot << 8;
    private const int Cancelled = Wire.FlagCancelled << 8;
    private const int Async = Wire.FlagAsync << 8;
    private const int Detached = Wire.FlagDetached << 8;
    private const int Last = Wire.FlagLast << 8;

    /// <summary>Follows the code across <c>await</c>, threads, and tasks.</summary>
    public static readonly AsyncLocal<Origin?> Context = new();

    /// <summary>Who calls what starts now.</summary>
    private readonly record struct Caller(long Id, AsyncFrame? Function, Fork? Fork, AsyncFrame? Elsewhere);

    private static Caller Resolve(Local local)
    {
        for (int depth = local.Depth - 1; depth >= 0; depth--)
        {
            ref Entry entry = ref local.Stack[depth];
            if (entry.Id != 0)
            {
                AsyncFrame? frame = entry.Frame;
                return new Caller(entry.Id, frame?.Function ?? frame, null, null);
            }
        }
        switch (Context.Value)
        {
            case Fork fork when !fork.IsReleased:
                return new Caller(fork.Parent, fork.Waiter, fork, null);
            case AsyncFrame frame when frame.Id != 0 && !frame.HasEnded:
                return new Caller(frame.Id, null, null, frame);
            default:
                return default;
        }
    }

    private static void Put(Local local, int head, uint site, long call, long value) =>
        local.Recorder.Put(head, site, call, value, Clock.Now());

    private static void Processor(Recorder recorder)
    {
        long used = Clock.Processor();
        if (used >= 0)
        {
            recorder.Put(Wire.KindProcessor, 0, 0, used, Clock.Now());
        }
    }

    // Work of a call that runs on another thread.

    private static Fork Spawn(Local local, long parent, AsyncFrame? waiter)
    {
        Recorder recorder = local.Recorder;
        using (recorder.Gate.Enter())
        {
            var fork = new Fork { Id = recorder.NewId(), Parent = parent, Waiter = waiter, From = recorder };
            Put(local, Wire.KindSpawn, 0, fork.Id, parent);
            fork.FromGeneration = recorder.Generation;
            return fork;
        }
    }

    /// <summary>Announces work for the innermost open call, or returns null without one.</summary>
    public static Fork? Propagate()
    {
        if (!Collector.IsReady())
        {
            return null;
        }
        Local local = Local.Current;
        using var held = Allocations.Hold(local);
        Caller caller = Resolve(local);
        if (caller.Id == 0 || caller.Fork != null || caller.Elsewhere != null)
        {
            return caller.Fork;
        }
        return Spawn(local, caller.Id, caller.Function);
    }

    /// <summary>The engine must know the start of the work before the work.</summary>
    private static void KnowStart(Local local, Fork fork)
    {
        if (fork.From != null && fork.From != local.Recorder)
        {
            fork.From.Deliver(fork.FromGeneration);
        }
    }

    private static void Know(Local local, AsyncFrame frame)
    {
        if (frame.Last != null && frame.Last != local.Recorder)
        {
            frame.Last.Deliver(frame.LastGeneration);
        }
    }

    public static long Attach(Local local, Fork fork, int flags)
    {
        using var held = Allocations.Hold(local);
        KnowStart(local, fork);
        lock (fork)
        {
            fork.Attached++;
        }
        Recorder recorder = local.Recorder;
        using (recorder.Gate.Enter())
        {
            long attachment = recorder.NewId();
            Put(local, Wire.KindAttach | flags, 0, attachment, fork.Id);
            return attachment;
        }
    }

    /// <summary>Records where work has ended, before anyone is told.</summary>
    private static void Ended(Fork fork, Recorder recorder, long generation)
    {
        lock (fork)
        {
            fork.Attached--;
            // Several threads did it: only the last end is remembered.
            if (fork.End != null && fork.End != recorder)
            {
                fork.End.Deliver(fork.EndGeneration);
            }
            fork.End = recorder;
            fork.EndGeneration = generation;
        }
    }

    public static void Detach(Local local, Fork fork, long attachment)
    {
        using var held = Allocations.Hold(local);
        Recorder recorder = local.Recorder;
        long generation;
        using (recorder.Gate.Enter())
        {
            Put(local, Wire.KindDetach | Last, 0, attachment, 0);
            generation = recorder.Generation;
        }
        Ended(fork, recorder, generation);
    }

    /// <summary>The call that announced the work has waited for it.</summary>
    public static void Join(Fork fork)
    {
        Local local = Local.Current;
        using var held = Allocations.Hold(local);
        lock (fork)
        {
            if (fork.IsReleased || fork.Attached > 0)
            {
                return;
            }
            fork.IsReleased = true;
        }
        if (fork.End != null && fork.End != local.Recorder)
        {
            fork.End.Deliver(fork.EndGeneration);
        }
        KnowStart(local, fork);
        using (local.Recorder.Gate.Enter())
        {
            Put(local, Wire.KindJoin, 0, fork.Id, fork.Parent);
            Put(local, Wire.KindRelease, 0, fork.Id, 0);
        }
    }

    public static void Release(Fork fork)
    {
        Local local = Local.Current;
        using var held = Allocations.Hold(local);
        lock (fork)
        {
            if (fork.IsReleased || fork.Attached > 0)
            {
                return;
            }
            fork.IsReleased = true;
        }
        using (local.Recorder.Gate.Enter())
        {
            Put(local, Wire.KindRelease, 0, fork.Id, 0);
        }
    }

    // Synchronous calls and blocks.

    [MethodImpl(MethodImplOptions.AggressiveOptimization)]
    public static long Enter(Local local, uint site, bool isRoot, out int depth)
    {
        using var held = Allocations.Hold(local);
        Caller caller = local.Depth > 0 && local.Stack[local.Depth - 1].Id != 0
            ? new Caller(local.Stack[local.Depth - 1].Id, null, null, null)
            : Resolve(local);
        Fork? fork = caller.Fork;
        if (caller.Elsewhere is { } elsewhere)
        {
            // Started with `Task.Run` or a thread: nobody says when the caller waits.
            Know(local, elsewhere);
            fork = Spawn(local, caller.Id, null);
        }
        long attachment = fork == null ? 0 : Attach(local, fork, 0);
        Recorder recorder = local.Recorder;
        long id;
        using (recorder.Gate.Enter())
        {
            id = recorder.NewId();
            if (isRoot)
            {
                Processor(recorder);
            }
            recorder.Put(isRoot ? Wire.KindStart | Root : Wire.KindStart, site, id, caller.Id, Clock.Now());
        }
        depth = local.Depth;
        ref Entry entry = ref local.Push();
        entry.Id = id;
        entry.IsRoot = isRoot;
        entry.Fork = fork;
        entry.Attachment = attachment;
        return id;
    }

    /// <summary>Ends the call at <paramref name="depth"/>, and whatever is still open inside.</summary>
    [MethodImpl(MethodImplOptions.AggressiveOptimization)]
    public static void Exit(Local local, long id, int depth, bool isFailed)
    {
        using var held = Allocations.Hold(local);
        if (depth >= local.Depth || local.Stack[depth].Id != id)
        {
            return;
        }
        while (local.Depth > depth)
        {
            Entry entry = local.Stack[local.Depth - 1];
            entry.Data?.End(entry.Id, isFailed);
            Recorder recorder = local.Recorder;
            long at = Clock.Now();
            using (recorder.Gate.Enter())
            {
                if (entry.IsRoot)
                {
                    Processor(recorder);
                }
                recorder.Put(isFailed ? Wire.KindEnd | Cancelled : Wire.KindEnd, 0, entry.Id, 0,
                    entry.IsRoot && !Clock.IsFake ? Clock.Now() : at);
            }
            local.Stack[--local.Depth] = default;
            if (entry.Fork != null)
            {
                Detach(local, entry.Fork, entry.Attachment);
                if (entry.Fork.Waiter == null && Context.Value != entry.Fork)
                {
                    Release(entry.Fork);
                }
            }
        }
    }

    // Asynchronous calls.

    /// <summary>Begins a call that runs from here on this thread.</summary>
    public static AsyncFrame Begin(Local local, uint site, bool isRoot, bool isSpawned)
    {
        using var held = Allocations.Hold(local);
        Caller caller = Resolve(local);
        var frame = new AsyncFrame
        {
            IsRoot = isRoot,
            Parent = caller.Id,
            Waiter = caller.Function,
        };
        if (caller.Fork is { } fork)
        {
            // It is part of work that was announced.
            KnowStart(local, fork);
            frame.Spawn = fork.Id;
            frame.Origin = fork;
            lock (fork)
            {
                fork.Attached++;
            }
        }
        else if (caller.Id != 0 && isSpawned)
        {
            if (caller.Elsewhere != null)
            {
                Know(local, caller.Elsewhere);
            }
            // Its caller goes on when it waits, so it is work of its own.
            frame.Spawn = Spawn(local, caller.Id, caller.Function).Id;
        }
        Recorder recorder = local.Recorder;
        using (recorder.Gate.Enter())
        {
            frame.Id = recorder.NewId();
            if (frame.Spawn != 0)
            {
                frame.Attachment = recorder.NewId();
                Put(local, Wire.KindAttach | Async, 0, frame.Attachment, frame.Spawn);
            }
            if (isRoot)
            {
                Processor(recorder);
            }
            long at = Clock.Now();
            recorder.Put(Wire.KindStart | Async | (isRoot ? Root : 0), site, frame.Id, caller.Id, at);
            recorder.Put(Wire.KindResume, 0, frame.Id, 0, at);
            frame.Last = recorder;
            frame.LastGeneration = recorder.Generation;
        }
        Run(local, frame);
        return frame;
    }

    private static void Run(Local local, AsyncFrame frame)
    {
        frame.IsRunning = true;
        ref Entry entry = ref local.Push();
        entry.Id = frame.Id;
        entry.Frame = frame;
    }

    /// <summary>The function goes on, on this thread. False when it already runs.</summary>
    public static bool Resume(Local local, AsyncFrame frame)
    {
        using var held = Allocations.Hold(local);
        lock (frame)
        {
            if (frame.IsRunning || frame.HasEnded)
            {
                return false;
            }
            frame.IsRunning = true;
        }
        if (frame.Last != null && frame.Last != local.Recorder)
        {
            frame.Last.Deliver(frame.LastGeneration);
        }
        Recorder recorder = local.Recorder;
        using (recorder.Gate.Enter())
        {
            if (frame.Id != 0)
            {
                if (frame.Attachment != 0)
                {
                    Put(local, Wire.KindAttach | Async, 0, frame.Attachment, frame.Spawn);
                }
                Put(local, Wire.KindResume, 0, frame.Id, 0);
            }
        }
        Run(local, frame);
        if (frame.Blocks != null)
        {
            foreach (AsyncFrame block in frame.Blocks)
            {
                using (recorder.Gate.Enter())
                {
                    Put(local, Wire.KindResume, 0, block.Id, 0);
                }
                Run(local, block);
            }
        }
        JoinEnded(local, frame);
        return true;
    }

    /// <summary>The function goes on because the work that it waited for is done.</summary>
    private static void JoinEnded(Local local, AsyncFrame frame)
    {
        List<Fork>? ended;
        lock (frame)
        {
            ended = frame.Ended;
            frame.Ended = null;
        }
        if (ended != null)
        {
            foreach (Fork fork in ended)
            {
                Join(fork);
            }
        }
    }

    public static void Suspend(Local local, AsyncFrame frame)
    {
        using var held = Allocations.Hold(local);
        int depth = local.Depth - 1;
        while (depth >= 0 && local.Stack[depth].Frame != frame)
        {
            depth--;
        }
        if (depth < 0)
        {
            return;
        }
        Recorder recorder = local.Recorder;
        using (recorder.Gate.Enter())
        {
            for (int above = local.Depth - 1; above >= depth; above--)
            {
                if (local.Stack[above].Id != 0)
                {
                    Put(local, Wire.KindSuspend, 0, local.Stack[above].Id, 0);
                }
                local.Stack[above] = default;
            }
            if (frame.Attachment != 0)
            {
                Put(local, Wire.KindDetach | Async, 0, frame.Attachment, 0);
            }
            frame.Last = recorder;
            frame.LastGeneration = recorder.Generation;
        }
        local.Depth = depth;
        lock (frame)
        {
            frame.IsRunning = false;
        }
    }

    /// <summary>Ends a function, on the thread where it runs now.</summary>
    public static void End(Local local, AsyncFrame frame, bool isFailed)
    {
        using var held = Allocations.Hold(local);
        if (frame.HasEnded)
        {
            return;
        }
        if (!frame.IsRunning)
        {
            Resume(local, frame);
        }
        while (frame.Blocks is { Count: > 0 } blocks)
        {
            EndBlock(local, blocks[^1], isFailed: true);
        }
        frame.Data?.End(frame.Id, isFailed);
        JoinEndedLater(local, frame);
        Recorder recorder = local.Recorder;
        int depth = local.Depth - 1;
        while (depth >= 0 && local.Stack[depth].Frame != frame)
        {
            depth--;
        }
        long generation;
        using (recorder.Gate.Enter())
        {
            long at = Clock.Now();
            Put(local, Wire.KindSuspend, 0, frame.Id, 0);
            if (frame.Attachment != 0)
            {
                Put(local, Wire.KindDetach | Async | Last, 0, frame.Attachment, 0);
            }
            if (frame.IsRoot)
            {
                Processor(recorder);
            }
            recorder.Put(isFailed ? Wire.KindEnd | Cancelled : Wire.KindEnd, 0, frame.Id, 0,
                frame.IsRoot && !Clock.IsFake ? Clock.Now() : at);
            generation = recorder.Generation;
        }
        if (depth >= 0)
        {
            local.Depth = depth;
        }
        lock (frame)
        {
            frame.HasEnded = true;
            frame.IsRunning = false;
        }
        if (frame.Origin is Fork from)
        {
            Ended(from, recorder, generation);
        }
        else if (frame.Spawn != 0)
        {
            frame.Done = new Fork
            {
                Id = frame.Spawn,
                Parent = frame.Parent,
                End = recorder,
                EndGeneration = generation,
            };
            // Inside of the call that made it, `Leave` tells the caller.
            if (!frame.IsInline)
            {
                Tell(frame);
            }
        }
    }

    /// <summary>The caller learns that the function is done, when it goes on.</summary>
    public static void Tell(AsyncFrame frame)
    {
        Fork done = frame.Done!;
        if (frame.Waiter is { HasEnded: false } waiter)
        {
            lock (waiter)
            {
                (waiter.Ended ??= []).Add(done);
            }
        }
        else
        {
            Release(done);
        }
    }

    /// <summary>A function that ends has nothing left to wait for.</summary>
    private static void JoinEndedLater(Local local, AsyncFrame frame)
    {
        List<Fork>? ended;
        lock (frame)
        {
            ended = frame.Ended;
            frame.Ended = null;
        }
        ended?.ForEach(Release);
    }

    // Blocks that may contain `await`.

    /// <summary>The asynchronous function that runs on top of this thread, if the build shows its steps.</summary>
    private static AsyncFrame? Function(Local local)
    {
        if (local.Depth == 0)
        {
            return null;
        }
        AsyncFrame? frame = local.Stack[local.Depth - 1].Frame;
        return frame?.Function ?? frame;
    }

    public static AsyncFrame BeginBlock(Local local, uint site, bool isRoot, bool isDetached = false)
    {
        using var held = Allocations.Hold(local);
        AsyncFrame? function = isDetached ? null : Function(local);
        Caller caller = Resolve(local);
        var block = new AsyncFrame
        {
            IsRoot = isRoot,
            Parent = caller.Id,
            Function = function,
            IsDetached = function == null,
        };
        Recorder recorder = local.Recorder;
        using (recorder.Gate.Enter())
        {
            block.Id = recorder.NewId();
            if (isRoot)
            {
                Processor(recorder);
            }
            long at = Clock.Now();
            int flags = Wire.KindStart | Async | (isRoot ? Root : 0) | (function == null ? Detached : 0);
            recorder.Put(flags, site, block.Id, caller.Id, at);
            if (function != null)
            {
                recorder.Put(Wire.KindResume, 0, block.Id, 0, at);
            }
            block.Last = recorder;
            block.LastGeneration = recorder.Generation;
        }
        if (function != null)
        {
            (function.Blocks ??= []).Add(block);
            Run(local, block);
        }
        return block;
    }

    public static void EndBlock(Local local, AsyncFrame block, bool isFailed)
    {
        using var held = Allocations.Hold(local);
        if (block.HasEnded)
        {
            return;
        }
        block.HasEnded = true;
        block.Data?.End(block.Id, isFailed);
        if (block.Last != null && block.Last != local.Recorder)
        {
            block.Last.Deliver(block.LastGeneration);
        }
        Recorder recorder = local.Recorder;
        int depth = local.Depth - 1;
        while (depth >= 0 && local.Stack[depth].Frame != block)
        {
            depth--;
        }
        using (recorder.Gate.Enter())
        {
            long at = Clock.Now();
            if (depth >= 0)
            {
                Put(local, Wire.KindSuspend, 0, block.Id, 0);
            }
            if (block.IsRoot)
            {
                Processor(recorder);
            }
            recorder.Put(isFailed ? Wire.KindEnd | Cancelled : Wire.KindEnd, 0, block.Id, 0,
                block.IsRoot && !Clock.IsFake ? Clock.Now() : at);
        }
        if (depth >= 0)
        {
            local.Depth = depth;
        }
        block.Function?.Blocks?.Remove(block);
    }

    /// <summary>The innermost open call of this thread.</summary>
    public static (long Id, AsyncFrame? Frame, int Depth) Innermost(Local local)
    {
        for (int depth = local.Depth - 1; depth >= 0; depth--)
        {
            if (local.Stack[depth].Id != 0)
            {
                return (local.Stack[depth].Id, local.Stack[depth].Frame, depth);
            }
        }
        // A block without woven steps is only known to the async context.
        return Context.Value is AsyncFrame { IsDetached: true, HasEnded: false } block
            ? (block.Id, block, -1)
            : (0, null, -1);
    }
}
