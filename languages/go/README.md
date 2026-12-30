# spanscope for Go

Find out which functions make a program slow, and why.

```sh
go get github.com/GNP50/spanscope/languages/go
```

```go
import spanscope "github.com/GNP50/spanscope/languages/go"

func main() {
	defer spanscope.Flush() // writes the profile
	run(context.Background(), os.Args[1:])
}

func run(ctx context.Context, rows []string) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	span.Metric("rows", float64(len(rows)))
	for _, row := range rows {
		parse(ctx, row)
	}
}

func parse(ctx context.Context, row string) (parsed Row) {
	_, span := spanscope.Start(ctx, "parse", spanscope.Arguments(row))
	defer span.End(spanscope.Result(&parsed))
	// ...
}
```

Open the profile with the command, which `go install
github.com/GNP50/spanscope/languages/go/cmd/spanscope@latest` installs:

```sh
spanscope report spanscope.json --open
```

Or measure a program without a change to it:

```sh
spanscope run .
```

| Question | How to ask |
| --- | --- |
| Where does the time go? | `spanscope.Start(ctx, "name")` |
| Do the same arguments come back? | `spanscope.Arguments(a, b)` with `spanscope.Result(&out)`, then `spanscope.NewMemo` |
| Does it get slower with larger input? | `spanscope.Size(len(rows))` |
| Which calls could run at the same time? | `spanscope.Reads("rows", rows)`, `spanscope.Updates("state", &state)` |
| Which function changes an object? | `spanscope.Track(cart)` |

Works with goroutines, iterators, and `net/http` (package `spanhttp`). A traced call costs about
a third of a microsecond more. Set `SPANSCOPE_ENABLED=0` to switch everything off.

Go 1.26 or later. The module contains a compiled library for Linux, macOS, and Windows, and cgo
links it: you need a C compiler, on Windows MinGW-w64, but no Rust. On Alpine and with other
musl systems build with `-tags musl`. Without cgo programs compile and run, and record nothing.
Licensed under MIT or Apache-2.0, at your option.
