# frozen_string_literal: true

# Connects work on other threads and fibers with the call that started it.

require_relative "record"

module Spanscope
  # The call that was open in `Spanscope.propagate`, for work that runs elsewhere.
  class Context
    attr_reader :parent

    def initialize
      state = ::Thread.current[:spanscope] || Record.state
      @parent = state.on? ? state.current : 0
      @spawn = 0
      @track = nil
      @serial = 0
      # Attachments that have not ended yet.
      @open = 0
      @lock = ::Thread::Mutex.new
      start_spawn(state) if @parent.positive?
    end

    # Makes calls inside of the block children of the call.
    def attach
      return yield if @parent.zero?

      state = ::Thread.current[:spanscope] || Record.state
      return yield unless state.on?

      attachment = @lock.synchronize do
        # Used again after `join_point`.
        start_spawn(state) if @spawn.zero?
        @open += 1
        state.track.next_id
      end
      # The start of the work must be known before the work itself.
      @track.deliver(wait: true) if @track && !@track.equal?(state.track)
      state.attach(attachment, @spawn, @parent)
      begin
        yield
      ensure
        state.detach(attachment)
        # Whoever waits for this work goes on after it: the engine must know first.
        state.track.deliver unless @track.equal?(state.track)
        @lock.synchronize { @open -= 1 }
      end
    end

    # Calls a block or anything with `call` as part of the call.
    def run(callable = nil, *arguments, &block)
      attach { (callable || block).call(*arguments) }
    end

    # A proc that runs the block as part of the call, wherever it is called.
    def wrap(&block)
      proc { |*arguments| attach { block.call(*arguments) } }
    end

    # Declares that the call has waited for all the work it started here.
    def join_point
      return if @spawn.zero?

      state = ::Thread.current[:spanscope] || Record.state
      return unless state.on?

      state.events.push(Wire::KIND_JOIN, @spawn, @parent, Record.now)
      release(state) if @open.zero?
    end

    private

    def start_spawn(state)
      @track = state.track
      @spawn = @track.next_id
      state.events.push(Wire::KIND_SPAWN, @spawn, @parent, Record.now)
    end

    def release(state)
      spawn = @spawn
      @spawn = 0
      # On the track that knows the start, behind a `JOIN` that may still wait there.
      events = @track.number ? @track.events : state.events
      events.push(Wire::KIND_RELEASE, spawn, 0, Record.now)
    end
  end

  # What makes a thread part of the call that starts it: `Spanscope::Thread`, or every
  # thread after `Spanscope.patch`.
  module Attached
    def initialize(*arguments, &block)
      return super unless block

      context = Spanscope.propagate
      return super if context.parent.zero?

      ::Thread.current.thread_variable_get(:spanscope)&.deliver
      @spanscope_context = context
      name = @spanscope_name
      super(*arguments) do |*given|
        ::Thread.current.name = name if name
        context.attach { block.call(*given) }
      ensure
        Record.end_thread
      end
    end
    ruby2_keywords :initialize

    def join(*limit)
      found = super
      spanscope_waited
      found
    end

    def value
      found = super
      spanscope_waited
      found
    end

    private

    def spanscope_waited
      context = @spanscope_context
      return unless context && !alive?

      state = ::Thread.current[:spanscope]
      return unless state&.on? && state.current == context.parent

      @spanscope_context = nil
      context.join_point
    end
  end

  # `::Thread`, whose work belongs to the call that starts it.
  #
  #   worker = Spanscope::Thread.new(name: "worker") { load }
  #   worker.join
  class Thread < ::Thread
    include Attached

    def initialize(*arguments, name: nil, &block)
      @spanscope_name = name
      # Also outside of any call, where nothing else names it.
      state = ::Thread.current[:spanscope]
      return super(*arguments, &block) unless block && name && !state&.current&.positive?

      super(*arguments) do |*given|
        ::Thread.current.name = name
        block.call(*given)
      end
    end
  end

  class << self
    # Remembers the open call for work that is started now and runs elsewhere.
    def propagate
      Context.new
    end

    # Runs the callables at the same time, waits for all of them, and returns their
    # results. In a fiber of a scheduler each one runs in a fiber of its own; elsewhere
    # they run one after the other.
    #
    #   Spanscope.gather(-> { load(1) }, -> { load(2) })
    def gather(*jobs)
      return jobs.map(&:call) if !::Fiber.scheduler || ::Fiber.blocking?

      context = propagate
      done = ::Thread::Queue.new
      remaining = jobs.length
      results = Array.new(jobs.length)
      errors = []
      jobs.each_with_index do |job, position|
        ::Fiber.schedule do
          results[position] = context.run(job)
        rescue ::StandardError => e
          errors << e
        ensure
          # Wake the caller only once, when all of them are done.
          remaining -= 1
          done << true if remaining.zero?
        end
      end
      done.pop unless jobs.empty?
      context.join_point
      raise errors.first unless errors.empty?

      results
    end

    # Follows work through `Thread.new`, without a change to the program.
    def patch
      ::Thread.prepend(Attached) unless ::Thread <= Attached
    end
  end
end
