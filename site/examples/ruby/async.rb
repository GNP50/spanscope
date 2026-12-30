require "async" # gem install async
require "spanscope"
extend Spanscope::Trace

trace root: true
def run
  Spanscope.gather(-> { download(1) }, -> { download(2) })
end

# Its active time leaves out the time it waits.
trace def download(page)
  sleep 0.01
  page
end

Async { run }
