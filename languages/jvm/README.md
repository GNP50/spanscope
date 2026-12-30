# spanscope for Java and Kotlin

Find out which functions make a program slow, and why.

The packages are not in Maven Central yet. In a clone of the branch `multilanguage`, with
Rust 1.85, JDK 17 or later, and Python 3:

```sh
python3 scripts/build_jvm.py
```

Then add the Maven repository `<clone>/target/maven`, and `io.github.gnp50:spanscope-java:0.1.0`
or `spanscope-kotlin:0.1.0`.

```java
@Trace(root = true)
static int run(List<String> lines) {
    Spanscope.metric("rows", lines.size());
    return lines.stream().mapToInt(App::parse).sum();
}

@Trace(memoProbe = true, probeResult = true)
static int parse(String line) {
    return Integer.parseInt(line);
}
```

`@Trace` needs the agent, `io.github.gnp50:spanscope-agent:0.1.0`, which also measures a program
without a change to it and makes the report:

```sh
java -javaagent:spanscope-agent-0.1.0.jar -cp … App
java -jar spanscope-agent-0.1.0.jar run -cp … App           # no marks needed
java -jar spanscope-agent-0.1.0.jar report spanscope.json --open
```

| Question | How to ask |
| --- | --- |
| Where does the time go? | `@Trace` |
| Do the same arguments come back? | `@Trace(memoProbe = true, probeResult = true)`, then `Memo` |
| Does it get slower with larger input? | `@Trace(size = "rows")` |
| Which calls could run at the same time? | `@Trace(flow = true)` |
| Which function changes an object? | `@Trace(track = "cart")`, also with each read and write of its fields |
| How much does each call allocate? | Nothing to add: the report shows it as *Allocated*. Calls on virtual threads are not counted |

Without the agent there are `Spanscope.span` and, in Kotlin, `span {}` and `trace {}`. Works
with threads, executors, and coroutines, and with servlet containers
(`spanscope-servlet`). Set `SPANSCOPE_ENABLED=0` to switch everything off.

Java 17 or later, Kotlin 2.2 or later. Android is not supported. Guides for
[Java](https://gnp50.github.io/spanscope/languages/java/) and
[Kotlin](https://gnp50.github.io/spanscope/languages/kotlin/). Licensed under MIT or
Apache-2.0, at your option.
