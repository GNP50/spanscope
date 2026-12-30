require "spanscope"
extend Spanscope::Trace

trace root: true
def run
  60.times { |order| shipping_cost(%w[IT FR DE][order % 3], 2) }
end

trace memo_probe: { result: true }
def shipping_cost(country, kilograms)
  sleep 0.001 # a slow lookup
  country.length * kilograms
end

run
