require "spanscope"
extend Spanscope::Trace

Spanscope.init(
  output: "checkout.json",
  sample_rate: 0.5, # half of the runs
  version: "1.4.0",
  auto_flush: false
)

trace root: true
def run = nil

10.times { run }
Spanscope.flush # reports errors
