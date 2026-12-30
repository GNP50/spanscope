"""The program behind the live report: a shop that handles orders."""

import time
from dataclasses import dataclass

import spanscope

COUNTRIES = ["IT", "FR", "DE"]


@spanscope.tracked(id="number")
@dataclass
class Cart:
    number: int
    prices: list[float]
    total: float = 0.0


@spanscope.trace(root=True)
def handle_order(number):
    items = 25 << number % 6
    country = COUNTRIES[number % 3]
    spanscope.metric("items", items)
    spanscope.attribute("country", country)
    codes = unique(list(range(items)))
    cart = Cart(number % 4, [float(code + number) for code in codes[:8]])
    add_up(cart)
    shipping_cost(country)
    stock = reserve_stock(cart.prices)
    taxes = compute_taxes(cart.prices)
    write_invoice(stock, taxes)
    spanscope.outcome("refused" if number % 10 == 9 else "paid")


@spanscope.trace(size=lambda codes: len(codes))
def unique(codes):
    seen = []
    for code in codes:
        if code not in seen:
            seen.append(code)
    return seen


@spanscope.trace(track=["cart"])
def add_up(cart):
    cart.total = sum(cart.prices)


@spanscope.trace(memo_probe=spanscope.probe(result=True))
def shipping_cost(country):
    time.sleep(0.001)
    return len(country)


@spanscope.trace(flow=True)
def reserve_stock(prices):
    time.sleep(0.004)
    return [price + 1.0 for price in prices]


@spanscope.trace(flow=True)
def compute_taxes(prices):
    time.sleep(0.003)
    return [price * 0.2 for price in prices]


@spanscope.trace(flow=True)
def write_invoice(stock, taxes):
    time.sleep(0.001)
    return sum(stock) + sum(taxes)


for number in range(60):
    handle_order(number)
