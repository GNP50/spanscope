# frozen_string_literal: true

# What tracing one call costs, beyond the plain call. Run it from the source tree with
#
#   ruby -I languages/ruby/lib languages/ruby/bench/overhead.rb

require "async"
require "spanscope"

ROUNDS = 9
CALLS = 20_000

class Plain
  def empty(x) = x
  def block(x) = tap { x }
end

class Traced
  extend Spanscope::Trace

  def empty(x) = x
  trace :empty

  def block(x) = Spanscope.span("block") { x }

  def sized(x) = x
  trace :sized, size: ->(x) { x }

  def probed(x) = x
  trace :probed, memo_probe: true

  def declared(x) = x
  trace :declared, flow: true

  def cached(x) = x
  memo :cached, key: ->(x) { x }

  def task(x) = x
  trace :task

  trace root: true
  def round(method, calls)
    index = 0
    while index < calls
      __send__(method, 7)
      index += 1
    end
  end
end

def time
  GC.start
  start = Process.clock_gettime(Process::CLOCK_MONOTONIC, :nanosecond)
  yield
  Process.clock_gettime(Process::CLOCK_MONOTONIC, :nanosecond) - start
end

# Median over the rounds of the time of one call beyond the same loop around a plain call.
def measure(method, plain: :empty, calls: CALLS)
  traced = Traced.new
  other = Plain.new
  rounds = Array.new(ROUNDS) do
    base = time do
      index = 0
      while index < calls
        other.__send__(plain, 7)
        index += 1
      end
    end
    (time { traced.round(method, calls) } - base).fdiv(calls)
  end
  rounds.sort[ROUNDS / 2]
end

Spanscope.init(output: File::NULL, overwrite: true, auto_flush: false)
load_average = File.exist?("/proc/loadavg") ? File.read("/proc/loadavg").split.first : "unknown"
puts "Ruby #{RUBY_VERSION}, #{ROUNDS} rounds of #{CALLS} calls, load average #{load_average}"
{
  "trace" => [:empty],
  "Spanscope.span" => [:block, :block],
  "trace size:" => [:sized],
  "trace memo_probe:, one integer" => [:probed],
  "trace flow:, one integer" => [:declared],
  "memo, a hit" => [:cached]
}.each do |label, (method, plain)|
  puts format("%-34s %6.0f ns", label, measure(method, plain: plain || :empty))
end

# In a task of a fiber scheduler: the first call of the task is asynchronous.
Async do
  traced = Traced.new
  other = Plain.new
  rounds = Array.new(ROUNDS) do
    base = time { CALLS.times { other.empty(7) } }
    (time { CALLS.times { traced.task(7) } } - base).fdiv(CALLS)
  end
  puts format("%-34s %6.0f ns", "trace, a task of a scheduler", rounds.sort[ROUNDS / 2])
end.wait
