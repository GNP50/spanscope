# spanscope

[![GitHub stars](https://img.shields.io/github/stars/GNP50/spanscope?style=social)](https://github.com/GNP50/spanscope/stargazers)

**A profiler for Rust, Python, JavaScript, Go, Java, Kotlin, C#, Ruby, Swift, and C that suggests what to change, not only where the time goes.** Mark the functions you care about, run your program, and open an offline HTML report. It points to calls you could cache, calls that look independent enough to run in parallel, and functions whose time grows quadratically.

![The Parallelism view: four sibling functions showed no data conflict, and overlapping them could save at most 53% of the time of their runs](docs/images/parallelism.png)

## Results on real projects

| Project | What the profile pointed to | Result | Status |
| --- | --- | --- | --- |
| [Qdrant](https://github.com/qdrant/qdrant/pull/12389) | Payload field indexes are built one after the other, but do not depend on each other | Indexing stage with 24 fields on 8 threads: 15.1 s → 2.4 s. The Qdrant team then took it further with a single pass over the payloads | Merged |
| [sculta](https://github.com/wrong-nebula/sculta/issues/908) | Each cut scanned every face once per cylinder, so many holes got very slow | Plate with 400 holes: 3.4 s → 0.67 s | [Merged](https://github.com/wrong-nebula/sculta/commit/34f8c0003ba385028db191e54b840762da9e9eb1) |
| [LALRPOP](https://github.com/lalrpop/lalrpop/pull/1155) | Hot spots in lane table construction | Parser generation for the Solidity grammar: 645 ms → 63 ms | Under review |

The links have the full measurements and how they were taken.

## Languages

| Language | Install | Guide |
| --- | --- | --- |
| Rust 1.85+ | `cargo add --git https://github.com/GNP50/spanscope --branch multilanguage spanscope --features enabled` | [Rust](https://gnp50.github.io/spanscope/languages/rust/) |
| Python 3.10+ | `pip install "spanscope-python @ git+https://github.com/GNP50/spanscope@multilanguage#subdirectory=languages/python"` | [Python](https://gnp50.github.io/spanscope/languages/python/) |
| Node.js 22.15+, TypeScript | `python3 scripts/build_javascript.py`, in a clone, then `npm install` the package it makes | [JavaScript](https://gnp50.github.io/spanscope/languages/javascript/) |
| Go 1.26+ | `python3 scripts/build_go.py`, in a clone, then `go mod edit -replace` to it | [Go](https://gnp50.github.io/spanscope/languages/go/) |
| Java 17+ | `python3 scripts/build_jvm.py`, in a clone, then add the Maven repository it makes | [Java](https://gnp50.github.io/spanscope/languages/java/) |
| Kotlin 2.2+ | the same | [Kotlin](https://gnp50.github.io/spanscope/languages/kotlin/) |
| C#, .NET 10 | `python3 scripts/build_dotnet.py` and `dotnet pack`, in a clone, then `dotnet add package` from that folder | [C#](https://gnp50.github.io/spanscope/languages/csharp/) |
| Ruby 3.3+ | `python3 scripts/build_ruby.py`, in a clone, then `gem install` the gem it makes | [Ruby](https://gnp50.github.io/spanscope/languages/ruby/) |
| Swift 6.2+ (Linux, macOS) | `python3 scripts/build_swift.py`, in a clone, then add `languages/swift` to your `Package.swift` | [Swift](https://gnp50.github.io/spanscope/languages/swift/) |
| C and C++ | `cargo build --release -p spanscope-c`, in a clone | [C](https://gnp50.github.io/spanscope/languages/c/) |

spanscope is not in the package registries yet. Installing from Git compiles the engine, so it needs Rust for every language. A clone here is one of the branch `multilanguage`: `git clone --branch multilanguage https://github.com/GNP50/spanscope`.

All languages share one engine and one report. The same marks give the same result, which [a test suite](conformance) checks value by value.

## What it can tell you

| Finding | How to ask |
| --- | --- |
| Where the time goes: hotspots, slow tails, high variance | Mark functions, or run `spanscope run` with a Python, JavaScript, Go, or Ruby program, or the Java agent's `run`, or build a C# program with `-p:SpanscopeAutomatic=true`, or a C one with `-finstrument-functions` |
| The same arguments come back again and again | [Compare the arguments](https://gnp50.github.io/spanscope/guides/cache/) |
| Calls next to each other share no data: they may run in parallel | [Declare what they read and write](https://gnp50.github.io/spanscope/guides/parallelism/) |
| Time grows like n² with the input | [Declare the size of the input](https://gnp50.github.io/spanscope/guides/growth/) |
| A call that changes an object, or one that changes nothing | [Track the object](https://gnp50.github.io/spanscope/guides/objects/). In Rust, Java, Kotlin, and C# also each read and write of its fields, with the line |
| Which functions allocate the most memory | Nothing to add in Java, Kotlin, and C#: every call says how many bytes it allocated. In Rust, [`alloc-tracker`](https://gnp50.github.io/spanscope/languages/rust/#cargo-features) also says what was kept |
| Time in untraced functions, small reads, waits for locks | [Hidden costs](https://gnp50.github.io/spanscope/guides/hidden-costs/) (Rust on Linux) |
| A change is faster, or only the noise is different | [Compare several recordings](https://gnp50.github.io/spanscope/guides/compare/) |
| Which of many projects gained the most | [Open them all in one report](https://gnp50.github.io/spanscope/guides/catalog/) with `cargo spanscope catalog` |

Not every language can do all of this: see [the table of features](https://gnp50.github.io/spanscope/reference/features/).

spanscope says how much it knows. Calls are reported as independent only when every observed case has complete evidence. With a few cases in doubt they are `likely_independent`, with the number of those cases, and `unknown` otherwise. Possible savings are upper bounds. Read the code before you act on a suggestion.

## Quick start

**1. Mark your code.** `root` marks one run of the work you want to study.

<!-- These are site/examples/*/first.*, which the tests run. -->

```rust
#[spanscope::trace(root)]
fn run(lines: &[&str]) -> u32 {
    let numbers = {
        let _span = spanscope::span!("parse");
        lines.iter().map(|line| line.parse().unwrap()).collect::<Vec<u32>>()
    };
    spanscope::metric!("lines", lines.len() as f64);
    add_up(&numbers)
}

#[spanscope::trace]
fn add_up(numbers: &[u32]) -> u32 {
    numbers.iter().sum()
}

fn main() {
    spanscope::config::ConfigBuilder::new().init().unwrap();
    println!("{}", run(&["10", "20", "12"]));
}
```

```python
import spanscope


@spanscope.trace(root=True)
def run(lines):
    with spanscope.span("parse"):
        numbers = [int(line) for line in lines]
    spanscope.metric("lines", len(lines))
    return add_up(numbers)


@spanscope.trace
def add_up(numbers):
    return sum(numbers)


print(run(["10", "20", "12"]))
```

<details>
<summary>JavaScript and TypeScript</summary>

```ts
import { metric, span, trace } from "spanscope-javascript";

const addUp = trace(function addUp(numbers: number[]) {
  return numbers.reduce((sum, one) => sum + one);
});

const run = trace({ root: true }, function run(lines: string[]) {
  const numbers = span("parse", () => lines.map(Number));
  metric("lines", lines.length);
  return addUp(numbers);
});

console.log(run(["10", "20", "12"]));
```

</details>

<details>
<summary>Go</summary>

```go
package main

import (
	"context"
	"fmt"
	"strconv"

	spanscope "github.com/GNP50/spanscope/languages/go"
)

func main() {
	defer spanscope.Flush() // writes the profile
	fmt.Println(run(context.Background(), []string{"10", "20", "12"}))
}

func run(ctx context.Context, lines []string) int {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	span.Metric("lines", float64(len(lines)))
	return addUp(ctx, parse(ctx, lines))
}

func parse(ctx context.Context, lines []string) (numbers []int) {
	_, span := spanscope.Start(ctx, "parse")
	defer span.End()
	for _, line := range lines {
		number, _ := strconv.Atoi(line)
		numbers = append(numbers, number)
	}
	return numbers
}

func addUp(ctx context.Context, numbers []int) (sum int) {
	_, span := spanscope.Start(ctx, "addUp")
	defer span.End()
	for _, number := range numbers {
		sum += number
	}
	return sum
}
```

</details>

<details>
<summary>Java</summary>

```java
import io.github.gnp50.spanscope.Spanscope;
import io.github.gnp50.spanscope.Trace;
import java.util.List;

class First {
    public static void main(String[] arguments) {
        System.out.println(run(List.of("10", "20", "12")));
    }

    @Trace(root = true)
    static int run(List<String> lines) {
        Spanscope.metric("lines", lines.size());
        return addUp(parse(lines));
    }

    @Trace
    static List<Integer> parse(List<String> lines) {
        return lines.stream().map(Integer::parseInt).toList();
    }

    @Trace
    static int addUp(List<Integer> numbers) {
        return numbers.stream().mapToInt(number -> number).sum();
    }
}
```

</details>

<details>
<summary>Kotlin</summary>

```kotlin
package first

import io.github.gnp50.spanscope.Spanscope
import io.github.gnp50.spanscope.Trace

fun main() = println(run(listOf("10", "20", "12")))

@Trace(root = true)
fun run(lines: List<String>): Int {
    Spanscope.metric("lines", lines.size.toDouble())
    return addUp(parse(lines))
}

@Trace
fun parse(lines: List<String>) = lines.map(String::toInt)

@Trace
fun addUp(numbers: List<Int>) = numbers.sum()
```

</details>

<details>
<summary>C#</summary>

```csharp
using GNP50.Spanscope;

Console.WriteLine(Run(["10", "20", "12"]));

[Trace(Root = true)]
static int Run(string[] lines)
{
    Spanscope.Metric("lines", lines.Length);
    return AddUp(Parse(lines));
}

[Trace]
static int[] Parse(string[] lines) => lines.Select(int.Parse).ToArray();

[Trace]
static int AddUp(int[] numbers) => numbers.Sum();
```

</details>

<details>
<summary>Ruby</summary>

```ruby
require "spanscope"
extend Spanscope::Trace

trace root: true
def run(lines)
  numbers = Spanscope.span("parse") { lines.map { Integer(_1) } }
  Spanscope.metric("lines", lines.size)
  add_up(numbers)
end

trace def add_up(numbers) = numbers.sum

puts run(%w[10 20 12])
```

</details>

<details>
<summary>Swift</summary>

```swift
import Spanscope

@Traced(root: true)
func run(_ lines: [String]) -> Int {
    let numbers = withSpan("parse") { lines.compactMap { Int($0) } }
    Spanscope.metric("lines", Double(lines.count))
    return addUp(numbers)
}

@Traced
func addUp(_ numbers: [Int]) -> Int {
    numbers.reduce(0, +)
}

print(run(["10", "20", "12"]))
```

</details>

<details>
<summary>C</summary>

```c
#include <stdio.h>
#include <stdlib.h>
#include "spanscope.h"

static int add_up(const int *numbers, int count) {
    SPANSCOPE_SPAN("add_up"); /* ends with the block */
    int total = 0;
    for (int at = 0; at < count; at++) total += numbers[at];
    return total;
}

static int run(const char **lines, int count) {
    SPANSCOPE_ROOT("run"); /* each call is a run in the report */
    int numbers[16];
    {
        SPANSCOPE_SPAN("parse");
        for (int at = 0; at < count; at++) numbers[at] = atoi(lines[at]);
    }
    SPANSCOPE_METRIC("lines", count);
    return add_up(numbers, count);
}

int main(void) {
    const char *lines[] = {"10", "20", "12"};
    printf("%d\n", run(lines, 3));
    return 0;
}
```

</details>

**2. Run it.** The profile, `spanscope.json`, is written when the program ends. Java and Kotlin
programs need the agent for `@Trace`: `java -javaagent:spanscope-agent-0.1.0.jar …`.

**3. Open the report**, and start from **Insights**:

```sh
cargo install --git https://github.com/GNP50/spanscope --branch multilanguage cargo-spanscope --locked   # Rust and C
cargo spanscope spanscope.json --open

spanscope report spanscope.json --open                                            # Python
npx spanscope report spanscope.json --open                                        # JavaScript
go run github.com/GNP50/spanscope/languages/go/cmd/spanscope report spanscope.json --open   # Go
java -jar spanscope-agent-0.1.0.jar report spanscope.json --open                  # Java and Kotlin
spanscope report spanscope.json --open                                            # C#
spanscope report spanscope.json --open                                            # Ruby
swift run spanscope-cli report spanscope.json --open                              # Swift
```

[Your first profile](https://gnp50.github.io/spanscope/start/first-profile/) goes through this step by step.

To see a full report before touching your own code, clone the branch `multilanguage` and profile the example in the screenshot:

```sh
cargo run --release -p spanscope --features dataflow,object-tracking --example independent_branches -- \
  --spanscope-output profile.json
cargo run --release -p cargo-spanscope -- profile.json --output report --open
```

## When to use something else

- **Small functions called very often.** Recording a call costs about 150 ns in Rust on an i7-7700, and about 225 ns in Java and Kotlin (JDK 21), 330 ns in Go, 430 ns in JavaScript, 820 ns in Python, 190 ns in C#, 900 ns in Ruby 3.3, and 320 ns in Swift on a 2.1 GHz Xeon. In functions that take about that long, the measurement distorts the result. Start with a sampling profiler such as `perf` or `py-spy`, then use spanscope on the larger functions around the hot spot.
- **A first look at a large codebase you do not know.** In most languages you choose and mark the functions by hand. Use a sampling profiler to find the area, then mark that part. Python, JavaScript, Go, Java, Kotlin, C#, Ruby, and C can also measure a program without marks, which slows down programs made of tiny functions.

Version 0.1.0 is an early release. The profile and its index are held in memory by the browser, so very large profiles can be slow or fail to open.

## Documentation

[gnp50.github.io/spanscope](https://gnp50.github.io/spanscope/) has the guides, a page for each language, the reference, and live reports. Its source is in [site](site).

## Develop and verify

```sh
cargo test --workspace --all-features --locked
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
npm ci --prefix viewer
npm run build --prefix viewer
npm test --prefix viewer
npm run test:e2e --prefix viewer
python3 scripts/check_conformance.py
python3 scripts/check_examples.py
python3 scripts/check_contract.py
python3 scripts/check_packages.py
```

The viewer build creates the single-file HTML asset that `spanscope-core` embeds. Browser tests use Chromium through Playwright. `check_contract.py` needs the packages in [scripts/requirements.txt](scripts/requirements.txt). The [runtime guide](spanscope/README.md), [CLI guide](cargo-spanscope/README.md), [viewer guide](viewer/README.md), and [profile schema](schema/profile-v1.schema.json) document the public interfaces.

## Contributing

Contributions are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md) and the
[Code of Conduct](CODE_OF_CONDUCT.md). Security problems go through
[private reporting](SECURITY.md).

If spanscope saves you time, you can [sponsor its development](https://github.com/sponsors/GNP50).

## License

Licensed under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. Each Rust package includes both license texts.

The HTML report generated by `cargo-spanscope` embeds third-party JavaScript
libraries. Their licenses are reproduced in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md), which is generated from the
production build by `npm run notices --prefix viewer`, shipped inside both
crates and embedded in every generated report.

## Star History

[![Star History Chart](https://api.star-history.com/svg?repos=GNP50/spanscope&type=Date)](https://star-history.com/#GNP50/spanscope&Date)
