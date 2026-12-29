# frozen_string_literal: true

# The scenarios of `conformance/scenarios/`, written the usual way for Ruby.

require "spanscope"

def advance(nanoseconds)
  Spanscope::Record.advance(nanoseconds)
end

# The smallest fiber scheduler: fibers run in turns, in the order in which they are ready.
class Turns
  def initialize
    @ready = []
  end

  def fiber(&block)
    Fiber.new(&block).tap { @ready << _1 }
  end

  def kernel_sleep(_duration = nil)
    @ready << Fiber.current
    Fiber.yield
  end

  def block(_blocker, _timeout = nil)
    Fiber.yield
  end

  def unblock(_blocker, fiber)
    @ready << fiber
  end

  def io_wait(*)
    raise NotImplementedError
  end

  def close
    while (fiber = @ready.shift)
      fiber.resume if fiber.alive?
    end
  end
end

def in_turns(&block)
  Fiber.set_scheduler(Turns.new)
  Fiber.schedule(&block)
ensure
  # Runs what is scheduled.
  Fiber.set_scheduler(nil)
end

module Nested
  extend Spanscope::Trace

  trace root: true, name: "run"
  def self.run
    advance(100)
    3.times { parse }
    Spanscope.span("report") { advance(400) }
    advance(7)
  end

  trace name: "parse", tags: %w[text cpu]
  def self.parse
    advance(200)
    token
    token
  end

  trace name: "token"
  def self.token
    advance(50)
  end
end

module Recursion
  extend Spanscope::Trace

  trace root: true, name: "run"
  def self.run
    visit(40)
    visit(2)
  end

  trace name: "visit"
  def self.visit(depth)
    advance(10)
    visit(depth - 1) if depth > 1
    advance(1)
  end
end

module Errors
  extend Spanscope::Trace

  trace root: true, name: "run"
  def self.run(caught)
    advance(10)
    begin
      outer
    rescue RuntimeError
      raise unless caught
    end
    advance(10)
  end

  trace name: "outer"
  def self.outer
    advance(20)
    inner
    advance(1_000)
  end

  trace name: "inner"
  def self.inner
    advance(30)
    raise "expected"
  end
end

module Metrics
  extend Spanscope::Trace

  trace root: true, name: "run"
  def self.run(number)
    Spanscope.metric("rows", 10 * number)
    Spanscope.metric("ratio", 0.5)
    Spanscope.metric("invalid", Float::NAN)
    Spanscope.attribute("source", "csv")
    Spanscope.attribute("città", "Milano")
    inside
    Spanscope.outcome(number.zero? ? "empty" : "ok")
    advance(10)
  end

  trace name: "inside"
  def self.inside
    advance(10)
    Spanscope.metric("ratio", 0.75)
    Spanscope.attribute("long", "x" * 5_000)
  end
end

module Growth
  extend Spanscope::Trace

  trace root: true, name: "run"
  def self.run
    [8, 16, 32, 64, 128, 256].each { |size| 3.times { search(size) } }
  end

  trace name: "search", size: ->(size) { size }
  def self.search(size)
    advance(100 * size * size)
  end
end

module Repeated
  extend Spanscope::Trace

  trace root: true, name: "run"
  def self.run
    30.times { |call| eta(1.5, call % 3) }
  end

  trace name: "eta", memo_probe: { result: true }
  def self.eta(length, rate)
    advance(1_000)
    length * rate
  end
end

module Inconsistent
  extend Spanscope::Trace

  trace root: true, name: "run"
  def self.run
    20.times { |call| next_id("order", call) }
  end

  trace name: "next_id", memo_probe: { key: ->(kind, _counter) { kind }, result: true }
  def self.next_id(kind, counter)
    advance(1_000)
    "#{kind}-#{counter}"
  end
end

def numbers(start)
  Array.new(8) { |at| Float(start * 10 + at) }
end

module Parallel
  extend Spanscope::Trace

  trace root: true, name: "run"
  def self.run(order)
    advance(10)
    combine(stock(order), rates(order))
    advance(10)
  end

  trace name: "stock", flow: true
  def self.stock(order)
    advance(4_000)
    order.map { _1 + 1.0 }
  end

  trace name: "rates", flow: true
  def self.rates(order)
    advance(3_000)
    order.map { _1 * 2.0 }
  end

  trace name: "combine", flow: true
  def self.combine(stock, rates)
    advance(1_000)
    stock.zip(rates).map { |a, b| a * b }
  end
end

