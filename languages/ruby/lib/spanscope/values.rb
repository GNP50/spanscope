# frozen_string_literal: true

require_relative "wire"

module Spanscope
  # The canonical encoding of values: the same data has the same bytes in every language.
  #
  # The format is described in `site/src/content/docs/project/events.md`. Values are read
  # with the methods of the built-in classes, so that no code of the program runs.
  # Everything else, and anything that reading would consume, is unobservable.
  module Values
    # The engine refuses values nested deeper than 64.
    MAX_DEPTH = 60
    # Larger arguments are unobservable: comparing them would cost more than it tells.
    MAX_BYTES = 256 << 20

    # A list of a fixed length, for languages that have tuples. Ruby has none.
    Tuple = Struct.new(:items)
    # Elements of one type in a row, such as doubles.
    Buffer = Struct.new(:type, :bytes)

    NULL = Wire::TAG_NULL.chr.b.freeze
    UNOBSERVABLE = Wire::TAG_UNOBSERVABLE.chr.b.freeze

    INSTANCE_VARIABLES = ::Kernel.instance_method(:instance_variables)
    INSTANCE_VARIABLE_GET = ::Kernel.instance_method(:instance_variable_get)
    CLASS_OF = ::Kernel.instance_method(:class)
    MODULE_NAME = ::Module.instance_method(:name)
    ARRAY_EACH = ::Array.instance_method(:each)
    ARRAY_LENGTH = ::Array.instance_method(:length)
    HASH_EACH = ::Hash.instance_method(:each_pair)
    STRUCT_VALUES = ::Struct.instance_method(:to_a)
    DATA_FIELDS = defined?(::Data.define) ? ::Data.instance_method(:to_h) : nil
    private_constant :INSTANCE_VARIABLES, :INSTANCE_VARIABLE_GET, :CLASS_OF, :MODULE_NAME,
                     :ARRAY_EACH, :ARRAY_LENGTH, :HASH_EACH, :STRUCT_VALUES, :DATA_FIELDS

    # Classes registered with `Spanscope.tracked`: class => [name of the id, skipped names].
    @tracked = {}

    class << self
      attr_reader :tracked

      # The bytes of a value, or `nil` when a part of it cannot be read.
      #
      # With `every_object`, objects of any class are read field by field, as `track` does.
      def encode(value, every_object: false)
        out = String.new(encoding: Encoding::BINARY, capacity: 64)
        write(out, value, every_object, 0, nil) ? out : nil
      rescue StandardError, SystemStackError, NoMemoryError
        nil
      end

      def class_name(value)
        kind = CLASS_OF.bind_call(value)
        MODULE_NAME.bind_call(kind) || "anonymous"
      end

      def text(string)
        [string.bytesize].pack("L<") << string.b
      end

      private

      # Appends the value to `out`. False when something in it is unobservable.
      def write(out, value, every, depth, open)
        case value
        when ::NilClass then out << Wire::TAG_NULL
        when ::FalseClass then out << Wire::TAG_FALSE
        when ::TrueClass then out << Wire::TAG_TRUE
        when ::Integer then integer(out, value)
        when ::Float then out << Wire::TAG_FLOAT << [value].pack("E")
        when ::String then string(out, value)
        else
          return false if depth >= MAX_DEPTH

          open ||= {}.compare_by_identity
          return false if open.key?(value)

          open[value] = true
          begin
            return false unless container(out, value, every, depth + 1, open)
          ensure
            open.delete(value)
          end
        end
        raise RangeError, "too large" if out.bytesize > MAX_BYTES

        true
      end

      def integer(out, value)
        length = (value.abs.bit_length / 8) + 1
        out << Wire::TAG_INTEGER << [length].pack("L<")
        if length <= 8
          out << [value].pack("q<").byteslice(0, length)
        else
          unsigned = value & ((1 << (length * 8)) - 1)
          out << [unsigned.to_s(16).rjust(length * 2, "0")].pack("H*").reverse
        end
      end

      def string(out, value)
        kind = value.encoding
        if kind == Encoding::BINARY
          tag = Wire::TAG_BYTES
        elsif (kind == Encoding::UTF_8 || kind == Encoding::US_ASCII) && value.valid_encoding?
          tag = Wire::TAG_TEXT
        else
          # Another encoding, or broken text: the bytes and the name of the encoding.
          out << Wire::TAG_OBJECT << text("String") << Wire::TAG_NULL << [2].pack("L<")
          out << text("encoding") << Wire::TAG_TEXT << text(kind.name)
          out << text("bytes") << Wire::TAG_BYTES << text(value.b)
          return
        end
        out << tag << [value.bytesize].pack("L<") << (value.ascii_only? ? value : value.b)
      end

      def container(out, value, every, depth, open)
        registered = @tracked[CLASS_OF.bind_call(value)] unless @tracked.empty?
        return object(out, value, fields_of(value), registered, every, depth, open) if registered

        case value
        when ::Array then list(out, Wire::TAG_LIST, value, every, depth, open)
        when ::Hash then map(out, value, every, depth, open)
        when ::Symbol then simple(out, "Symbol", "name", value.name)
        when Tuple then list(out, Wire::TAG_TUPLE, value.items, every, depth, open)
        when Buffer
          out << Wire::TAG_BUFFER << text(value.type) << text(value.bytes)
        when IO::Buffer
          out << Wire::TAG_BUFFER << text("u8") << text(value.get_string)
        when ::Set then set(out, value, every, depth, open)
        when ::Struct then object(out, value, fields_of(value), nil, every, depth, open)
        when ::Range
          return false unless [value.begin, value.end].all? { |e| e.nil? || Numeric === e || String === e }

          simple(out, class_name(value), "value", value.inspect)
        when ::Rational, ::Complex then simple(out, class_name(value), "value", value.to_s)
        when ::Time then simple(out, "Time", "value", "#{value.to_r} #{value.utc_offset}")
        when ::Module
          name = MODULE_NAME.bind_call(value)
          return false unless name

          simple(out, class_name(value), "name", name)
        when ::Proc, ::Method, ::UnboundMethod, ::IO, ::Enumerator, ::Thread, ::Fiber, ::Binding
          false
        else
          if defined?(::Data.define) && ::Data === value
            object(out, value, DATA_FIELDS.bind_call(value).to_a, nil, every, depth, open)
          elsif defined?(::OpenStruct) && ::OpenStruct === value
            table = INSTANCE_VARIABLE_GET.bind_call(value, :@table)
            object(out, value, table.to_a, nil, every, depth, open)
          elsif every
            names = INSTANCE_VARIABLES.bind_call(value)
            !names.empty? && object(out, value, fields_of(value), nil, every, depth, open)
          else
            false
          end
        end
      end

      def fields_of(value)
        case value
        when ::Struct then value.class.members.zip(STRUCT_VALUES.bind_call(value))
        else
          if defined?(::Data.define) && ::Data === value
            DATA_FIELDS.bind_call(value).to_a
          else
            INSTANCE_VARIABLES.bind_call(value).map do |name|
              [name.name.delete_prefix("@"), INSTANCE_VARIABLE_GET.bind_call(value, name)]
            end
          end
        end
      end

      def simple(out, type, field, content)
        out << Wire::TAG_OBJECT << text(type) << Wire::TAG_NULL << [1].pack("L<") << text(field)
        string(out, content)
        true
      end

      def list(out, tag, items, every, depth, open)
        out << tag << [ARRAY_LENGTH.bind_call(items)].pack("L<")
        ARRAY_EACH.bind_call(items) do |item|
          return false unless write(out, item, every, depth, open)
        end
        true
      end

      def set(out, value, every, depth, open)
        encoded = []
        value.each do |item|
          one = String.new(encoding: Encoding::BINARY)
          return false unless write(one, item, every, depth, open)

          encoded << one
        end
        out << Wire::TAG_SET << [encoded.length].pack("L<")
        encoded.sort!.each { |one| out << one }
        true
      end

      def map(out, value, every, depth, open)
        entries = []
        HASH_EACH.bind_call(value) do |key, item|
          first = String.new(encoding: Encoding::BINARY)
          second = String.new(encoding: Encoding::BINARY)
          return false unless write(first, key, every, depth, open) && write(second, item, every, depth, open)

          entries << [first, second]
        end
        out << Wire::TAG_MAP << [entries.length].pack("L<")
        entries.sort_by!(&:first)
        entries.each { |key, item| out << key << item }
        true
      end

      def object(out, value, fields, registered, every, depth, open)
        id, skip = registered
        key = String.new(encoding: Encoding::BINARY)
        if id
          found = fields.find { |name, _| name.to_s == id }
          return false unless found && write(key, found[1], false, depth, open)
        elsif every
          key << Wire::TAG_ADDRESS << [::Kernel.instance_method(:object_id).bind_call(value)].pack("Q<")
        else
          key << Wire::TAG_NULL
        end
        fields = fields.reject { |name, _| skip.include?(name.to_s) } if skip && !skip.empty?
        out << Wire::TAG_OBJECT << text(class_name(value)) << key << [fields.length].pack("L<")
        fields.each do |name, content|
          out << text(name.to_s)
          return false unless write(out, content, every, depth, open)
        end
        true
      end
    end
  end
end
