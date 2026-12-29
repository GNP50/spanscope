using GNP50.Spanscope;

await Run();

[Trace(Root = true)]
static async Task Run() => await Task.WhenAll(Download(1), Download(2));

// Its active time leaves out the time it waits.
[Trace]
static async Task<int> Download(int page)
{
    await Task.Delay(10);
    return page;
}
