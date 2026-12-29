using System;
using System.Runtime.CompilerServices;
using System.Threading.Tasks;
using GNP50.Spanscope.Internal;

namespace GNP50.Spanscope;

/// <summary>
/// The call that was open in <see cref="Spanscope.Propagate"/>, for work that runs elsewhere:
/// another thread, a consumer of a <c>Channel</c>, a queue. Say with <see cref="Join"/> that the
/// call has waited.
/// </summary>
public sealed class Handoff
{
    private readonly Fork? _fork;

    internal Handoff(Fork? fork) => _fork = fork;

    /// <summary>Makes calls in this block on this thread children of the call.</summary>
    public AttachScope Attach()
    {
        if (_fork == null || _fork.IsReleased)
        {
            return default;
        }
        Local local = Local.Current;
        using var held = Allocations.Hold(local);
        long attachment = Tracer.Attach(local, _fork, 0);
        Origin? before = Tracer.Context.Value;
        Tracer.Context.Value = _fork;
        int depth = local.Depth;
        ref Entry entry = ref local.Push();
        entry.Id = _fork.Parent;
        return new AttachScope(local, _fork, attachment, depth, before);
    }

    /// <summary>Calls a function as part of the call.</summary>
    public void Run(Action work)
    {
        using AttachScope scope = Attach();
        work();
    }

    /// <inheritdoc cref="Run(Action)"/>
    public T Run<T>(Func<T> work)
    {
        using AttachScope scope = Attach();
        return work();
    }

    /// <summary>Calls made by this asynchronous work belong to the call, on whatever thread.</summary>
    internal ValueTask InContext(Func<ValueTask> work)
    {
        Origin? before = Tracer.Context.Value;
        Tracer.Context.Value = _fork ?? before;
        try
        {
            return work();
        }
        finally
        {
            Tracer.Context.Value = before;
        }
    }

    /// <inheritdoc cref="Run(Action)"/>
    public async Task RunAsync(Func<Task> work)
    {
        // Changes to the context end with this method.
        Tracer.Context.Value = _fork ?? Tracer.Context.Value;
        await work().ConfigureAwait(false);
    }

    /// <inheritdoc cref="Run(Action)"/>
    public async Task<T> RunAsync<T>(Func<Task<T>> work)
    {
        Tracer.Context.Value = _fork ?? Tracer.Context.Value;
        return await work().ConfigureAwait(false);
    }

    /// <summary>Declares that the call has waited for all the work it handed over.</summary>
    public void Join()
    {
        if (_fork != null)
        {
            Tracer.Join(_fork);
        }
    }

    /// <summary>The work is done and nobody will wait for it.</summary>
    public void Release()
    {
        if (_fork != null)
        {
            Tracer.Release(_fork);
        }
    }
}

/// <summary>Ends what <see cref="Handoff.Attach"/> began, on the same thread.</summary>
public ref struct AttachScope
{
    private readonly Local? _local;
    private readonly long _attachment;
    private readonly int _depth;
    private readonly object? _fork;
    private readonly object? _before;

    internal AttachScope(Local local, Fork fork, long attachment, int depth, Origin? before)
    {
        _local = local;
        _fork = fork;
        _attachment = attachment;
        _depth = depth;
        _before = before;
    }

    /// <summary>Ends it.</summary>
    public readonly void Dispose()
    {
        using var held = Allocations.Hold(Local.Current);
        if (_local == null)
        {
            return;
        }
        var fork = (Fork)_fork!;
        while (_local.Depth > _depth)
        {
            _local.Stack[--_local.Depth] = default;
        }
        Tracer.Detach(_local, fork, _attachment);
        // Whoever waits for this work goes on after it: the engine must know first.
        _local.Recorder.Deliver(_local.Recorder.Generation);
        Tracer.Context.Value = (Origin?)_before;
    }
}

/// <summary>Work on the thread pool. Waiting for it says that the call has waited.</summary>
public class Work
{
    private readonly Handoff _handoff;

    private protected Work(Handoff handoff, Task task)
    {
        _handoff = handoff;
        Task = task;
    }

    /// <summary>The task itself. Waiting on it alone does not say that the call has waited.</summary>
    public Task Task { get; }

    internal static Work Start(Func<Handoff, Task> start)
    {
        using var held = Allocations.Hold(Local.Current);
        Handoff handoff = Spanscope.Propagate();
        return new Work(handoff, start(handoff));
    }

    /// <summary>Blocks until it is done.</summary>
    public void Wait()
    {
        Task.GetAwaiter().GetResult();
        Join();
    }

    private protected void Join() => _handoff.Join();

    internal static Handoff Announce() => Spanscope.Propagate();

    /// <summary>For <c>await</c>.</summary>
    public Awaiter GetAwaiter() => new(this);

    /// <summary>Awaits the work.</summary>
    public readonly struct Awaiter : ICriticalNotifyCompletion
    {
        private readonly Work _work;

        internal Awaiter(Work work) => _work = work;

        /// <summary>Whether it is done.</summary>
        public bool IsCompleted => _work.Task.IsCompleted;

        /// <summary>Ends the wait.</summary>
        public void GetResult()
        {
            try
            {
                _work.Task.GetAwaiter().GetResult();
            }
            finally
            {
                _work.Join();
            }
        }

        /// <inheritdoc/>
        public void OnCompleted(Action continuation) => _work.Task.GetAwaiter().OnCompleted(continuation);

        /// <inheritdoc/>
        public void UnsafeOnCompleted(Action continuation) =>
            _work.Task.GetAwaiter().UnsafeOnCompleted(continuation);
    }
}

/// <summary>Work with a result.</summary>
public sealed class Work<T> : Work
{
    private Work(Handoff handoff, Task<T> task) : base(handoff, task) { }

    internal static Work<T> Start(Func<Handoff, Task<T>> start)
    {
        using var held = Allocations.Hold(Local.Current);
        Handoff handoff = Announce();
        return new Work<T>(handoff, start(handoff));
    }

    /// <summary>Blocks until it is done, and returns the result.</summary>
    public T Result
    {
        get
        {
            Wait();
            return ((Task<T>)Task).Result;
        }
    }

    /// <summary>For <c>await</c>.</summary>
    public new ResultAwaiter GetAwaiter() => new(this);

    /// <summary>Awaits the work.</summary>
    public readonly struct ResultAwaiter : ICriticalNotifyCompletion
    {
        private readonly Work<T> _work;

        internal ResultAwaiter(Work<T> work) => _work = work;

        /// <summary>Whether it is done.</summary>
        public bool IsCompleted => _work.Task.IsCompleted;

        /// <summary>The result.</summary>
        public T GetResult()
        {
            try
            {
                return ((Task<T>)_work.Task).GetAwaiter().GetResult();
            }
            finally
            {
                _work.Join();
            }
        }

        /// <inheritdoc/>
        public void OnCompleted(Action continuation) => _work.Task.GetAwaiter().OnCompleted(continuation);

        /// <inheritdoc/>
        public void UnsafeOnCompleted(Action continuation) =>
            _work.Task.GetAwaiter().UnsafeOnCompleted(continuation);
    }
}
