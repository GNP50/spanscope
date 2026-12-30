require "spanscope"
extend Spanscope::Trace

trace root: true
def run(order)
  stock = reserve_stock(order)
  taxes = compute_taxes(order)
  write_invoice(stock, taxes)
end

# `flow: true`: every argument is read, the result is new.
trace flow: true
def reserve_stock(order)
  sleep 0.004
  order.map { _1 + 1.0 }
end

trace flow: true
def compute_taxes(order)
  sleep 0.003
  order.map { _1 * 0.2 }
end

# The same, written out. `writes` names arguments that a method changes.
trace flow: { reads: [:stock, :taxes], result: true }
def write_invoice(stock, taxes)
  sleep 0.001
  stock.sum + taxes.sum
end

(1..12).each { |number| run(Array.new(8) { |item| Float(number * 10 + item) }) }
