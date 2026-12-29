require "spanscope"
extend Spanscope::Trace

trace root: true
def run
  [50, 100, 200, 400, 800].each do |size|
    3.times { unique((0...size).to_a) }
  end
end

trace size: ->(items) { items.size }
def unique(items)
  seen = []
  items.each { |item| seen << item unless seen.include?(item) }
  seen
end

run
