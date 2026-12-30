# frozen_string_literal: true

# Collects events and hands them to the engine in blocks.
#
# Every thread has one buffer: an Array with four integers for each record. One `push`
# cannot be interrupted halfway, not even by a signal handler, and copying a whole block
# to the engine at once costs less than writing bytes for every event. The format is
# described in `site/src/content/docs/project/events.md`.
#
# A fiber shares the buffer of its thread. A fiber that resumes another one waits for it,
# like a call. But a fiber other than the first one may give up control while calls are
# open in it: such a call is marked as asynchronous at that moment, and suspended and
# resumed with its fiber.

require_relative "wire"
require_relative "version"

module Spanscope
  # Raised by explicit calls when nothing can be collected in this process.
  class Unavailable < RuntimeError; end

  # The default of an argument that the caller left out.
  UNSET = ::Object.new.freeze

  module Record
    # Words of a full block: 2048 events, 64 KiB.
    LIMIT = 4 * 2048
    # Calls of one thread are numbered in their own range, which needs no lock.
    SERIAL_SHIFT = 40

    START = Wire::KIND_START
    END_ = Wire::KIND_END
    CANCELLED = END_ | (Wire::FLAG_CANCELLED << 8)
    ROOT = Wire::FLAG_ROOT << 8
    ASYNC = Wire::FLAG_ASYNC << 8
    LAST = Wire::FLAG_LAST << 8
    PAYLOAD = Wire::FLAG_PAYLOAD << 8
    RESUME = Wire::KIND_RESUME
    SUSPEND = Wire::KIND_SUSPEND
    ATTACH = Wire::KIND_ATTACH
    DETACH = Wire::KIND_DETACH
    FAKE = ENV["SPANSCOPE_FAKE_CLOCK"] == "1"

    @fake_time = 0

    # A place in the code. The engine hears of it at its first call.
    class Place
      attr_reader :name, :file, :line, :tags, :flags
      attr_accessor :recorder

      def initialize(name, file, line, tags = [], root: false)
        @name = name
        @file = File.expand_path(file)
        @line = line
        @tags = tags.map(&:to_s)
        @flags = root ? ROOT : 0
        @head = nil
      end

      def head
        @head || register
      end

      # Whether every call tells the size of its input.
      def sized?
        @recorder ? @recorder.sized? : false
      end

      private

      def register
        site = Record.ffi.site(@name.to_s.scrub, @file.to_s.scrub, @line, @tags)
        @head = START | @flags | (site << 32)
      rescue StandardError => e
        Record.warn_once("a place of the program is not measured: #{e.message}")
        @head = 0
      end
    end

    # A call or an attachment that is open in a fiber that can be left.
    Frame = Struct.new(:id, :index, :generation, :at, :async, :spawn, :sized)

    # The buffer of one thread.
    class Track
      attr_reader :events, :serial, :thread, :generation
      attr_accessor :number, :first, :task_states
      # The fibers that resumed each other, outermost first, each with its state.
      attr_reader :chain

      def initialize(number, serial)
        @number = number
        @serial = serial
        @thread = ::Thread.current
        @seq = serial << SERIAL_SHIFT
        @events = []
        @lock = ::Thread::Mutex.new
        @generation = 0
        @pointer = nil
        @chain = []
        @first = nil
        @task_states = nil
      end

      def next_id
        @seq += 1
      end

      def current
        state = @chain.empty? ? @first : @chain.last[1]
        state ? state.current : 0
      end

      # `fiber` runs now. Fibers above it in the chain have given up control; one that is
      # not in the chain has just been resumed.
      def switch_to(fiber, state)
        at = @chain.rindex { |known, _| known.equal?(fiber) }
        # The first fiber of the thread is below all others.
        at = -1 if !at && ::Fiber.blocking?
        if at
          @chain.pop.last&.suspend while @chain.length > at + 1
          @chain << [fiber, state] if at.negative?
        else
          @chain << [fiber, state]
          state&.resume
        end
      end

      # A fiber that runs has got its state.
      def entered(fiber, state)
        if @chain.last && @chain.last[0].equal?(fiber)
          @chain.last[1] = state
        else
          @chain << [fiber, state]
        end
      end

      # Submits what was recorded. Never raises: the program goes on without it. A flush
      # waits for a delivery of another thread, but not forever.
      def deliver(wait: false)
        start = Record.now
        unless @lock.try_lock
          return unless wait && !@lock.owned?

          100.times do
            sleep 0.01
            break if @lock.try_lock
          end
          return unless @lock.owned?
        end
        begin
          count = @events.size
          return if count.zero? || @number.nil?

          words = @events.slice!(0, count)
          @generation += 1
          bytes = count * 8
          @pointer = ::FFI::MemoryPointer.new(:uint8, [bytes, LIMIT * 8].max, false) if @pointer.nil? || @pointer.size < bytes
          @pointer.put_array_of_uint64(0, words)
          Record.ffi.submit_at(@number, @pointer.address, bytes)
        rescue StandardError => e
          Record.lose(count.to_i / 4)
          Record.warn_once("events were lost: #{e.message}")
        ensure
          @lock.unlock
        end
        spent = Record.now - start
        # The engine takes this out of the time of the call that had to wait.
        @events.push(Wire::KIND_OVERHEAD, current, spent, Record.now) if spent.positive? && !wait
      end

      def forget
        @number = nil
        @events.clear
        @lock = ::Thread::Mutex.new
      end
    end

    # The open calls of one fiber.
    class State
      attr_reader :track, :events, :stack, :frames

      def initialize(track, task, base, owner)
        @track = track
        @events = track.events
        @stack = []
        # The call that was open when this fiber was made, and the fiber that had it.
        @base = base
        @owner = owner
        @frames = task ? [] : nil
        @suspended = 0
      end

      def on?
        !@track.number.nil?
      end

      # The innermost open call, 0 outside of any.
      def current
        @stack[-1] || inherited
      end

      # Begins a call and returns its number.
      def enter(place)
        head = place.head
        return 0 if head.zero?

        track = @track
        events = @events
        stack = @stack
        call = track.next_id
        parent = stack[-1] || inherited
        processor_time if head.anybits?(ROOT)
        at = FAKE ? Record.now : ::Process.clock_gettime(::Process::CLOCK_MONOTONIC, :nanosecond)
        events.push(head, call, parent, at)
        stack.push(call)
        ::Fiber[:spanscope] = call
        frame(place, call, at) if @frames
        call
      end

      def leave(place, call, completed)
        return if call.zero?

        stack = @stack
        if stack[-1] == call
          stack.pop
        else
          stack.delete(call)
        end
        ::Fiber[:spanscope] = stack[-1] || @base
        events = @events
        if @frames
          frame = @frames.pop
          events.push(SUSPEND, call, 0, Record.now) if frame&.async
        end
        processor_time if place.head.anybits?(ROOT)
        at = FAKE ? Record.now : ::Process.clock_gettime(::Process::CLOCK_MONOTONIC, :nanosecond)
        events.push(completed ? END_ : CANCELLED, call, 0, at)
        @track.deliver if events.size >= LIMIT
      end

      # What a fiber that can be left remembers about a call that has just started.
      def frame(place, call, at)
        index = @events.size - 4
        # The first call of a task of a scheduler is asynchronous like the task. The others
        # are until another fiber interrupts them: nobody knows before.
        task = !place.sized? && ::Fiber.scheduler && @frames.none? { |open| !open.spawn }
        if task
          @events[index] |= ASYNC
          @events.push(RESUME, call, 0, at)
        end
        @frames << Frame.new(call, index, @track.generation, at, task ? true : false, nil, false)
      end
      private :frame

      # Tells how busy the process is while a run is open.
      def processor_time
        return if FAKE || !defined?(::Process::CLOCK_PROCESS_CPUTIME_ID)

        used = ::Process.clock_gettime(::Process::CLOCK_PROCESS_CPUTIME_ID, :nanosecond)
        @events.push(Wire::KIND_PROCESSOR, 0, used, Record.now)
      end

      def emit(kind, call, value = 0, name = 0)
        @events.push(kind | (name << 32), call, value, Record.now)
        @track.deliver if @events.size >= LIMIT
      end

      # `kind` includes the flags.
      def emit_payload(kind, call, bytes, name = 0)
        length = bytes.bytesize
        padded = bytes.b
        padded << ("\0".b * (-length % Wire::RECORD_SIZE)) unless (length % Wire::RECORD_SIZE).zero?
        words = padded.unpack("Q<*")
        words.unshift(kind | PAYLOAD | (name << 32), call, length, Record.now)
        @events.concat(words)
        @track.deliver if @events.size >= LIMIT
      end

      def size(call, value)
        frame = @frames&.last
        if frame && frame.id == call
          return Record.warn_once("size is not recorded for a method that is asynchronous") if frame.async

          frame.sized = true
        end
        emit(Wire::KIND_SIZE, call, value)
      end

      # Makes the calls of this fiber children of `parent` until `detach`.
      def attach(attachment, spawn, parent)
        timed = !@frames.nil?
        @events.push(ATTACH | (timed ? ASYNC : 0), attachment, spawn, Record.now)
        @stack.push(parent)
        ::Fiber[:spanscope] = parent
        @frames&.push(Frame.new(attachment, nil, nil, nil, true, spawn, false))
      end

      def detach(attachment)
        @stack.pop
        ::Fiber[:spanscope] = @stack[-1] || @base
        @frames&.pop
        @events.push(DETACH | LAST | (@frames ? ASYNC : 0), attachment, 0, Record.now)
      end

      # A call that runs in pieces, such as the production of a lazy enumerator.
      def open_stream(place)
        head = place.head
        return 0 if head.zero?

        call = @track.next_id
        processor_time if head.anybits?(ROOT)
        @events.push(head | ASYNC, call, current, Record.now)
        call
      end

      def step(call)
        @events.push(RESUME, call, 0, Record.now)
        @stack.push(call)
        ::Fiber[:spanscope] = call
        @frames&.push(Frame.new(call, nil, nil, nil, true, nil, false))
      end

      def pause(call)
        @stack.pop
        ::Fiber[:spanscope] = @stack[-1] || @base
        @frames&.pop
        @events.push(SUSPEND, call, 0, Record.now)
      end

      def close_stream(place, call, completed)
        processor_time if place.head.anybits?(ROOT)
        @events.push(completed ? END_ : CANCELLED, call, 0, Record.now)
        @track.deliver if @events.size >= LIMIT
      end

      # The fiber is left: what is open in it stops, innermost first.
      def suspend
        return unless @frames

        @suspended = 0
        @frames.reverse_each do |frame|
          if frame.spawn
            @events.push(DETACH | ASYNC, frame.id, 0, Record.now)
          elsif frame.async || promote(frame)
            @events.push(SUSPEND, frame.id, 0, Record.now)
          else
            # Nothing below a call that goes on can stop.
            break
          end
          @suspended += 1
        end
      end

      def resume
        return if @suspended.zero?

        @frames.last(@suspended).each do |frame|
          if frame.spawn
            @events.push(ATTACH | ASYNC, frame.id, frame.spawn, Record.now)
          else
            @events.push(RESUME, frame.id, 0, Record.now)
          end
        end
        @suspended = 0
      end

      private

      def inherited
        return 0 if @base.zero?

        # The call may have returned since this fiber was made.
        @owner.stack.include?(@base) ? @base : (@base = 0)
      end

      # Turns a call that started as a synchronous one into an asynchronous one, which
      # needs its `START` to be still in the buffer.
      def promote(frame)
        return false unless frame.generation == @track.generation

        index = frame.index
        @events[index] |= ASYNC
        after = index + 4
        if frame.sized && (@events[after] & 0xff) == Wire::KIND_SIZE
          @events.slice!(after, 4)
          Record.warn_once("size is not recorded for a method that another fiber interrupts")
        end
        @events.insert(after, RESUME, frame.id, 0, frame.at)
        frame.async = true
      end
    end

    # What a fiber gets when nothing can be recorded for it.
    class Off
      def on?
        false
      end

      def current
        0
      end
    end
    OFF = Off.new.freeze

    @ffi = nil
    @tried = false
    @starting = false
    @collecting = false
    @child = false
    @forked = false
    @warned = {}
    @tracks = []
    @serial = 0
    @lock = ::Thread::Mutex.new
    @switches = nil
    @names = {}

    class << self
      attr_reader :collecting

      # `SPANSCOPE_ENABLED=0` turns the package off without a change to the program.
      def enabled?
        !%w[0 false off].include?(ENV.fetch("SPANSCOPE_ENABLED", "1").strip.downcase)
      end

      if FAKE
        def now
          @fake_time
        end

        # Lets time pass on the fake clock of the conformance suite.
        def advance(nanoseconds)
          @fake_time += nanoseconds
        end
      else
        def now
          ::Process.clock_gettime(::Process::CLOCK_MONOTONIC, :nanosecond)
        end
      end

      def warn_once(message)
        return if @warned[message]

        @warned[message] = true
        $stderr.puts("spanscope: #{message}")
      end

      # The engine, loaded once. Raises `Unavailable`.
      def ffi
        @ffi || load_library
      end

      # The state of the current fiber, made at its first event.
      def state
        found = ::Thread.current[:spanscope]
        return found if found

        ::Thread.current[:spanscope] = make_state
      rescue ::Ractor::IsolationError
        # Only the main Ractor is measured.
        OFF
      rescue StandardError => e
        warn_once("a thread is not measured: #{e.message}")
        OFF
      end

      # Registers a name once. `nil` when the engine takes no more names.
      def name_id(name)
        @names[name] ||= ffi.intern(name.to_s.scrub)
      rescue StandardError
        nil
      end

      def lose(events)
        @ffi.lose(events) if @ffi && events.positive?
      rescue StandardError
        nil
      end

      # Starts the collection. Raises when that is impossible.
      def start(**settings)
        @starting = true
        begin
          begin_collection(settings)
        ensure
          @tried = true
          @starting = false
        end
      end

      def tried?
        @tried
      end

      # Writes everything recorded until now and returns the path of the profile.
      def flush
        raise Unavailable, "spanscope collects nothing in this process" unless @collecting

        @tracks.dup.each { |track| track.deliver(wait: true) }
        @lock.synchronize { sweep }
        number = ::Thread.current.thread_variable_get(:spanscope)&.number
        ffi.flush(number, now)
      end

      # The last delivery of a thread that is about to end.
      def end_thread
        track = ::Thread.current.thread_variable_get(:spanscope)
        return unless track&.number

        track.deliver(wait: true)
        @lock.synchronize { @tracks.delete(track) }
        ffi.track_close(track.number)
        track.number = nil
      rescue StandardError => e
        warn_once("events were lost: #{e.message}")
      end

      def after_fork
        @child = true
        # A server that only waits to be forked: its children start on their own.
        return unless @tried

        @collecting = false
        @forked = true
        @lock = ::Thread::Mutex.new
        @tracks.each(&:forget)
        ::Thread.current[:spanscope] = nil
        ::Thread.current.thread_variable_set(:spanscope, nil)
      end

      private

      def load_library
        require_relative "ffi"
        version = ::SpanscopeFfi.contract_version
        unless version == Wire::CONTRACT_VERSION
          raise Unavailable, "the library speaks version #{version} of the event format, this " \
                             "package version #{Wire::CONTRACT_VERSION}; reinstall spanscope-ruby"
        end
        @ffi = ::SpanscopeFfi
      rescue ::LoadError, ::FFI::NotFoundError => e
        raise Unavailable, "could not load the spanscope library: #{e.message.lines.first&.strip}"
      end

      def make_state
        track = ::Thread.current.thread_variable_get(:spanscope) || make_track
        return OFF unless track

        # A fiber that a scheduler or `resume` can leave.
        task = !::Fiber.blocking?
        base = 0
        owner = nil
        inherited = ::Fiber[:spanscope]
        if inherited && inherited >> SERIAL_SHIFT == track.serial
          owner = [track.first, *track.task_states&.keys].compact.find { |s| s.stack.include?(inherited) }
          base = inherited if owner
        end
        state = State.new(track, task, base, owner)
        if task
          watch_switches
          (track.task_states ||= ::ObjectSpace::WeakMap.new)[state] = true
        else
          track.first ||= state
        end
        track.entered(::Fiber.current, state)
        state
      end

      def make_track
        return nil unless enabled?

        if !@tried && !@starting
          @lock.synchronize do
            next if @tried || @starting

            begin
              start
            rescue StandardError => e
              warn_once("#{e.message}; the program runs without a profile")
            end
          end
        end
        warn_once("a process made by fork writes no profile") if @forked
        number = nil
        serial = 0
        if @collecting
          main = ::Thread.current == ::Thread.main
          # Called the same in every language.
          name = main ? "main" : ::Thread.current.name
          @lock.synchronize do
            sweep
            serial = (@serial += 1)
          end
          number = ffi.track_open(name)
        end
        track = Track.new(number, serial)
        @lock.synchronize { @tracks << track }
        ::Thread.current.thread_variable_set(:spanscope, track)
        track
      end

      # Ends the tracks of threads that are gone.
      def sweep
        @tracks.reject! do |track|
          next false if track.thread.alive?

          track.deliver
          ffi.track_close(track.number) if track.number
          true
        end
      rescue StandardError
        nil
      end

      def watch_switches
        return if @switches

        @switches = ::TracePoint.new(:fiber_switch) { switched }
        @switches.enable
      end

      def switched
        thread = ::Thread.current
        track = thread.thread_variable_get(:spanscope)
        return unless track&.number

        state = thread[:spanscope]
        start = now
        track.switch_to(::Fiber.current, state.is_a?(State) ? state : nil)
        spent = now - start
        track.events.push(Wire::KIND_OVERHEAD, track.current, spent, now) if spent.positive?
      end

      def begin_collection(settings)
        engine = ffi
        runtime = engine::Runtime.new(
          language: "ruby",
          version: RUBY_VERSION,
          package: "spanscope-ruby",
          package_version: VERSION,
          # Without a global lock, threads compute at the same time.
          parallelism: RUBY_ENGINE == "ruby" ? engine::Parallelism::WAITS : engine::Parallelism::THREADS
        )
        auto_flush = settings.delete(:auto_flush)
        auto_flush = !%w[0 false no].include?(ENV.fetch("SPANSCOPE_AUTO_FLUSH", "1")) if auto_flush.nil?
        format = settings.delete(:format)
        format &&= engine::OutputFormat.const_get(format.to_s.upcase)
        settings[:program] ||= File.basename($PROGRAM_NAME, ".*")
        settings[:output] = own_output(settings[:output]) if @child
        settings[:sample_rate] &&= settings[:sample_rate].to_f
        engine.start(engine::Config.new(origin_ns: FAKE ? 0 : now, format: format, **settings), runtime)
        @collecting = true
        flush_at_exit if auto_flush
        return if FAKE

        require_relative "calibrate"
        engine.calibrate(*Calibrate.measure)
      end

      # Every process writes its own profile: `shop.json` becomes `shop.1234.json`.
      def own_output(output)
        path = output || ENV["SPANSCOPE_OUTPUT"] || "spanscope.json"
        extension = File.extname(path)
        "#{path.delete_suffix(extension)}.#{::Process.pid}#{extension}"
      end

      def flush_at_exit
        owner = ::Process.pid
        at_exit do
          next unless @collecting && ::Process.pid == owner

          begin
            flush
          rescue StandardError => e
            warn_once("could not write the profile: #{e.message}")
          end
        end
      end
    end

    # `fork` turns collection off in the child.
    module Forked
      def _fork
        pid = super
        Record.after_fork if pid.zero?
        pid
      end
    end
    ::Process.singleton_class.prepend(Forked) if ::Process.respond_to?(:_fork)
  end
end
