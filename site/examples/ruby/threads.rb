require "spanscope"
extend Spanscope::Trace

trace root: true
def run
  # Like `Thread.new`. `Spanscope.patch` covers that one too.
  pages = 3.times.map { |page| Spanscope::Thread.new { download(page) } }
  pages.map(&:value)
end

trace def download(page)
  sleep 0.005
  page
end

run