module Conflict
  extend Spanscope::Trace

  CHANGES = Spanscope.flow(reads: ["totals"], writes: ["totals"])

  trace root: true, name: "run"
  def self.run(totals)
    add(totals)
    scale(totals)
  end

  trace name: "add", flow: CHANGES
  def self.add(totals)
    advance(2_000)
    totals.map! { _1 + 1.0 }
  end

  trace name: "scale", flow: CHANGES
  def self.scale(totals)
    advance(2_000)
    totals.map! { _1 * 3.0 }
  end
end

module Threads
  extend Spanscope::Trace

  trace root: true, name: "run"
  def self.run
    advance(100)
    2.times do
      worker = Spanscope::Thread.new(name: "worker") { load_page }
      worker.join
      advance(50)
    end
  end

  trace name: "load"
  def self.load_page
    advance(300)
  end
end

module AsyncInterleaved
  extend Spanscope::Trace

  trace root: true, name: "run"
  def self.run
    advance(10)
    Spanscope.gather(-> { load_pages(1) }, -> { load_pages(2) })
    advance(10)
  end

  trace name: "load"
  def self.load_pages(steps)
    advance(100)
    steps.times do
      sleep(0)
      parse
    end
  end

  trace name: "parse"
  def self.parse
    advance(40)
  end
end

module Cancelled
  extend Spanscope::Trace

  class Stop < StandardError; end

  trace root: true, name: "run"
  def self.run
    advance(10)
    context = Spanscope.propagate
    work = Fiber.new { context.run { wait } }
    work.resume
    advance(500)
    begin
      work.raise(Stop)
    rescue Stop
      context.join_point
    end
    advance(10)
  end

  trace name: "wait"
  def self.wait
    advance(100)
    loop { Fiber.yield }
  end
end

class Cart
  extend Spanscope::Trace

  tracked id: :number
  attr_reader :number, :items
  attr_accessor :total

  def initialize(number)
    @number = number
    @items = [number, 20, 30]
    @total = 0
  end
end

module Objects
  extend Spanscope::Trace

  trace root: true, name: "run"
  def self.run(carts)
    carts.each do |cart|
      audit(cart)
      reprice(cart)
      reprice(cart)
      audit(cart)
    end
  end

  trace name: "reprice", track: [:cart]
  def self.reprice(cart)
    advance(200)
    cart.total = cart.items.sum
  end

  trace name: "audit", track: [:cart]
  def self.audit(cart)
    advance(100)
    cart.total.positive?
  end
end

module Memos
  extend Spanscope::Trace

  trace root: true, name: "run"
  def self.run
    [1, 1, 2, 3, 3, 2, 1].sum { square(_1) }
  end

  memo name: "square", max_entries: 2
  trace name: "square"
  def self.square(value)
    advance(1_000)
    value * value
  end
end

module Sampling
  extend Spanscope::Trace

  trace root: true, name: "run"
  def self.run
    advance(10)
    inside
  end

  trace name: "inside"
  def self.inside
    advance(10)
  end
end

module Disabled
  extend Spanscope::Trace

  trace root: true, name: "run", size: ->(values) { values.length }, memo_probe: { result: true }
  def self.run(values)
    Spanscope.metric("values", values.length)
    values.sum { square(_1) }
  end

  memo
  trace name: "square", flow: true
  def self.square(value)
    value * value
  end
end

SCENARIOS = {
  "nested" => -> { Nested.run },
  "recursion" => -> { Recursion.run },
  "errors" => lambda do
    Errors.run(true)
    begin
      Errors.run(false)
    rescue RuntimeError
      nil
    end
  end,
  "metrics" => -> { 3.times { Metrics.run(_1) } },
  "growth" => -> { Growth.run },
  "repeated" => -> { Repeated.run },
  "inconsistent" => -> { Inconsistent.run },
  "parallel" => -> { (1..12).each { Parallel.run(numbers(_1)) } },
  "conflict" => -> { (1..12).each { Conflict.run(numbers(_1)) } },
  "threads" => -> { Threads.run },
  "async_interleaved" => -> { in_turns { AsyncInterleaved.run } },
  "cancelled" => -> { in_turns { Cancelled.run } },
  "objects" => -> { 2.times { Objects.run([Cart.new(7), Cart.new(8)]) } },
  "memo" => -> { puts Memos.run },
  "sampling" => -> { 40.times { Sampling.run } },
  "disabled" => -> { puts Disabled.run((1..10).to_a) }
}.freeze

Spanscope.init(program: "conformance", subtract_overhead: false, auto_flush: false)
SCENARIOS.fetch(ARGV.fetch(0)).call
begin
  Spanscope.flush
rescue Spanscope::Unavailable
  nil
end
