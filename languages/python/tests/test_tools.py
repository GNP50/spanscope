"""The command, and the modules for other tools."""

import asyncio
import json
import sys

import pytest

APP = """
import asyncio, sys
from concurrent.futures import ThreadPoolExecutor
import helper

def fib(n): return n if n < 2 else fib(n - 1) + fib(n - 2)

def numbers():
    yield fib(3)
    yield fib(4)

def fail(): raise ValueError

async def load():
    await asyncio.sleep(0.01)
    return fib(3)

async def both(): return await asyncio.gather(load(), load())

print(sys.argv[1:], __name__)
print(sum(numbers()), helper.work(), asyncio.run(both()))
for _ in numbers(): break
try: fail()
except ValueError: pass
with ThreadPoolExecutor(1) as pool: pool.submit(fib, 1).result()
"""

needs_monitoring = pytest.mark.skipif(sys.version_info < (3, 12), reason="sys.monitoring")


@needs_monitoring
def test_run_without_a_change_to_the_program(record, tmp_path):
    (tmp_path / "helper.py").write_text("def work(): return inner()\ndef inner(): return 1\n")
    profile = record(APP, "a", "--b", prefix=("-m", "spanscope", "run"))
    assert profile.output.splitlines() == ["['a', '--b'] __main__", "5 1 [2, 2]"]
    tree = profile.tree
    root = "program.py"
    assert tree[f"{root} > numbers > fib"] == 3
    assert tree[f"{root} > helper.work > helper.inner"] == 1
    assert tree[f"{root} > both > load > fib"] == 2
    assert tree[f"{root} > fib"] == 1
    assert profile.chain(f"{root} > fail")["cancelled"] == 1
    assert profile.chain(f"{root} > numbers")["cancelled"] == 0
    load = profile.chain(f"{root} > both > load")
    assert load["active_ns"] < 8_000_000 < load["total_ns"]
    assert profile.completions == {"complete"}
    assert profile.dropped == 0


@needs_monitoring
def test_run_filters_and_a_busy_profiler(record, run, tmp_path):
    (tmp_path / "helper.py").write_text("def work(): return inner()\ndef inner(): return 1\n")
    profile = record(APP, prefix=("-m", "spanscope", "run", "--include", "helper"))
    assert set(profile.tree) == {
        "program.py",
        "program.py > helper.work",
        "program.py > helper.work > helper.inner",
    }
    profile = record(APP, prefix=("-m", "spanscope", "run", "--exclude", "helper"))
    assert not any("helper" in path for path in profile.tree)
    done = run(
        """
        import sys
        from spanscope.__main__ import main
        sys.monitoring.use_tool_id(sys.monitoring.PROFILER_ID, "other")
        sys.exit(main(["run", __file__]))
    """,
        check=False,
    )
    assert done.returncode == 1
    assert "another profiler is active: other" in done.stderr


def test_the_commands(run):
    assert "usage: spanscope" in run("", check=False, prefix=("-m", "spanscope", "wrong")).stderr
    done = run("", "--no-open", prefix=("-m", "spanscope", "report", "--help"))
    assert "spanscope report <candidate.json" in done.stdout


def test_asgi(record):
    profile = record("""
        import asyncio
        from spanscope.asgi import SpanscopeMiddleware

        async def app(scope, receive, send):
            await asyncio.sleep(0.001)
            await send({"type": "http.response.start", "status": 404})

        async def main():
            sent = []
            async def send(message): sent.append(message)
            wrapped = SpanscopeMiddleware(app, route=lambda scope: "/orders/{id}")
            scope = {"type": "http", "method": "GET", "path": "/orders/7"}
            await asyncio.gather(*(wrapped(scope, None, send) for _ in range(3)))
            await wrapped({"type": "lifespan"}, None, send)
            assert len(sent) == 4

        asyncio.run(main())
    """)
    assert profile.tree == {"request": 3}
    text = json.dumps(profile.data)
    assert "/orders/{id}" in text and '"404"' in text and "/orders/7" not in text


def test_wsgi(record):
    profile = record("""
        from spanscope.wsgi import SpanscopeMiddleware

        def app(environ, start_response):
            start_response("200 OK", [])
            return [b"hello"]

        wrapped = SpanscopeMiddleware(app)
        environ = {"REQUEST_METHOD": "GET", "PATH_INFO": "/"}
        assert wrapped(environ, lambda status, headers: None) == [b"hello"]
    """)
    assert profile.tree == {"request": 1}


def test_pytest_plugin(record, tmp_path):
    profile = record(
        """
        import pytest, sys
        import spanscope

        @spanscope.trace
        def work(): pass

        def test_good(): work()
        def test_bad(): assert False

        if __name__ == "__main__":
            sys.exit(pytest.main([
                "-q", "-p", "spanscope.pytest_plugin", "--spanscope", "profile.json",
                "-p", "no:cacheprovider", __file__,
            ]) != 1)
    """,
        PYTEST_DISABLE_PLUGIN_AUTOLOAD="1",
    )
    assert profile.tree == {"test": 2, "test > program.work": 1}
    assert "spanscope report profile.json" in profile.output
    text = json.dumps(profile.data)
    assert "test_good" in text and '"failed"' in text


def test_notebook(run):
    pytest.importorskip("IPython")
    done = run("""
        from IPython.testing.globalipapp import start_ipython
        from IPython.utils.capture import capture_output
        shell = start_ipython()
        shell.display_formatter.active_types = ["text/plain", "text/html"]
        shell.run_line_magic("load_ext", "spanscope.notebook")
        with capture_output() as captured:
            shell.run_cell_magic("spanscope", "first", "value = 41 + 1")
        assert shell.user_ns["value"] == 42
        page = captured.outputs[0].data["text/html"]
        assert page.startswith("<iframe srcdoc=") and len(page) > 1_000_000
        print("shown")
    """)
    assert "shown" in done.stdout


def test_the_middleware_needs_no_event_loop_of_its_own():
    from spanscope.asgi import SpanscopeMiddleware

    async def app(scope, receive, send): ...

    asyncio.run(SpanscopeMiddleware(app)({"type": "websocket"}, None, None))
