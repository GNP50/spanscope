require "spanscope"
extend Spanscope::Trace

trace root: true
def run(lines)
  numbers = Spanscope.span("parse") { lines.map { Integer(_1) } }
  Spanscope.metric("lines", lines.size)
  add_up(numbers)
end

trace def add_up(numbers) = numbers.sum

puts run(%w[10 20 12])
