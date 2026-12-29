# frozen_string_literal: true

require "minitest/autorun"
require "json"
require "open3"
require "rbconfig"
require "tmpdir"

LIB = File.expand_path("../lib", __dir__)

# Runs programs in a process of their own, as spanscope collects once per process.
class ProgramTest < Minitest::Test
  Run = Struct.new(:profile, :output, :errors, :status, :files)

  HEADER = <<~RUBY
    require "spanscope"
    extend Spanscope::Trace
  RUBY

  def run_program(code, env: {}, header: HEADER)
    Dir.mktmpdir do |folder|
      File.write(File.join(folder, "program.rb"), header + code)
      clean = ENV.keys.grep(/\ASPANSCOPE_/).to_h { [_1, nil] }
      output, errors, status = Open3.capture3(clean.merge(env), RbConfig.ruby, "-I", LIB, "program.rb", chdir: folder)
      path = File.join(folder, "spanscope.json")
      profile = JSON.parse(File.read(path)) if File.exist?(path)
      Run.new(profile, output, errors, status, Dir.children(folder).sort)
    end
  end

  def assert_clean(run)
    assert run.status.success?, run.errors
    assert_equal "", run.errors
    assert_equal 0, run.profile["meta"]["capture"]["dropped_records"], "dropped records"
  end

  # `["run", "parse"] => [count, cancelled]`
  def chains(profile)
    names = profile["spans"].to_h { [_1["id"], _1["name"]] }
    profile["chains"].to_h { |chain| [chain["path"].map { names[_1] }, [chain["count"], chain["cancelled"]]] }
  end
end
