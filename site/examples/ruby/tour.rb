# The program behind the live report: a shop that handles orders.

require "spanscope"
extend Spanscope::Trace

COUNTRIES = %w[IT FR DE].freeze

Cart = Struct.new(:number, :prices, :total)
Spanscope.tracked(Cart, id: :number)

trace root: true
def handle_order(number)
  items = 25 << (number % 6)
  country = COUNTRIES[number % 3]
  Spanscope.metric("items", items)
  Spanscope.attribute("country", country)
  codes = unique((0...items).to_a)
  cart = Cart.new(number % 4, codes.first(8).map { Float(_1 + number) }, 0.0)
  add_up(cart)
  shipping_cost(country)
  stock = reserve_stock(cart.prices)
  taxes = compute_taxes(cart.prices)
  write_invoice(stock, taxes)
  Spanscope.outcome(number % 10 == 9 ? "refused" : "paid")
end

trace size: ->(codes) { codes.size }
def unique(codes)
  seen = []
  codes.each { |code| seen << code unless seen.include?(code) }
  seen
end

trace track: [:cart]
def add_up(cart)
  cart.total = cart.prices.sum
end

trace memo_probe: { result: true }
def shipping_cost(country)
  sleep 0.001
  country.length
end

trace flow: true
def reserve_stock(prices)
  sleep 0.004
  prices.map { _1 + 1.0 }
end

trace flow: true
def compute_taxes(prices)
  sleep 0.003
  prices.map { _1 * 0.2 }
end

trace flow: true
def write_invoice(stock, taxes)
  sleep 0.001
  stock.sum + taxes.sum
end

60.times { handle_order(_1) }
