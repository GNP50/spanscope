# frozen_string_literal: true

require_relative "helper"

class TraceTest < ProgramTest
  def test_a_traced_method_behaves_like_before
    run = run_program(<<~'RUBY')
      class Base
        def name(a, b = a * 2, *rest, last, k:, o: b, **more, &block) = [a, b, rest, last, k, o, more, block&.call]
      end

      class Shop < Base
        extend Spanscope::Trace

        def initialize = @seen = 0
        trace def name(...) = super
        def call_hidden = hidden(1)

        trace
        def keywords(a, b = a * 2, *rest, last, k:, o: b, **more, &block) = [a, b, rest, last, k, o, more, block&.call]

        private

        trace def hidden(x) = x

        protected

        trace def guarded = 1

        public

        trace def []=(key, value)
          @seen = value
        end

        trace def plain?(hash) = hash
        def delegate(*args, &block) = keywords(*args, &block)
        ruby2_keywords :delegate
        trace :delegate
      end

      module Sums
        extend Spanscope::Trace
        module_function

        trace
        def add(a, b) = a + b
      end

      shop = Shop.new
      p shop.keywords(1, 2, k: 3)
      p shop.keywords(1, 2, 3, 4, k: 5, o: nil, z: 6) { 7 }
      p shop.name(1, 2, k: 3)
      p shop.delegate(1, 2, k: 3)
      p shop.plain?({ a: 1 })
      p shop.call_hidden
      shop["x"] = 9
      p Sums.add(1, 2)
      p Shop.private_method_defined?(:hidden), Shop.protected_method_defined?(:guarded)
      p shop.method(:keywords).parameters.map(&:first), shop.method(:keywords).arity
      p shop.method(:keywords).source_location[1]
      begin
        shop.keywords(1)
      rescue ArgumentError => e
        puts e.message
      end
    RUBY
    assert_clean run
    # Ruby 3.4 writes hashes in another way.
    assert_equal <<~OUTPUT, run.output.gsub(/:(\w+)=>/, '\1: ')
      [1, 2, [], 2, 3, 2, {}, nil]
      [1, 2, [3], 4, 5, nil, {z: 6}, 7]
      [1, 2, [], 2, 3, 2, {}, nil]
      [1, 2, [], 2, 3, 2, {}, nil]
      {a: 1}
      1
      3
      true
      true
      [:req, :opt, :rest, :req, :keyreq, :key, :keyrest, :block]
      -4
      15
      wrong number of arguments (given 1, expected 2+; required keyword: k)
    OUTPUT
    assert_equal 1, chains(run.profile)[["Shop#delegate"]][0]
  end

  def test_module_functions_in_every_form
    run = run_program(<<~RUBY)
      module Bare
        extend Spanscope::Trace
        module_function

        trace
        def one = 1
        trace def two = 2
      end

      module Named
        extend Spanscope::Trace
        trace def three = 3
        module_function :three
      end

      module Mixed
        extend Spanscope::Trace
        trace def four = 4
        def self.four = 40
      end

      class Box
        include Named
        def get = three
      end

      trace root: true
      def run = p(Bare.one, Bare.two, Named.three, Box.new.get, Mixed.four)
      run
      $VERBOSE = nil
      other = Ractor.new { [Bare.one, Named.three] }
      p other.respond_to?(:value) ? other.value : other.take
    RUBY
    assert run.status.success?, run.errors
    assert_equal "1\n2\n3\n3\n40\n[1, 3]\n", run.output
    found = chains(run.profile)
    assert_equal [1, 0], found[["run", "Bare#one"]]
    assert_equal [1, 0], found[["run", "Bare#two"]]
    assert_equal [2, 0], found[["run", "Named#three"]]
  end

  def test_blocks_end_their_span_however_they_are_left
    run = run_program(<<~RUBY)
      trace def early = Spanscope.span("return") { return 1 }
      def loop_once = Spanscope.span("break") { break 2 }
      def thrown = catch(:done) { Spanscope.span("throw") { throw :done, 3 } }
      def failing
        Spanscope.span("raise") { raise "x" }
      rescue RuntimeError
        4
      end
      trace def with_block = yield
      def leave = with_block { return 5 }

      trace root: true
      def run = p(early, loop_once, thrown, failing, leave)
      run
    RUBY
    assert_clean run
    assert_equal "1\\n2\\n3\\n4\\n5\\n", run.output.gsub("\n", "\\n")
    found = chains(run.profile)
    assert_equal [1, 0], found[%w[run early return]]
    assert_equal [1, 0], found[%w[run break]]
    assert_equal [1, 0], found[%w[run throw]]
    assert_equal [1, 1], found[%w[run raise]]
    assert_equal [1, 0], found[%w[run with_block]]
    assert_equal ["complete"], run.profile["roots"].map { _1["completion"] }
  end

  def test_threads_belong_to_their_caller
    run = run_program(<<~RUBY)
      trace def load(n) = n
      trace root: true
      def run
        workers = 3.times.map { |n| Spanscope::Thread.new(n) { load(_1) } }
        p workers.map(&:value).sum
        Thread.new { load(9) }.join
      end
      run
    RUBY
    assert_clean run
    assert_equal [3, 0], chains(run.profile)[%w[run load]]
    assert_equal [1, 0], chains(run.profile)[%w[load]], "a plain thread starts on its own"
  end

  def test_patch_follows_plain_threads
    run = run_program(<<~RUBY)
      Spanscope.patch
      trace def load = 1
      trace root: true
      def run = 2.times.map { Thread.new { load } }.each(&:join)
      run
    RUBY
    assert_clean run
    assert_equal [2, 0], chains(run.profile)[%w[run load]]
  end

  def test_enumerators_and_lazy
    run = run_program(<<~RUBY)
      trace def double(x) = x * 2
      trace def numbers
        yield 1
        yield 2
      end
      trace root: true
      def run
        inner = Enumerator.new { |y| 3.times { y << double(_1) } }
        p inner.next, inner.next, inner.next
        external = to_enum(:numbers)
        p external.next
        p double(5)
        p external.next
        external.next rescue StopIteration
        rows = Spanscope.lazy("rows", (1..Float::INFINITY).lazy.map { double(_1) })
        p rows.first(2)
      end
      run
    RUBY
    assert_clean run
    found = chains(run.profile)
    assert_equal [1, 0], found[%w[run rows]]
    assert_equal [2, 0], found[%w[run rows double]]
    assert_equal [1, 0], found[%w[run numbers]]
    assert_equal [4, 0], found[%w[run double]]
    assert_equal ["complete"], run.profile["roots"].map { _1["completion"] }.uniq
  end

  def test_recursion_in_many_blocks
    run = run_program(<<~RUBY)
      trace def leaf = 1
      trace root: true
      def run = 20_000.times { leaf }
      run
    RUBY
    assert_clean run
    assert_equal [20_000, 0], chains(run.profile)[%w[run leaf]]
  end

  def test_trace_methods_and_memo
    run = run_program(<<~RUBY)
      class Prices
        extend Spanscope::Trace

        def initialize(rate) = @rate = rate

        memo key: ->(x) { [@rate, x] }, max_entries: 2
        def price(x) = x * @rate

        def total = [1, 1, 2, 3].sum { price(_1) }

        private def secret = 1

        trace_methods
      end

      p Prices.new(2).total
      stats = Spanscope.memo_stats("Prices#price")
      p [stats.hits, stats.misses, stats.entries]
      begin
        class Prices
          memo def other(x) = x
        end
      rescue TypeError => e
        puts "TypeError"
      end
    RUBY
    assert_clean run
    assert_equal "14\n[1, 3, 2]\nTypeError\n", run.output
    assert_includes run.profile["spans"].map { _1["name"] }, "Prices#total"
    assert_equal 1, run.profile["memo"]["functions"][0]["hits"]
  end

  def test_memo_verify
    run = run_program(<<~RUBY, env: { "SPANSCOPE_ENABLED" => "0" })
      $n = 0
      memo verify: true
      def next_number(x) = $n += 1
      next_number(1)
      begin
        next_number(1)
      rescue Spanscope::VerifyError
        puts "differs"
      end
    RUBY
    assert run.status.success?, run.errors
    assert_equal "differs\n", run.output
    assert_nil run.profile
  end

  def test_switched_off
    run = run_program(<<~RUBY, env: { "SPANSCOPE_ENABLED" => "0" })
      trace root: true
      def run = Spanscope.span("x") { Spanscope.metric("a", 1); 5 }
      p run, method(:run).source_location[1]
    RUBY
    assert_nil run.profile
    assert_equal ["5\n4\n", ""], [run.output, run.errors]
  end

  def test_without_the_library_one_warning
    run = run_program(<<~RUBY)
      trace def one = 1
      p one, one
      Thread.new { p one }.join
    RUBY
    assert_clean run
    broken = run_program(<<~RUBY, header: "")
      require "spanscope"
      require "ffi"
      module FFI::Library
        def ffi_lib(*) = raise(LoadError, "no such library")
      end
      extend Spanscope::Trace
      trace def one = 1
      p one, one
      Thread.new { p one }.join
    RUBY
    assert broken.status.success?, broken.errors
    assert_equal "1\n1\n1\n", broken.output
    assert_equal 1, broken.errors.lines.length, broken.errors
    assert_match(/without a profile/, broken.errors)
  end

  def test_a_forked_child
    skip "no fork" unless Process.respond_to?(:fork)

    run = run_program(<<~RUBY)
      trace def one = 1
      one
      Process.wait(fork { one; one })
      p $?.success?
    RUBY
    assert run.status.success?, run.errors
    assert_equal "true\n", run.output
    assert_match(/fork writes no profile/, run.errors)
    assert_equal ["program.rb", "spanscope.json"], run.files
    assert_equal [1, 0], chains(run.profile)[%w[one]]
  end

  def test_a_child_forked_before_the_first_call_writes_its_own_file
    skip "no fork" unless Process.respond_to?(:fork)

    run = run_program(<<~RUBY)
      trace def one = 1
      Process.wait(fork { one })
    RUBY
    assert run.status.success?, run.errors
    assert_match(/\Aprogram\.rb spanscope\.\d+\.json\z/, run.files.join(" "))
  end

  def test_a_signal_handler_and_a_ractor
    run = run_program(<<~RUBY)
      module Sums
        extend Spanscope::Trace
        def self.one = 1
        trace_methods
      end
      trace def inside = 2
      Signal.trap(:INT) { p inside }
      trace root: true
      def run
        Process.kill(:INT, Process.pid)
        sleep 0.1
      end
      run
      $VERBOSE = nil
      other = Ractor.new { Sums.one }
      p other.respond_to?(:value) ? other.value : other.take
    RUBY
    assert run.status.success?, run.errors
    assert_equal "2\n1\n", run.output
  end

  def test_settings_and_flush
    run = run_program(<<~RUBY)
      Spanscope.init(sample_rate: 1, version: "1.4.0", auto_flush: false, output: "spanscope.json")
      trace def one = 1
      one
      puts File.basename(Spanscope.flush)
      begin
        Spanscope.init
      rescue ArgumentError => e
        puts e.message
      end
    RUBY
    assert_clean run
    assert_equal "1.4.0", run.profile["meta"]["version"]
    assert_match(/\Aspanscope\.json\ncall init before|\Aspanscope\.json\nspanscope already collects/, run.output)
  end

  def test_data_that_fails_does_not_fail_the_program
    run = run_program(<<~RUBY)
      trace size: ->(x) { x.missing }
      def one(x) = x
      p one(1)
    RUBY
    assert_equal "1\n", run.output
    assert_match(/data was not recorded/, run.errors)
  end

  def test_rack
    run = run_program(<<~RUBY, header: "")
      require "spanscope/rack"
      app = Spanscope::Rack.new(->(env) { [200, {}, ["ok"]] })
      2.times { p app.call({ "REQUEST_METHOD" => "GET", "PATH_INFO" => "/a" })[0] }
    RUBY
    assert_clean run
    assert_equal [2, 0], chains(run.profile)[%w[request]]
  end

  def test_run_without_marks
    Dir.mktmpdir do |folder|
      File.write(File.join(folder, "app.rb"), <<~RUBY)
        class Shop
          def self.total(x) = helper(x) + 1
          def self.helper(x) = x * 2
          def self.boom = raise("x")
        end
        p Shop.total(1), ARGV, $PROGRAM_NAME == __FILE__
        Shop.boom rescue nil
      RUBY
      tool = File.expand_path("../exe/spanscope", __dir__)
      output, errors, status = Open3.capture3(RbConfig.ruby, "-I", LIB, tool, "run", "app.rb", "-x", chdir: folder)
      assert status.success?, errors
      assert_equal "3\n[\"-x\"]\ntrue\n", output
      found = chains(JSON.parse(File.read(File.join(folder, "spanscope.json"))))
      assert_equal [1, 0], found[["app.rb", "Shop.total", "Shop.helper"]]
      assert_equal [1, 1], found[["app.rb", "Shop.boom"]]
    end
  end
end
