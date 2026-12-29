// The program behind the live report: a shop that handles orders.
using GNP50.Spanscope;

for (int number = 0; number < 60; number++)
{
    HandleOrder(number);
}

[Trace(Root = true)]
static void HandleOrder(int number)
{
    int items = 8_000 >> number % 6;
    string country = new[] { "IT", "FR", "DE" }[number % 3];
    Spanscope.Metric("items", items);
    Spanscope.Attribute("country", country);
    var cart = new Cart(number % 4);
    cart.Prices.AddRange(Unique([.. Enumerable.Range(0, items)]).Take(8).Select(code => (double)code + number));
    AddUp(cart);
    ShippingCost(country);
    double[] stock = ReserveStock([.. cart.Prices]);
    double[] taxes = ComputeTaxes([.. cart.Prices]);
    WriteInvoice(stock, taxes);
    Spanscope.Outcome(number % 10 == 9 ? "refused" : "paid");
}

[Trace(Size = "codes")]
static List<int> Unique(List<int> codes)
{
    var seen = new List<int>();
    foreach (int code in codes)
    {
        if (!seen.Contains(code))
        {
            seen.Add(code);
        }
    }
    return seen;
}

[Trace(Track = ["cart"])]
static void AddUp(Cart cart) => cart.Total = cart.Prices.Sum();

[Trace(MemoProbe = true, ProbeResult = true)]
static int ShippingCost(string country)
{
    Thread.Sleep(1);
    return country.Length;
}

[Trace(Flow = true)]
static double[] ReserveStock(double[] prices)
{
    Thread.Sleep(4);
    return prices.Select(price => price + 1).ToArray();
}

[Trace(Flow = true)]
static double[] ComputeTaxes(double[] prices)
{
    Thread.Sleep(3);
    return prices.Select(price => price * 0.2).ToArray();
}

[Trace(Flow = true)]
static double WriteInvoice(double[] stock, double[] taxes)
{
    Thread.Sleep(1);
    return stock[0] + taxes[0];
}

class Cart(int number)
{
    [Identity] public int Number { get; } = number;
    public List<double> Prices { get; } = [];
    public double Total { get; set; }
}
