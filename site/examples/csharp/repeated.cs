using GNP50.Spanscope;

Run();

[Trace(Root = true)]
static void Run()
{
    for (int order = 0; order < 60; order++)
    {
        ShippingCost(new[] { "IT", "FR", "DE" }[order % 3], 2);
    }
}

[Trace(MemoProbe = true, ProbeResult = true)]
static double ShippingCost(string country, double kilograms)
{
    Thread.Sleep(1); // a slow lookup
    return country.Length * kilograms;
}
