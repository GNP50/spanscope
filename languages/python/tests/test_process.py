"""How the package starts, ends, and stays out of the way."""

import json
import os
import sys

import pytest

RUN = """
import spanscope

@spanscope.trace(root=True)
def run():
    with spanscope.span("inside"):
        spanscope.metric("rows", 3)
        return 5

if __name__ == "__main__":
    print(run())
"""


def test_without_the_library_the_program_runs_with_one_warning(run, tmp_path):
    done = run(
        """
        import sys
        # What a wheel for another system looks like.
        sys.modules["spanscope._ffi"] = None
    """
        + "\n"
        + "\n".join("        " + line for line in (RUN + "    run()").splitlines())
    )
    assert done.stdout == "5\n"
    assert done.stderr.count("spanscope:") == 1
    assert not (tmp_path / "profile.json").exists()


def test_switched_off(run, tmp_path):
    done = run(RUN + "\nassert not hasattr(run, '__wrapped__')", SPANSCOPE_ENABLED="0")
    assert (done.stdout, done.stderr) == ("5\n", "")
    assert not (tmp_path / "profile.json").exists()


def test_settings(run, record, tmp_path):
    profile = record("""
        import spanscope
        spanscope.init(program="shop", version="1.2", git_sha="abc")
        try:
            spanscope.init()
        except ValueError as error:
            assert "already" in str(error)
        spanscope.trace(root=True, name="run")(lambda: None)()
    """)
    meta = profile.data["meta"]
    assert (meta["program"], meta["version"], meta["git_sha"]) == ("shop", "1.2", "abc")
    (tmp_path / "profile.json").unlink()
    run(RUN, SPANSCOPE_AUTO_FLUSH="0")
    assert not (tmp_path / "profile.json").exists()
    done = run("import spanscope; spanscope.init(sample_rate=2)", check=False)
    assert "ValueError" in done.stderr and "sample" in done.stderr


def test_an_exception_still_leaves_a_profile(run, tmp_path):
    done = run(RUN + "    raise SystemExit(3)", check=False)
    assert done.returncode == 3
    assert json.loads((tmp_path / "profile.json").read_text())["roots"]


def test_daemon_threads_and_open_calls_at_the_end(record):
    profile = record("""
        import threading, time
        import spanscope

        @spanscope.trace
        def tick(): time.sleep(0.001)

        @spanscope.trace(root=True)
        def serve():
            ready.set()
            while True: tick()

        ready = threading.Event()
        threading.Thread(target=serve, daemon=True).start()
        ready.wait()
        time.sleep(0.05)
    """)
    assert any(name.endswith("tick") for name in profile.tree)


@pytest.mark.parametrize("method", ["spawn", "forkserver", "fork"])
def test_every_process_has_its_own_profile(run, tmp_path, method):
    if method not in __import__("multiprocessing").get_all_start_methods():
        pytest.skip("not on this system")
    done = run(
        """
        import sys
        from concurrent.futures import ProcessPoolExecutor
        from multiprocessing import get_context
        import spanscope

        @spanscope.trace(root=True)
        def work(number): return number * 2

        @spanscope.trace(root=True)
        def run():
            with ProcessPoolExecutor(1, mp_context=get_context(sys.argv[1])) as pool:
                return list(pool.map(work, range(3)))

        if __name__ == "__main__":
            assert run() == [0, 2, 4]
    """,
        method,
    )
    children = [path for path in tmp_path.glob("profile.*.json")]
    main = json.loads((tmp_path / "profile.json").read_text())
    assert [span["name"] for span in main["spans"] if span["name"] == "run"]
    if method == "fork":
        assert not children
        assert 'get_context("spawn")' in done.stderr
    else:
        (child,) = children
        assert len(json.loads(child.read_text())["roots"]) == 3
        assert done.stderr == ""


@pytest.mark.skipif(not hasattr(os, "fork"), reason="not on this system")
def test_a_forked_process_does_not_disturb_the_parent(record):
    profile = record("""
        import os
        import spanscope

        @spanscope.trace(root=True)
        def run():
            child = os.fork()
            if child == 0:
                with spanscope.span("child"): pass
                os._exit(0)
            os.waitpid(child, 0)
            with spanscope.span("parent"): pass

        run()
    """)
    assert profile.tree == {"run": 1, "run > parent": 1}


@pytest.mark.skipif(sys.platform == "win32", reason="POSIX signals")
def test_a_signal_handler_that_records(record):
    profile = record("""
        import signal, time
        import spanscope

        @spanscope.trace
        def leaf(): pass

        def handler(*_):
            for _ in range(20): leaf()

        signal.signal(signal.SIGALRM, handler)
        signal.setitimer(signal.ITIMER_REAL, 0.0005, 0.0005)

        @spanscope.trace(root=True)
        def run():
            count, end = 0, time.monotonic() + 1
            while time.monotonic() < end:
                leaf()
                count += 1
            return count

        run()
        signal.setitimer(signal.ITIMER_REAL, 0)
    """)
    assert profile.dropped == 0


def test_report(run, tmp_path):
    run(RUN)
    done = run(
        """
        import spanscope, sys
        print(spanscope.report("profile.json", "--no-open", "--output", "report"))
        try:
            spanscope.report("missing.json")
        except ValueError as error:
            print("refused:", error)
    """,
        SPANSCOPE_OPEN="0",
    )
    assert (tmp_path / "report/index.html").exists()
    assert "refused:" in done.stdout


def test_flow_objects_and_probes_reach_the_profile(record):
    profile = record("""
        import spanscope

        class Cart:
            def __init__(self): self.items, self.total = [1, 2], 0

        @spanscope.trace(track=["cart"])
        def price(cart): cart.total = sum(cart.items)

        class Model:
            rows = [1.5] * 10
            @spanscope.trace(flow=spanscope.flow(reads=["self.rows"], result=True))
            def fit(self): return [2.5] * 10
            @spanscope.trace(memo_probe=spanscope.probe(result=True, values=True))
            def score(self, value): return value

        @spanscope.trace(root=True)
        def run():
            price(Cart())
            Model().fit()
            for _ in range(12): Model().score("same")

        run()
    """)
    (probe,) = profile.data["memo"]["probes"]
    assert (probe["calls"], probe["distinct_args"]) == (12, 1)
    assert "same" in json.dumps(probe)
    (instance,) = profile.data["objects"]["instances"]
    assert instance["calls"][0]["changed_calls"] == 1
    assert "self.rows" in json.dumps(profile.data["roots"][0]["execution"]["flow"])
    assert profile.dropped == 0
