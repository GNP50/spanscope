# spanscope for Ruby

Find out which methods make a program slow, and why.

```ruby
require "spanscope"
extend Spanscope::Trace

trace root: true
def run(rows)
  parsed = Spanscope.span("parse") { rows.map { parse(_1) } }
  Spanscope.metric("rows", rows.size)
  parsed
end

trace memo_probe: true
def parse(row) = row.split(",")
```

The profile is written when the program ends. Open it with:

```sh
spanscope report spanscope.json --open
```

Or measure a program without a change to it:

```sh
spanscope run app.rb
```

| Question | How to ask |
| --- | --- |
| Where does the time go? | `trace`, `Spanscope.span("name") { }`, `trace_methods` |
| Do the same arguments come back? | `trace memo_probe: true`, then `memo` |
| Does it get slower with larger input? | `trace size: ->(rows) { rows.size }` |
| Which calls could run at the same time? | `trace flow: true` |
| Which method changes an object? | `trace track: [:cart]`, with `Spanscope.tracked(Cart, id: :number)` |

Works with threads, fibers and their schedulers, and Rack applications. Ruby 3.3 or later.
The gem holds a compiled library, so installing it needs no Rust. To build it, run
`python3 scripts/build_ruby.py` in a clone of the repository.
More in the [documentation](https://gnp50.github.io/spanscope/languages/ruby/).

Licensed under MIT or Apache-2.0, at your option.
