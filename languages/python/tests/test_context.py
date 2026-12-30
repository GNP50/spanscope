import sys

import pytest

WORK = """
import asyncio, threading, time
from concurrent.futures import ThreadPoolExecutor, as_completed
import spanscope

@spanscope.trace
def load(number=1):
    time.sleep(0.002)
    return number

@spanscope.trace
async def fetch(number=1):
    await asyncio.sleep(0.002)
    return number
"""


def joins(profile):
    kinds = [
        edge["kind"] for root in profile.data["roots"] for edge in root["execution"]["dependencies"]
    ]
    return kinds.count("join")


@pytest.mark.parametrize("patched", [False, True])
def test_threads_belong_to_the_call_that_started_them(record, patched):
    module = "threading" if patched else "spanscope"
    pool = "ThreadPoolExecutor" if patched else "spanscope.ThreadPoolExecutor"
    profile = record(
        WORK
        + f"""
{"spanscope.patch()" if patched else ""}

@spanscope.trace(root=True)
def run():
    threads = [{module}.Thread(target=load, name=f"loader {{n}}") for n in range(2)]
    for thread in threads: thread.start()
    for thread in threads: thread.join()
    with {pool}(2) as pool:
        assert list(pool.map(load, range(3))) == [0, 1, 2]
        futures = [pool.submit(load, n) for n in range(3)]
        assert {{future.result() for future in as_completed(futures)}} == {{0, 1, 2}}
        assert futures[0].exception() is None
        pool.submit(load)

run()
with {pool}(1) as pool:
    assert pool.submit(load, 7).result() == 7
"""
    )
    assert profile.tree == {"run": 1, "run > load": 9, "load": 1}
    assert profile.completions == {"complete"}
    assert joins(profile) == 9
    assert {"loader 0", "loader 1"} <= {thread["name"] for thread in profile.data["threads"]}
    assert profile.dropped == 0


def test_asyncio_patched(record):
    group = (
        """
    async with asyncio.TaskGroup() as group:
        group.create_task(fetch())
        group.create_task(fetch())
"""
        if sys.version_info >= (3, 11)
        else "    await asyncio.gather(fetch(), fetch())"
    )
    profile = record(
        WORK
        + f"""
spanscope.patch()

@spanscope.trace(root=True)
async def run():
    assert await asyncio.gather(fetch(1), fetch(2)) == [1, 2]
    task = asyncio.create_task(fetch(3), name="third")
    assert task.get_name() == "third"
    assert await task == 3
    assert await asyncio.to_thread(load, 4) == 4
{group}

asyncio.run(run())
assert asyncio.run(fetch(5)) == 5
"""
    )
    assert profile.tree == {"run": 1, "run > fetch": 5, "run > load": 1, "fetch": 1}
    assert profile.completions == {"complete"}
    assert joins(profile) >= 5
    assert profile.dropped == 0


@pytest.mark.skipif(sys.version_info < (3, 11), reason="asyncio.TaskGroup is new in 3.11")
def test_task_group(record):
    profile = record(
        WORK
        + """
@spanscope.trace(root=True)
async def run():
    async with spanscope.TaskGroup() as group:
        first, second = group.create_task(fetch(1)), group.create_task(fetch(2))
    assert first.result() + second.result() == 3

asyncio.run(run())
"""
    )
    assert profile.tree == {"run": 1, "run > fetch": 2}
    assert profile.completions == {"complete"}
    assert joins(profile) == 2


def test_attach_by_hand(record):
    profile = record(
        WORK
        + """
@spanscope.trace(root=True)
def run():
    context = spanscope.propagate()
    def work():
        with context.attach():
            load()
    threads = [threading.Thread(target=work) for _ in range(3)]
    for thread in threads: thread.start()
    for thread in threads: thread.join()
    context.join_point()

run()
"""
    )
    assert profile.tree == {"run": 1, "run > load": 3}
    assert profile.completions == {"complete"}
    assert joins(profile) == 3


def test_many_threads_at_once(record):
    profile = record("""
        import threading
        import spanscope

        @spanscope.trace
        def leaf(): pass

        @spanscope.trace(root=True)
        def run():
            for _ in range(3000): leaf()

        threads = [threading.Thread(target=run) for _ in range(8)]
        for thread in threads: thread.start()
        for thread in threads: thread.join()
    """)
    assert profile.tree == {"run": 8, "run > leaf": 24_000}
    assert profile.dropped == 0
