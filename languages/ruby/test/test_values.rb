# frozen_string_literal: true

require "minitest/autorun"
require "json"
require "set"
require_relative "../lib/spanscope"

# The vectors of `conformance/values.json`: every language has the same bytes for them.
class ValuesTest < Minitest::Test
  VECTORS = JSON.parse(File.read(File.expand_path("../../../conformance/values.json", __dir__)))
  Values = Spanscope::Values

  # Ruby has no tuples, typed arrays, or value that a test could call unobservable.
  def build((kind, *rest))
    content = rest[0]
    case kind
    when "null" then nil
    when "bool" then content
    when "integer" then Integer(content, 10)
    when "float" then [content].pack("H*").unpack1("G")
    when "text" then content.dup
    when "bytes" then [content].pack("H*")
    when "list" then content.map { build(_1) }
    when "tuple" then Values::Tuple.new(content.map { build(_1) })
    when "set" then content.map { build(_1) }.to_set
    when "map" then content.to_h { |key, value| [build(key), build(value)] }
    when "buffer" then Values::Buffer.new(content, [rest[1]].pack("H*"))
    when "unobservable" then $stdin
    else flunk("unknown kind #{kind}")
    end
  end

  def test_vectors
    VECTORS.each do |vector|
      kind, name, key, fields = vector["value"]
      expected = vector["bytes"]
      if kind == "object"
        assert_equal expected, object(name, build(key), fields), vector.inspect
        next
      end
      encoded = Values.encode(build(vector["value"]))
      if expected.end_with?("0e")
        assert_nil encoded, vector.inspect
      else
        assert_equal expected, encoded.unpack1("H*"), vector.inspect
      end
    end
  end

  # An object of a registered class with the name and fields of the vector.
  def object(name, id, fields)
    names = fields.map { _1[0].to_sym }
    names.unshift(:key) if id
    kind = Class.new(Struct.new(*names))
    # The name of the class is part of the value.
    Object.send(:remove_const, name) if Object.const_defined?(name, false)
    Object.const_set(name, kind)
    Spanscope.tracked(kind, id: (:key if id), skip: (id ? [:key] : []))
    values = fields.map { build(_1[1]) }
    values.unshift(id) if id
    Values.encode(kind.new(*values)).unpack1("H*")
  end

  def test_what_reading_would_change_is_unobservable
    [$stdin, [1].each, [1].lazy, -> {}, Object.new, Thread.current].each do |value|
      assert_nil Values.encode([value]), value.inspect
    end
  end

  def test_ruby_values_differ
    values = [:a, "a", "a".b, ["a"], { "a" => nil }, Set["a"], (1..2), Rational(1, 2), 1, 1.0]
    encoded = values.map { Values.encode(_1) }
    refute_includes encoded, nil
    assert_equal encoded.length, encoded.uniq.length
    assert_equal Values.encode({ a: 1, b: 2 }), Values.encode({ b: 2, a: 1 })
  end

  def test_data_and_structs_are_read_field_by_field
    point = Data.define(:x, :y)
    assert_equal Values.encode(point.new(1, 2)), Values.encode(point.new(1, 2))
    refute_equal Values.encode(point.new(1, 2)), Values.encode(point.new(2, 1))
    refute_nil Values.encode(Struct.new(:x).new(1))
  end

  def test_no_method_of_the_program_is_called
    kind = Class.new(Array) do
      def each = raise("called")
      def length = raise("called")
      def hash = raise("called")
    end
    assert_equal Values.encode([1]), Values.encode(kind.new([1]))
  end

  def test_cycles_and_depth
    cycle = []
    cycle << cycle
    assert_nil Values.encode(cycle)
    deep = 1
    100.times { deep = [deep] }
    assert_nil Values.encode(deep)
  end
end
