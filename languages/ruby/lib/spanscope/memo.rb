# frozen_string_literal: true

# `memo`: keeps the results of a method that depends only on its arguments.

require_relative "values"
require_relative "record"

module Spanscope
  # A cached result differs from a new one: the method depends on something else.
  class VerifyError < StandardError; end

  # Counters of a cache. `bytes` is estimated, and only counted with `max_bytes`.
  MemoStats = Struct.new(:hits, :misses, :inserts, :evictions, :bypasses, :verify_failures, :entries, :bytes)

  # The caches of all `memo` methods.
  module Memo
    MAIN = TOPLEVEL_BINDING.receiver

    @caches = []

    class << self
      attr_reader :caches

      def check(owner, name, options)
        unless %i[skip clear].include?(options[:on_full].to_sym)
          raise ArgumentError, "on_full is :skip or :clear"
        end
        return if options[:key] || !owner.instance_of?(::Class) || owner.singleton_class? || owner == ::Object

        raise TypeError, "#{owner}##{name}: say with key: ->(...) { [...] } which parts of the object " \
                         "the result depends on"
      end
    end

    # The results of one method.
    class Cache
      attr_reader :name

      def initialize(display, options)
        @name = (options[:name] || display).to_s
        @key = options[:key]
        @max_entries = options[:max_entries]
        @max_bytes = options[:max_bytes]
        @clear = options[:on_full].to_sym == :clear
        @toggle = options[:toggle]
        @verify = options[:verify]
        @cache_none = options[:cache_none]
        @results = {}
        @bytes = 0
        # `MEMO_HIT` to `MEMO_VERIFY_FAILURE`.
        @counts = [0] * 6
        @lock = ::Thread::Mutex.new
        Memo.caches << self
      end

      def fetch(receiver, arguments, keywords)
        if @toggle && ENV[@toggle] == "0"
          count(Wire::MEMO_BYPASS)
          outcome("bypass")
          return yield
        end
        encoded = Values.encode(compared(receiver, arguments, keywords))
        unless encoded
          raise TypeError, "#{@name}: an argument cannot be compared by its content; " \
                           "say with key: what the result depends on"
        end
        found = @results[encoded]
        if found
          count(Wire::MEMO_HIT)
          outcome("hit")
          result = found[0]
          if @verify == true || (@verify && ENV[@verify.to_s] == "1")
            unless same?(result, yield)
              count(Wire::MEMO_VERIFY_FAILURE)
              raise VerifyError, "#{@name} returned another result for the same arguments: it depends " \
                                 "on something that is not part of the key"
            end
          end
          return result
        end
        count(Wire::MEMO_MISS)
        outcome("miss")
        # No lock is held here: two threads may compute the same result.
        result = yield
        return result if result.nil? && !@cache_none

        insert(encoded, result)
      end

      def clear
        entries = @lock.synchronize do
          held = @results.length
          @results.clear
          @bytes = 0
          held
        end
        tell(Wire::MEMO_ENTRIES, 0)
        tell(Wire::MEMO_BYTES, 0)
        entries
      end

      def stats
        @lock.synchronize { [*@counts, @results.length, @bytes] }
      end

      private

      def compared(receiver, arguments, keywords)
        return receiver.instance_exec(*arguments, **keywords, &@key) if @key

        values = keywords.empty? ? arguments : [*arguments, keywords]
        case receiver
        when ::Module then [receiver.name, *values]
        when MAIN then values
        # A method of a mixin: each object has results of its own.
        else [::Kernel.instance_method(:object_id).bind_call(receiver), *values]
        end
      end

      def insert(key, result)
        size = @max_bytes ? key.bytesize + (Values.encode(result)&.bytesize || 0) : 0
        dropped = 0
        entries = bytes = 0
        kept = @lock.synchronize do
          # Another thread was faster. Everybody gets the same object.
          next @results[key] if @results.key?(key)

          held = @results.length
          if (@max_entries && held >= @max_entries) || (@max_bytes && @bytes + size > @max_bytes)
            next [result] unless @clear && !(@max_bytes && size > @max_bytes) && @max_entries != 0

            @results.clear
            dropped = held
            @bytes = 0
          end
          @results[key] = [result]
          @bytes += size
          entries = @results.length
          bytes = @bytes
          nil
        end
        return kept[0] if kept

        count(Wire::MEMO_EVICTION, dropped) if dropped.positive?
        count(Wire::MEMO_INSERT)
        tell(Wire::MEMO_ENTRIES, entries)
        tell(Wire::MEMO_BYTES, bytes)
        result
      end

      def same?(first, second)
        encoded = Values.encode(first)
        encoded ? encoded == Values.encode(second) : first == second
      end

      def count(operation, amount = 1)
        @lock.synchronize { @counts[operation] += amount }
        tell(operation, amount)
      end

      def tell(operation, amount)
        return unless Record.enabled?

        state = ::Thread.current[:spanscope] || Record.state
        return unless state.on?

        name = Record.name_id(@name)
        state.emit(Wire::KIND_MEMO, operation, amount, name) if name
      end

      # `memo.<name>` of the run says whether it needed the method.
      def outcome(what)
        state = ::Thread.current[:spanscope]
        return unless state&.on?

        call = state.current
        name = Record.name_id("memo.#{@name}") if call.positive?
        state.emit_payload(Wire::KIND_ATTRIBUTE, call, what, name) if name
      end
    end
  end

  class << self
    # The counters of the methods cached under `name`, added up.
    def memo_stats(name)
      found = Memo.caches.select { |cache| cache.name == name.to_s }.map(&:stats)
      MemoStats.new(*found.transpose.map(&:sum)) unless found.empty?
    end

    # Empties the caches called `name` and returns how many results they held.
    def memo_clear(name)
      Memo.caches.select { |cache| cache.name == name.to_s }.sum(&:clear)
    end
  end
end
