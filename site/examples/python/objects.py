from dataclasses import dataclass
import spanscope


@spanscope.tracked(id="number")
@dataclass
class Cart:
    number: int
    prices: list[int]
    total: int = 0


@spanscope.trace(root=True)
def run(cart):
    add_up(cart)
    add_up(cart)  # changes nothing
    check(cart)


@spanscope.trace(track=["cart"])
def add_up(cart):
    cart.total = sum(cart.prices)


@spanscope.trace(track=["cart"])
def check(cart):
    assert cart.total > 0


run(Cart(7, [10, 20]))
