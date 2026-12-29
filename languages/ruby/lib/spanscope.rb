# frozen_string_literal: true

require_relative "spanscope/record"
require_relative "spanscope/trace"
require_relative "spanscope/context"

# Find out which functions make a program slow, and why.
#
#   require "spanscope"
#   extend Spanscope::Trace
#
#   trace root: true
#   def run = ...
#
# The profile, `spanscope.json`, is written when the program ends, and
# `spanscope report spanscope.json --open` shows it.
module Spanscope
  SETTINGS = %i[output format sample_rate max_roots subtract_overhead overwrite program version git_sha
                auto_flush].freeze
  private_constant :SETTINGS

  class << self
    # Sets what is recorded and where it goes. Only needed for other than the defaults.
    #
    # Call it once, before the first traced call. What is left out comes from environment
    # variables such as `SPANSCOPE_OUTPUT`, then from the defaults. Raises `Unavailable`
    # when nothing can be collected here, and `ArgumentError` for settings that are not
    # valid.
    def init(**settings)
      return unless Record.enabled?

      unknown = settings.keys - SETTINGS
      raise ArgumentError, "unknown setting: #{unknown.join(', ')}" unless unknown.empty?
      raise ArgumentError, "spanscope already collects: call init before the first traced call" if Record.collecting

      engine = Record.ffi
      settings[:output] &&= settings[:output].to_s
      begin
        Record.start(**settings)
      rescue engine::SpanscopeError::Config => e
        raise ArgumentError, e.message
      end
    end

    # Writes everything recorded until now and returns the path of the profile.
    def flush
      Record.flush
    end

    # Sets a number of the open runs, for example how many rows were read.
    def metric(name, value)
      state = ::Thread.current[:spanscope]
      return unless state&.on?

      call = state.current
      number = Record.name_id(name) if call.positive?
      state.emit(Wire::KIND_METRIC, call, [Float(value)].pack("E").unpack1("Q<"), number) if number
    end

    # Sets a text of the open runs, for example where the rows came from.
    def attribute(name, value)
      state = ::Thread.current[:spanscope]
      return unless state&.on?

      call = state.current
      number = Record.name_id(name) if call.positive?
      state.emit_payload(Wire::KIND_ATTRIBUTE, call, value.to_s.scrub.encode(Encoding::UTF_8), number) if number
    end

    # Says how the open runs ended, to compare runs that ended alike.
    def outcome(value)
      state = ::Thread.current[:spanscope]
      return unless state&.on?

      call = state.current
      state.emit_payload(Wire::KIND_OUTCOME, call, value.to_s.scrub.encode(Encoding::UTF_8)) if call.positive?
    end

    # Writes the report of a profile, like `spanscope report`, and returns its output.
    def report(profile, *options)
      found = Record.ffi.report([profile.to_s, *options.map(&:to_s)])
      raise ArgumentError, found.errors.strip unless found.success

      found.output
    end
  end
end
