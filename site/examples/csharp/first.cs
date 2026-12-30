using GNP50.Spanscope;

Console.WriteLine(Run(["10", "20", "12"]));

[Trace(Root = true)]
static int Run(string[] lines)
{
    Spanscope.Metric("lines", lines.Length);
    return AddUp(Parse(lines));
}

[Trace]
static int[] Parse(string[] lines) => lines.Select(int.Parse).ToArray();

[Trace]
static int AddUp(int[] numbers) => numbers.Sum();
