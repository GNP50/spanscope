using GNP50.Spanscope;

Run(new Cart());

[Trace(Root = true)]
static void Run(Cart cart)
{
    AddUp(cart);
    AddUp(cart); // changes nothing
    Check(cart);
}

[Trace(Track = ["cart"])]
static void AddUp(Cart cart) => cart.Total = cart.Prices.Sum();

[Trace(Track = ["cart"])]
static void Check(Cart cart)
{
    if (cart.Total == 0)
    {
        throw new InvalidOperationException("an empty cart");
    }
}

class Cart
{
    [Identity] public int Number { get; } = 7;
    public int[] Prices { get; } = [10, 20];
    public int Total { get; set; }
}
