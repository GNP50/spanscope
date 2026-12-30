using GNP50.Spanscope;

Run();

[Trace(Root = true)]
static void Run()
{
    // The largest first: the runtime still compiles the method during the first calls.
    foreach (int size in new[] { 8_000, 4_000, 2_000, 1_000, 500 })
    {
        for (int time = 0; time < 5; time++)
        {
            Unique(Enumerable.Range(0, size).ToList());
        }
    }
}

[Trace(Size = "items")]
static List<int> Unique(List<int> items)
{
    var seen = new List<int>();
    foreach (int item in items)
    {
        if (!seen.Contains(item))
        {
            seen.Add(item);
        }
    }
    return seen;
}
