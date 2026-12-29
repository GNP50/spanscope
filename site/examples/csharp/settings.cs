using GNP50.Spanscope;

Spanscope.Configure()
    .Output("checkout.json")
    .SampleRate(0.5) // half of the runs
    .Version("1.4.0")
    .Start();
for (int number = 0; number < 10; number++)
{
    Run();
}

[Trace(Root = true)]
static void Run() { }
