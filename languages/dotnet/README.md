# spanscope for C#

Find out which functions make a program slow, and why.

The packages are not on nuget.org yet. Build them once, from a clone; that needs the .NET 10
SDK, Rust 1.85, and Python 3:

```sh
git clone --branch multilanguage https://github.com/GNP50/spanscope
python3 spanscope/scripts/build_dotnet.py
for project in Spanscope Spanscope.AspNetCore Spanscope.Tool; do
  dotnet pack spanscope/languages/dotnet/src/$project -o spanscope/target/nuget
done
dotnet nuget add source "$PWD/spanscope/target/nuget" --name spanscope
```

Then, in your project:

```sh
dotnet add package spanscope-csharp
```

```csharp
using GNP50.Spanscope;

Run(args);

[Trace(Root = true)]
static void Run(string[] rows)
{
    Spanscope.Metric("rows", rows.Length);
    foreach (string row in rows)
    {
        using (Spanscope.Span("parse"))
        {
            // ...
        }
    }
}

[Trace(MemoProbe = true, ProbeResult = true)]
static double Area(double width, double height) => width * height;
```

The program writes `spanscope.json` when it ends. Open it with the command:

```sh
dotnet tool install --global spanscope-csharp-tool
spanscope report spanscope.json --open
```

`[Trace]` works because the package adds a step to your build: after the compiler, it writes
the calls that measure into the marked methods of your assembly. So each call counts, also one
through an interface, a delegate, or from another assembly.

| Question | How to ask |
| --- | --- |
| Where does the time go? | `[Trace]`, `using (Spanscope.Span("name"))` |
| Do the same arguments come back? | `[Trace(MemoProbe = true)]`, then `new Memo<T>("name")` |
| Does it get slower with larger input? | `[Trace(Size = "items")]` |
| Which calls could run at the same time? | `[Trace(Flow = true)]`, `Reads`, `Writes` |
| Which function changes an object? | `[Trace(Track = ["cart"])]`, also with each read and write of its fields |
| How much does each call allocate? | Nothing to add: the report shows it as *Allocated* |

To measure a program without marks, build it with `dotnet build -p:SpanscopeAutomatic=true`.

Works with `async` methods, iterators, `IAsyncEnumerable`, threads, and ASP.NET Core
(`spanscope-csharp-aspnetcore`, `app.UseSpanscope()`). `SPANSCOPE_ENABLED=0` switches
everything off.

.NET 10. The package holds compiled libraries, so your project needs no Rust. A package that
you build yourself holds the library of your machine only. CI tests it on Linux, macOS, and Windows.

More: <https://gnp50.github.io/spanscope/languages/csharp/>.
Licensed under MIT or Apache-2.0, at your option.
