using GNP50.Spanscope;

for (int number = 0; number < 12; number++)
{
    Run([number, number * 10, 7]);
}

[Trace(Root = true)]
static void Run(double[] order)
{
    double[] stock = ReserveStock(order);
    double[] taxes = ComputeTaxes(order);
    WriteInvoice(stock, taxes);
}

// It reads its arguments and changes nothing. If it changes something, name both:
// [Trace(Reads = ["order", "stock"], Writes = ["stock"])]
[Trace(Flow = true)]
static double[] ReserveStock(double[] order)
{
    Thread.Sleep(4);
    return order.Select(price => price + 1).ToArray();
}

[Trace(Flow = true)]
static double[] ComputeTaxes(double[] order)
{
    Thread.Sleep(3);
    return order.Select(price => price * 0.2).ToArray();
}

[Trace(Flow = true)]
static double WriteInvoice(double[] stock, double[] taxes)
{
    Thread.Sleep(1);
    return stock[0] + taxes[0];
}
