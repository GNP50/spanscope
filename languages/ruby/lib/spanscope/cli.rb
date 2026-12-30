# frozen_string_literal: true

require "optparse"
require_relative "../spanscope"

module Spanscope
  # The command `spanscope`.
  module CLI
    USAGE = <<~TEXT
      usage: spanscope run [options] program.rb [arguments]
             spanscope report PROFILE [options]

      run     Measures the methods of a program without a change to it.
      report  Makes a report from a profile. See `spanscope report --help`.
    TEXT

    class << self
      def main(arguments)
        command = arguments.shift || "--help"
        case command
        when "run" then run(arguments)
        when "report" then report(arguments)
        when "--version", "-V"
          puts "spanscope-ruby #{VERSION}"
          0
        when "--help", "-h", "help"
          $stdout.write(USAGE)
          0
        else
          $stderr.write(USAGE)
          2
        end
      end

      private

      def report(arguments)
        found = Record.ffi.report(arguments)
        $stdout.write(found.output)
        $stderr.write(found.errors)
        found.success ? 0 : 1
      rescue Unavailable => e
        Record.warn_once(e.message)
        1
      end

      def run(arguments)
        settings = {}
        include = []
        exclude = []
        parser = OptionParser.new do |options|
          options.banner = "usage: spanscope run [options] program.rb [arguments]\n\n" \
                           "Without --include these are the methods in the files under the folder of the program."
          options.on("-o", "--output PATH", "the profile, spanscope.json if left out") { settings[:output] = _1 }
          options.on("--include PATTERN", "measure these files instead, also of a gem; can be repeated") { include << _1 }
          options.on("--exclude PATTERN", "leave out these files; can be repeated") { exclude << _1 }
        end
        # Only what comes before the program: the rest belongs to it.
        parser.order!(arguments)
        program = arguments.shift
        unless program && File.file?(program)
          $stderr.puts(program ? "spanscope: no file #{program}" : parser.help)
          return 2
        end
        start(File.realpath(program), arguments, settings, include, exclude)
      rescue OptionParser::ParseError => e
        Record.warn_once(e.message)
        2
      end

      def start(program, arguments, settings, include, exclude)
        require_relative "auto"
        begin
          Spanscope.init(program: File.basename(program, ".*"), **settings)
        rescue Unavailable, ArgumentError => e
          Record.warn_once(e.message)
          return 1
        end
        Spanscope.patch
        ARGV.replace(arguments)
        $PROGRAM_NAME = program
        auto = Auto.new(File.dirname(program), include: include, exclude: exclude)
        Spanscope.span(File.basename(program), root: true) do
          auto.start
          load(program)
        ensure
          auto.stop
        end
        0
      end
    end
  end
end
