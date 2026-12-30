import time
import spanscope


@spanscope.trace(root=True)
def run():
    for order in range(60):
        shipping_cost(["IT", "FR", "DE"][order % 3], 2)


@spanscope.trace(memo_probe=spanscope.probe(result=True))
def shipping_cost(country, kilograms):
    time.sleep(0.001)  # a slow lookup
    return len(country) * kilograms


run()
