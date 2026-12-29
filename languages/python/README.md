# spanscope for Python

Find out which functions make a program slow, and why.

```sh
pip install spanscope-python
```

```python
import spanscope


@spanscope.trace(root=True)
def run(rows):
    with spanscope.span("parse"):
        parsed = [parse(row) for row in rows]
    spanscope.metric("rows", len(rows))
    return parsed


@spanscope.trace(memo_probe=True)
def parse(row): ...
```

The profile is written when the program ends. Open it with:

```sh
spanscope report spanscope.json --open
```

Or measure a program without a change to it, with Python 3.12 or later:

```sh
spanscope run app.py
```

| Question | How to ask |
| --- | --- |
| Where does the time go? | `@trace`, `with span("name")`, `trace_class` |
| Do the same arguments come back? | `@trace(memo_probe=True)`, then `@memo` |
| Does it get slower with larger input? | `@trace(size=lambda rows: len(rows))` |
| Which calls could run at the same time? | `@trace(flow=flow(reads=[...], writes=[...], result=True))` |
| Which function changes an object? | `@trace(track=["cart"])`, with `@tracked(id="number")` on its class |

Works with threads, `asyncio`, generators, Jupyter (`%load_ext spanscope.notebook`),
`pytest --spanscope`, and ASGI and WSGI applications. A traced call costs less than a
microsecond more. Set `SPANSCOPE_ENABLED=0` to switch everything off.

Python 3.10 or later. The wheel contains a compiled library, so you need no compiler.
Licensed under MIT or Apache-2.0, at your option.
