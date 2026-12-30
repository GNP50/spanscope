using GNP50.Spanscope;

await Run();

[Trace(Root = true)]
static async Task Run()
{
    // Spanscope.Run is Task.Run that connects the work with this call, and awaiting it says
    // that the call has waited.
    Work<int>[] downloads = [.. Enumerable.Range(1, 3).Select(page => Spanscope.Run(() => Download(page)))];
    foreach (Work<int> download in downloads)
    {
        await download;
    }
}

[Trace]
static int Download(int page)
{
    Thread.Sleep(5);
    return page;
}
