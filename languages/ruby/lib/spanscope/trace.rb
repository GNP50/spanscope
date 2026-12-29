# frozen_string_literal: true

# `trace` and `memo` for methods.
#
# A marked method is replaced, in the class that defines it, by a method with the same
# parameters and visibility that calls the original one. So `private`, `module_function`,
# `super`, blocks, and keyword arguments keep working.

require_relative "record"
require_relative "data"
require_relative "memo"

module Spanscope
  # The generated methods refer to these by constant: the fastest way, which also a
  # `Ractor` can take as long as it does not reach them.
  module Generated
  end

  # `extend Spanscope::Trace` in a class or module, or at the top of a script, gives
  # `trace` and `memo`. Put them in front of a `def`, or call them with its name.
  module Trace
    # Notes what `def` has just defined, and marks it if a mark is waiting.
    module Hooks
      def method_added(name)
        super
        Wrap.defined(self, name, false)
      end

      def singleton_method_added(name)
        super
        Wrap.copy(self, name)
        Wrap.defined(self, name, true)
      end
    end

    def self.extended(base)
      super
      if base.is_a?(::Module)
        base.singleton_class.prepend(Hooks)
      else
        # The top of a script: its methods are private methods of `Object`.
        ::Object.singleton_class.prepend(Hooks)
      end
    end

    # Measures every call of a method.
    #
    #   trace root: true
    #   def run(order) = ...
    #
    #   trace def parse(rows) = ...
    #
    # `root` makes each call a run of its own in the report. `size` gets the arguments and
    # returns how large the input is. `memo_probe` finds calls with repeated arguments,
    # `flow` declares which data a call reads and writes, and `track` names the arguments
    # whose changes are followed.
    def trace(method = nil, name: nil, root: false, tags: [], size: nil, memo_probe: false, flow: false, track: [])
      Wrap.mark(self, method, :trace, { name: name, root: root, tags: tags, size: size,
                                        memo_probe: memo_probe, flow: flow, track: track })
    end

    # Keeps the results of a pure method. See `Spanscope::Memo`.
    def memo(method = nil, key: nil, max_entries: nil, max_bytes: nil, on_full: :skip, toggle: nil,
             verify: false, name: nil, cache_none: false)
      Wrap.mark(self, method, :memo, { key: key, max_entries: max_entries, max_bytes: max_bytes,
                                       on_full: on_full, toggle: toggle, verify: verify, name: name,
                                       cache_none: cache_none })
    end

    # Traces the public methods that the class or module defines itself, also the ones on
    # the module itself. With `include_private`, the private ones too.
    def trace_methods(include_private: false)
      return self unless Record.enabled?

      [self, singleton_class].each do |owner|
        names = owner.public_instance_methods(false)
        names += owner.private_instance_methods(false) + owner.protected_instance_methods(false) if include_private
        names.reject { |found| found.start_with?("__spanscope") || Wrap.wrapped?(owner, found) }
             .sort_by { |found| owner.instance_method(found).source_location || ["", 0] }
             .each do |found|
          next if owner == singleton_class && owner.instance_method(found).owner != owner

          Wrap.wrap(owner, found, { trace: {} })
        end
      end
      self
    end

    # Lets `track`, `flow`, and `memo_probe` read the objects of this class, and says which
    # attribute tells which object it is.
    def tracked(id: nil, skip: [])
      Spanscope.tracked(self, id: id, skip: skip)
    end
  end

  # Replaces methods.
  module Wrap
    # A method name that `def` accepts.
    PLAIN = %r{\A(?:(?:[A-Za-z_]|[^\x00-\x7F])(?:[A-Za-z0-9_]|[^\x00-\x7F])*[?!=]?|\[\]=?|[+\-*/%&|^~!<>=]+@?)\z}.freeze
    PARAMETER = /\A[\p{Lower}_][\p{Alnum}_]*\z/.freeze
    KEYWORDS = %w[BEGIN END alias and begin break case class def defined? do else elsif end ensure false for
                  if in module next nil not or redo rescue retry return self super then true undef unless
                  until when while yield it].freeze
    private_constant :PLAIN, :PARAMETER, :KEYWORDS

    @lock = ::Thread::Mutex.new
    # Marks that wait for the next `def`, and what `def` defined last, by module.
    @pending = {}.compare_by_identity
    @last = {}.compare_by_identity
    @wrapped = {}
    # The original methods behind the marked methods of a module, by the name they have.
    @hidden = {}
    @count = 0

    class << self
      def mark(receiver, method, kind, options)
        owner = receiver.is_a?(::Module) ? receiver : ::Object
        unless method
          ((@pending[owner] ||= {})[kind] = options)
          return nil
        end
        target = @last[owner] == [method.to_sym, true] && !copy?(owner, method.to_sym) ? owner.singleton_class : owner
        unless target.method_defined?(method) || target.private_method_defined?(method)
          target = owner.singleton_class
        end
        wrap(target, method.to_sym, { kind => options })
        method
      end

      def defined(owner, name, singleton)
        return if ::Thread.current.thread_variable_get(:spanscope_wrapping)
        return if name.start_with?("__spanscope")

        @last[owner] = [name, singleton]
        marks = @pending.delete(owner)
        wrap(singleton ? owner.singleton_class : owner, name, marks) if marks
      end

      # `module_function` copies a method to its module. The copy gets what the method has.
      def copy(owner, name)
        return if ::Thread.current.thread_variable_get(:spanscope_wrapping)
        return unless @hidden.key?([owner.object_id, name]) && copy?(owner, name)

        wrapper = owner.instance_method(name)
        ::Thread.current.thread_variable_set(:spanscope_wrapping, true)
        begin
          module_side = owner.singleton_class
          @hidden[[owner.object_id, name]].each do |hidden, original|
            module_side.send(:define_method, hidden, original)
            module_side.send(:private, hidden)
          end
          module_side.send(:define_method, name, wrapper)
          @wrapped[[module_side.object_id, name]] = true
        ensure
          ::Thread.current.thread_variable_set(:spanscope_wrapping, false)
        end
      end

      def wrapped?(owner, name)
        @wrapped.key?([owner.object_id, name])
      end

      # Applies `memo` first and `trace` around it, whatever the order of the marks.
      def wrap(owner, name, marks)
        # A cache works with and without a profile.
        if marks[:memo]
          Memo.check(owner, name, marks[:memo])
          replace(owner, name, :memo, marks[:memo])
        end
        replace(owner, name, :trace, marks[:trace]) if marks[:trace] && Record.enabled?
      end

      private

      # Whether the module has a copy of its instance method `name`.
      def copy?(owner, name)
        return false unless owner.instance_of?(::Module)
        return false unless owner.method_defined?(name) || owner.private_method_defined?(name)
        return false unless owner.singleton_class.method_defined?(name, false)

        owner.singleton_class.instance_method(name).source_location == owner.instance_method(name).source_location
      end

      def replace(owner, name, kind, options)
        original = owner.instance_method(name)
        file, line = original.source_location
        file ||= "unknown"
        line ||= 0
        visibility = if owner.private_method_defined?(name) then :private
                     elsif owner.protected_method_defined?(name) then :protected
                     else :public
                     end
        number = @lock.synchronize { @count += 1 }
        display = options[:name] || display_name(owner, name)
        parameters = original.parameters
        constants = []
        if kind == :trace
          place = Record::Place.new(display, file, line, options[:tags] || [], root: options[:root])
          if options[:size] || options[:memo_probe] || options[:flow] || (options[:track] && !Array(options[:track]).empty?)
            place.recorder = Declared::Recorder.new(display, parameters, options)
          end
          constants << define("P#{number}", place)
          recorder = place.recorder
        else
          recorder = Memo::Cache.new(display, options)
          constants << define("C#{number}", recorder)
        end

        ::Thread.current.thread_variable_set(:spanscope_wrapping, true)
        begin
          hidden = :"__spanscope_#{number}"
          owner.send(:alias_method, hidden, name)
          owner.send(:private, hidden)
          target = "#{hidden}("
          (@hidden[[owner.object_id, name]] ||= []) << [hidden, original] if owner.instance_of?(::Module)
          code = source(name, parameters, target, constants.first, kind, recorder)
          PLAIN.match?(name) or raise SyntaxError, "a name that `def` cannot use"
          owner.module_eval(code, file, [line, 1].max)
          owner.send(visibility, name)
          @wrapped[[owner.object_id, name]] = true
          copied = true
        rescue SyntaxError => e
          Record.warn_once("#{display} is not measured: #{e.message.lines.first&.strip}")
        ensure
          ::Thread.current.thread_variable_set(:spanscope_wrapping, false)
        end
        # A copy made before the mark, as by `module_function` without names.
        copy(owner, name) if copied
      end

      def define(name, value)
        Generated.const_set(name, value)
        name
      end

      def display_name(owner, name)
        if owner.singleton_class?
          attached = owner.respond_to?(:attached_object) ? owner.attached_object : nil
          return "#{attached.name}.#{name}" if attached.is_a?(::Module) && attached.name

          return name.to_s
        end
        return name.to_s if owner == ::Object || !owner.name

        "#{owner.name}##{name}"
      end

      # The parameters as written, and how to pass them on. `nil` when they cannot be
      # written again.
      def signature(parameters)
        declared = []
        parameters.each do |type, id|
          return nil if type != :block && (!id || !PARAMETER.match?(id) || KEYWORDS.include?(id.to_s))

          declared << case type
                      when :req then id.to_s
                      when :opt then "#{id} = ::Spanscope::UNSET"
                      when :rest then "*#{id}"
                      when :keyreq then "#{id}:"
                      when :key then "#{id}: ::Spanscope::UNSET"
                      when :keyrest then "**#{id}"
                      when :nokey then "**nil"
                      when :block then next
                      end
        end
        declared << "&__b"
        declared.join(", ")
      end

      # The lines that collect what the caller passed, leaving out what it did not.
      def collect(parameters)
        lines = ["__a = []", "__k = {}", "__n = {}"]
        parameters.each do |type, id|
          given = "::Spanscope::UNSET.equal?(#{id})"
          case type
          when :req then lines << "__a << #{id}" << "__n[:#{id}] = #{id}"
          when :opt then lines << "(__a << #{id}; __n[:#{id}] = #{id}) unless #{given}"
          when :rest then lines << "__a.concat(#{id})" << "__n[:#{id}] = #{id}"
          when :keyreq then lines << "__k[:#{id}] = #{id}" << "__n[:#{id}] = #{id}"
          when :key then lines << "(__k[:#{id}] = #{id}; __n[:#{id}] = #{id}) unless #{given}"
          when :keyrest then lines << "__k.merge!(#{id})" << "__n[:#{id}] = #{id}"
          end
        end
        lines
      end

      def source(name, parameters, target, constant, kind, recorder)
        declared = signature(parameters)
        types = parameters.map(&:first)
        generic = declared.nil?
        # Delegation with `ruby2_keywords` must go on working.
        passes_keywords = generic || (types.include?(:rest) && !types.intersect?(%i[key keyreq keyrest nokey]))
        optional = types.include?(:opt) || types.include?(:key)
        join = ->(arguments) { "#{target}#{arguments})" }

        if generic
          declared = "*__args, &__b"
          call = join.call("*__args, &__b")
          collected = [
            "__a = __args.dup",
            "__k = (__a.last.is_a?(::Hash) && ::Hash.ruby2_keywords_hash?(__a.last)) ? __a.pop : {}",
            "__n = {}"
          ]
          recorder && collected << "__n = ::Spanscope::Generated::#{constant}.positions(__a)" if kind == :trace
        else
          collected = recorder ? collect(parameters) : []
          if optional
            collected = collect(parameters)
            call = join.call("*__a, **__k, &__b")
          else
            forwarded = parameters.filter_map do |type, id|
              case type
              when :req then id.to_s
              when :rest then "*#{id}"
              when :keyreq then "#{id}: #{id}"
              when :keyrest then "**#{id}"
              end
            end
            call = join.call((forwarded << "&__b").join(", "))
          end
        end
        # A plain method needs the collected arguments only when some are optional.
        early = optional && !generic ? collected : []
        late = optional && !generic ? [] : collected

        body = kind == :trace ? trace_body(call, constant, recorder, late) : memo_body(call, constant, late)
        define = "def #{name}(#{declared})"
        define = "ruby2_keywords #{define}" if passes_keywords
        "#{define}\n#{(early + body).join("\n")}\nend\n"
      end

      def trace_body(call, constant, recorder, collected)
        place = "::Spanscope::Generated::#{constant}"
        lines = [
          "__s = ::Thread.current[:spanscope] || ::Spanscope::Record.state",
          "return #{call} unless __s.on?",
          *collected,
          "__c = __s.enter(#{place})",
          "__ok = true",
          "begin"
        ]
        if recorder
          lines.push("__v = #{place}.recorder.before(__s, __c, self, __a, __k, __n)",
                     "__r = #{call}",
                     "#{place}.recorder.after(__s, __c, __v, __r)",
                     "__r")
        else
          lines << call
        end
        lines.push("rescue ::Exception", "__ok = false", "raise", "ensure",
                   "__s.leave(#{place}, __c, __ok)", "end")
      end

      def memo_body(call, constant, collected)
        [*collected, "::Spanscope::Generated::#{constant}.fetch(self, __a, __k) { #{call} }"]
      end
    end
  end

  # Where the names of `span` are, by name.
  @spans = {}

  class << self
    # Measures a block.
    #
    #   Spanscope.span("parse") { rows.map { parse(_1) } }
    #
    # One name is one function in the profile: the first use of a name tells where it is.
    def span(name, root: false, tags: [])
      state = ::Thread.current[:spanscope] || Record.state
      return yield unless state.on?

      place = @spans[root ? [name] : name] ||= begin
        at = caller_locations(1, 1)&.first
        Record::Place.new(name.to_s, at&.absolute_path || at&.path || "unknown", at&.lineno || 0, tags, root: root)
      end
      call = state.enter(place)
      completed = true
      begin
        yield
      rescue ::Exception
        completed = false
        raise
      ensure
        state.leave(place, call, completed)
      end
    end

    # Measures an enumerator element by element: one call, which is active only while it
    # produces the next element, not while the caller works with one.
    #
    #   Spanscope.lazy("rows", file.each_line.lazy.map { parse(_1) })
    def lazy(name, source)
      return source unless Record.enabled?

      at = caller_locations(1, 1)&.first
      place = @spans[[:lazy, name]] ||= Record::Place.new(name.to_s, at&.absolute_path || "unknown", at&.lineno || 0)
      Enumerator.new { |out| produce(place, source, out) }.lazy
    end

    # Declares the size of the input of the innermost traced method.
    def size(value)
      state = ::Thread.current[:spanscope]
      return unless state&.on?

      call = state.current
      state.size(call, value.to_i.clamp(0, (1 << 64) - 1)) if call.positive?
    end

    private

    def produce(place, source, out)
      state = ::Thread.current[:spanscope] || Record.state
      return source.each { |item| out << item } unless state.on?

      call = state.open_stream(place)
      return source.each { |item| out << item } if call.zero?

      running = false
      completed = true
      begin
        state.step(call)
        running = true
        source.each do |item|
          running = false
          state.pause(call)
          out << item
          state.step(call)
          running = true
        end
      rescue ::Exception
        completed = false
        raise
      ensure
        state.pause(call) if running
        state.close_stream(place, call, completed)
      end
    end
  end
end
