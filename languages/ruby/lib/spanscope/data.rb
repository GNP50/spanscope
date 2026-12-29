# frozen_string_literal: true

# What a traced method tells about its data: `size`, `memo_probe`, `flow`, `track`.

require_relative "values"
require_relative "record"

module Spanscope
  # Options of `memo_probe`. Make one with `Spanscope.probe`.
  Probe = Struct.new(:key, :result, :values)
  # Data that a method reads and writes. Make one with `Spanscope.flow`.
  Flow = Struct.new(:reads, :writes, :result)

  class << self
    # Says what `memo_probe` compares.
    #
    # `key` gets the arguments and returns what the result depends on. `result` also
    # compares the results. `values` writes the most frequent arguments into the profile:
    # leave it out where they may hold passwords or personal data.
    def probe(key: nil, result: false, values: false)
      Probe.new(key, result, values)
    end

    # Declares which arguments a method reads and which it changes. An argument may be in
    # both. `"self.rows"` and `"@rows"` name a part of the receiver, and `"order.items"` a
    # part of an argument. `result` says that the return value is new data.
    def flow(reads: [], writes: [], result: false)
      Flow.new(reads.map(&:to_s), writes.map(&:to_s), result)
    end

    # Lets `track`, `flow`, and `memo_probe` read the objects of a class. `id` names the
    # attribute that tells which object it is, for example a primary key. Attributes in
    # `skip` do not count as part of its state.
    def tracked(cls, id: nil, skip: [])
      Values.tracked[cls] = [id&.to_s, skip.map(&:to_s)]
      cls
    end
  end

  # What a method declared about its data, at work.
  module Declared
    EXIT = Wire::FLAG_EXIT << 8
    MORE = Wire::FLAG_MORE << 8

    # Writes what one method declared, before and after each call.
    class Recorder
      def initialize(display, parameters, options)
        @display = display
        @names = parameters.filter_map { |type, id| id if id && type != :block }
        @size = options[:size]
        @probe = case options[:memo_probe]
                 when true then Spanscope.probe
                 when Hash then Spanscope.probe(**options[:memo_probe])
                 when Probe then options[:memo_probe]
                 end
        @flow = case options[:flow]
                when true then Spanscope.flow(reads: @names, result: true)
                when Hash then Spanscope.flow(**options[:flow])
                when Flow then options[:flow]
                end
        @track = Array(options[:track]).map(&:to_s)
        check("flow", @flow.reads + @flow.writes) if @flow
        check("track", @track)
      end

      def sized?
        !@size.nil?
      end

      # The arguments by name, for signatures that could not be written again.
      def positions(arguments)
        @names.zip(arguments).to_h
      end

      def before(state, call, receiver, arguments, keywords, named)
        start = Record.now
        values = nil
        guard do
          state.size(call, [measure(receiver, arguments, keywords).to_i, 0].max) if @size
          probe(state, call, receiver, arguments, keywords) if @probe
          if @flow && !@flow.reads.empty?
            accesses(state, call, 0, @flow.reads.map { |path| [path, pick(receiver, named, path)] })
          end
          @track.each { |path| tracked(state, call, 0, pick(receiver, named, path)) }
          values = [receiver, named]
        end
        worked(state, call, start)
        values
      end

      def after(state, call, values, result)
        return unless values

        start = Record.now
        receiver, named = values
        guard do
          if @probe&.result
            encoded = Values.encode(result)
            state.emit_payload(Wire::KIND_PROBE_RESULT, call, encoded) if encoded
          end
          if @flow
            writes = @flow.writes.map { |path| [path, pick(receiver, named, path)] }
            writes << ["result", result] if @flow.result
            accesses(state, call, EXIT, writes) unless writes.empty?
          end
          @track.each { |path| tracked(state, call, EXIT, pick(receiver, named, path)) }
        end
        worked(state, call, start)
      end

      private

      # A mistake here must not fail the program.
      def guard
        yield
      rescue StandardError => e
        Record.warn_once("#{@display}: its data was not recorded: #{e.message}")
      end

      def check(option, paths)
        paths.each do |path|
          first = path.split(".").first.to_s
          next if first == "self" || first.start_with?("@") || @names.include?(first.to_sym)

          raise ArgumentError, "#{option} names #{path.inspect}, which is no parameter of #{@display}"
        end
      end

      def measure(receiver, arguments, keywords)
        receiver.instance_exec(*arguments, **keywords, &@size)
      end

      def pick(receiver, named, path)
        first, *rest = path.split(".")
        value = if first == "self" then receiver
                elsif first.start_with?("@") then receiver.instance_variable_get(first)
                else named[first.to_sym]
                end
        rest.reduce(value) { |found, attribute| found.public_send(attribute) }
      end

      def probe(state, call, receiver, arguments, keywords)
        compared = if @probe.key
                     receiver.instance_exec(*arguments, **keywords, &@probe.key)
                   else
                     keywords.empty? ? arguments : [*arguments, keywords]
                   end
        encoded = Values.encode(compared)
        return state.emit(Wire::KIND_PROBE_ARGUMENTS, call) unless encoded

        state.emit_payload(Wire::KIND_PROBE_ARGUMENTS, call, encoded)
        return unless @probe.values

        text = compared.is_a?(Array) ? compared.map(&:inspect).join(", ") : compared.inspect
        state.emit_payload(Wire::KIND_PROBE_TEXT, call, text[0, 1000].scrub.encode(Encoding::UTF_8))
      end

      def accesses(state, call, flags, data)
        data.each_with_index do |(path, value), position|
          name = Record.name_id(path)
          next unless name

          more = position + 1 < data.length ? MORE : 0
          state.emit_payload(Wire::KIND_FLOW | flags | more, call, datum(value), name)
        end
      end

      # `(type name, address, size, value)`. The address shows that two calls wrote to the
      # same object, whatever it contained. Values that nobody can change have none.
      def datum(value)
        encoded = Values.encode(value) || Values::UNOBSERVABLE
        constant = case value
                   when nil, true, false, Numeric, Symbol, Range then true
                   when String then value.frozen?
                   else false
                   end
        out = [Wire::TAG_LIST, 4].pack("CL<")
        out << Wire::TAG_TEXT << Values.text(Values.class_name(value))
        if constant
          out << Wire::TAG_NULL << Wire::TAG_NULL
        else
          id = ::Kernel.instance_method(:object_id).bind_call(value)
          out << Wire::TAG_ADDRESS << [id].pack("Q<") << Values.encode(1)
        end
        out << encoded
      end

      def tracked(state, call, flags, value)
        encoded = Values.encode(value, every_object: true)
        state.emit_payload(Wire::KIND_TRACK | flags, call, encoded) if encoded
      end

      def worked(state, call, start)
        spent = Record.now - start
        state.emit(Wire::KIND_OVERHEAD, call, spent) if spent.positive?
      end
    end
  end
end
