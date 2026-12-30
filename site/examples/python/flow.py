import time
import spanscope


@spanscope.trace(root=True)
def run(order):
    stock = reserve_stock(order)
    taxes = compute_taxes(order)
    write_invoice(stock, taxes)


# `flow=True`: every argument is read, the result is new.
@spanscope.trace(flow=True)
def reserve_stock(order):
    time.sleep(0.004)
    return [price + 1.0 for price in order]


@spanscope.trace(flow=True)
def compute_taxes(order):
    time.sleep(0.003)
    return [price * 0.2 for price in order]


# The same, written out. `writes` names arguments that a function changes.
@spanscope.trace(flow=spanscope.flow(reads=["stock", "taxes"], result=True))
def write_invoice(stock, taxes):
    time.sleep(0.001)
    return sum(stock) + sum(taxes)


for number in range(1, 13):
    run([float(number * 10 + item) for item in range(8)])
