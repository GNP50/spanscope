# frozen_string_literal: true

module Spanscope
  # Measures what tracing one call costs, so that the engine can leave it out.
  #
  # A traced call reads the clock twice and appends two records. Part of that falls inside
  # the time of the call, the rest into its caller, where it would look like work.
  module Calibrate
    ROUNDS = 7
    CALLS = 200

    class << self
      # Nanoseconds inside and outside of a call, plain and under a root.
      def measure
        probe = Object.new.extend(Spanscope::Trace)
        holder = Class.new do
          extend Spanscope::Trace
          def plain; end
          trace name: "spanscope.calibrate"
          def traced; end
        end.new
        inner = pair = 1 << 60
        with_own_track do |events|
          # The fastest round: an estimate that is too high would hide real work.
          ROUNDS.times do
            events.clear
            start = Record.now
            index = 0
            while index < CALLS
              holder.plain
              index += 1
            end
            plain = Record.now - start
            start = Record.now
            index = 0
            while index < CALLS
              holder.traced
              index += 1
            end
            total = Record.now - start
            inside = 0
            3.step(events.size - 1, 8) { |at| inside += events[at + 4] - events[at] }
            inner = [inner, [0, inside - plain].max / CALLS].min
            pair = [pair, [0, total - plain].max / CALLS].min
          end
        end
        _ = probe
        outer = [0, pair - inner].max
        # Runs cost the same here: what they need in addition happens in the engine.
        [inner, outer, inner, outer]
      end

      # Events that no profile sees.
      def with_own_track
        thread = ::Thread.current
        previous = thread[:spanscope]
        storage = ::Fiber[:spanscope]
        track = Record::Track.new(-1, 0)
        thread[:spanscope] = Record::State.new(track, false, 0, nil)
        yield track.events
      ensure
        thread[:spanscope] = previous
        ::Fiber[:spanscope] = storage
      end
    end
  end
end
