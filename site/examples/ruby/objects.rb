require "spanscope"
extend Spanscope::Trace

Cart = Struct.new(:number, :prices, :total)
Spanscope.tracked(Cart, id: :number)

trace root: true
def run(cart)
  add_up(cart)
  add_up(cart) # changes nothing
  check(cart)
end

trace track: [:cart]
def add_up(cart)
  cart.total = cart.prices.sum
end

trace track: [:cart]
def check(cart)
  raise "empty" unless cart.total.positive?
end

run(Cart.new(7, [10, 20], 0))
