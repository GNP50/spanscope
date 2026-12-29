# frozen_string_literal: true

# Makes each request of a Rack application, such as Sinatra or Rails, a run.
#
#   use Spanscope::Rack                              # config.ru
#   config.middleware.use Spanscope::Rack            # Rails

require_relative "../spanscope"

module Spanscope
  # Records requests with the attributes `method` and `path`, and the status as outcome.
  #
  # A run ends when the application returns; the time in which the server fetches the
  # parts of a streamed answer is not part of it. `route` gets the environment and returns
  # the text for `path`: give one that replaces numbers and names.
  class Rack
    def initialize(app, name: "request", route: nil)
      @app = app
      @name = name
      @route = route
    end

    def call(env)
      Spanscope.span(@name, root: true) do
        Spanscope.attribute("method", env["REQUEST_METHOD"])
        Spanscope.attribute("path", @route ? @route.call(env) : env["PATH_INFO"])
        answer = @app.call(env)
        Spanscope.outcome(answer[0])
        answer
      end
    end
  end
end
