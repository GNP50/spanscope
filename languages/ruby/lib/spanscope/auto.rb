# frozen_string_literal: true

# Measures the methods of a program without a change to it, with `TracePoint`.

require "rbconfig"
require_relative "../spanscope"

module Spanscope
  # Turns what the interpreter reports into events.
  class Auto
    # A call that is open: the method, its number, and whether an exception is on its way.
    Open = Struct.new(:method, :call, :place)

    def initialize(folder, include: [], exclude: [])
      @folder = File.join(File.realpath(folder), "")
      @include = include
      @exclude = exclude
      @own = File.join(File.realpath(__dir__), "")
      @libraries = library_folders
      @files = {}
      @places = {}
      @point = TracePoint.new(:call, :return, :raise, :rescue) { |point| observe(point) }
    end

    def start
      @point.enable
    end

    def stop
      @point.disable
    end

    # Whether the methods of this file are measured.
    def measures?(path)
      @files.fetch(path) do
        full = File.expand_path(path)
        @files[path] =
          if full.start_with?(@own) || !File.file?(full) || matches?(full, @exclude)
            false
          elsif @include.empty?
            full.start_with?(@folder) && @libraries.none? { |library| full.start_with?(library) }
          else
            matches?(full, @include)
          end
      end
    end

    private

    # `shop` stands for a folder or file of that name, `*/parsers/*.rb` is a pattern.
    def matches?(path, patterns)
      patterns.any? do |pattern|
        File.fnmatch?(pattern, path) || path.include?("/#{pattern}/") || path.end_with?("/#{pattern}", "/#{pattern}.rb")
      end
    end

    def library_folders
      folders = [RbConfig::CONFIG["rubylibdir"], RbConfig::CONFIG["sitedir"], RbConfig::CONFIG["vendordir"]]
      folders += Gem.path if defined?(Gem)
      folders.compact.map { |folder| File.join(File.expand_path(folder), "") }
    end

    def observe(point)
      state = ::Thread.current[:spanscope]
      case point.event
      when :call
        entered(point, state || Record.state) if measures?(point.path)
      when :return
        returned(point, state) if state && measures?(point.path)
      when :raise
        ::Thread.current[:spanscope_raised] = true
      else
        ::Thread.current[:spanscope_raised] = false
      end
    rescue StandardError => e
      Record.warn_once("a call is not measured: #{e.message}")
    end

    def entered(point, state)
      return unless state.on?

      owner = point.defined_class
      name = point.method_id
      # What `trace` has marked measures itself.
      return if point.callee_id.start_with?("__spanscope") || marked?(owner, name)

      place = @places[[owner, name]] ||= Record::Place.new(display_name(owner, name), point.path, point.lineno)
      ::Thread.current[:spanscope_raised] = false
      call = state.enter(place)
      (::Thread.current[:spanscope_open] ||= []) << Open.new(name, call, place)
    end

    def returned(point, state)
      open = ::Thread.current[:spanscope_open]
      # A call that began before the measurement has no entry.
      return unless open && open.last && open.last.method == point.method_id
      return if point.callee_id.start_with?("__spanscope") || marked?(point.defined_class, point.method_id)

      found = open.pop
      state.leave(found.place, found.call, !::Thread.current[:spanscope_raised])
    end

    def marked?(owner, name)
      Wrap.wrapped?(owner, name)
    end

    def display_name(owner, name)
      if owner.singleton_class?
        attached = owner.respond_to?(:attached_object) ? owner.attached_object : nil
        return "#{attached.name}.#{name}" if attached.is_a?(::Module) && attached.name

        return name.to_s
      end
      owner == ::Object || !owner.name ? name.to_s : "#{owner.name}##{name}"
    end
  end
end
