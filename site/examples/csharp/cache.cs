using GNP50.Spanscope;

var costs = new Memo<double>("shippingCost", maxEntries: 1_000);
Run();

[Trace(Root = true)]
void Run()
{
    for (int order = 0; order < 60; order++)
    {
        ShippingCost(new[] { "IT", "FR", "DE" }[order % 3], 2);
    }
}

// The key, after the work, holds everything that the result depends on.
[Trace]
double ShippingCost(string country, double kilograms) => costs.Get(() =>
{
    Thread.Sleep(1); // a slow lookup
    return country.Length * kilograms;
}, country, kilograms);
