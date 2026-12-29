// What one call costs: dotnet run -c Release --project languages/dotnet/benchmarks
using System;
using System.IO;
using System.Runtime.CompilerServices;
using System.Threading.Tasks;
using BenchmarkDotNet.Attributes;
using BenchmarkDotNet.Configs;
using BenchmarkDotNet.Jobs;
using BenchmarkDotNet.Running;
using BenchmarkDotNet.Toolchains.InProcess.Emit;
using GNP50.Spanscope;

// In process: BenchmarkDotNet would build a copy of the project without the weaving step.
BenchmarkSwitcher.FromAssembly(typeof(Calls).Assembly).Run(args, DefaultConfig.Instance.AddJob(
    Job.Default.WithToolchain(InProcessEmitToolchain.Instance).WithWarmupCount(8).WithIterationCount(20)));

[MemoryDiagnoser]
public class Calls
{
    private int _value = 1;
    private readonly Memo<int> _memo = new("benchmark.memo");

    [GlobalSetup]
    public void Setup()
    {
        string output = Path.Combine(Path.GetTempPath(), "spanscope-benchmark.json");
        try
        {
            Spanscope.Configure().Output(output).Overwrite(true).MaxRoots(1).Start();
        }
        catch (InvalidOperationException)
        {
            // All benchmarks share the process.
        }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private int Plain() => _value;

    [Trace]
    private int Marked() => _value;

    [Trace(MemoProbe = true, ProbeResult = true)]
    private int Probed(int value) => value;

    [Trace(Size = "value")]
    private int Sized(int value) => value;

    [Trace(Flow = true)]
    private int Followed(int value) => value;

    [Trace]
    private async Task<int> Asynchronous()
    {
        await Task.Yield();
        return _value;
    }

    private async Task<int> Unmarked()
    {
        await Task.Yield();
        return _value;
    }

    [Benchmark]
    public int Call() => Plain();

    [Benchmark]
    public int Trace() => Marked();

    [Benchmark]
    public int Block()
    {
        using var span = Spanscope.Span("block");
        return _value;
    }

    [Benchmark]
    public int Size() => Sized(_value);

    [Benchmark]
    public int Arguments() => Probed(_value);

    [Benchmark]
    public int Flow() => Followed(_value);

    [Benchmark]
    public int MemoHit() => _memo.Get(static () => 1, 1);

    [Benchmark]
    public int Work() => Spanscope.Run(Plain).Result;

    [Benchmark]
    public Task<int> AsyncPlain() => Unmarked();

    [Benchmark]
    public Task<int> AsyncTrace() => Asynchronous();
}
