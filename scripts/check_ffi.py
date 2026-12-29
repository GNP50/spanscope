#!/usr/bin/env python3
"""Record a small program through `spanscope-ffi`, without a language package."""
import ctypes
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time

from check_contract import SCHEMA, validate_relations
from generate_bindings import LIBRARY

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "languages/python/src/spanscope"))
import _wire as wire  # noqa: E402


def load(folder):
    """The generated module looks for the library in its own folder."""
    subprocess.run(["cargo", "build", "--quiet", "--locked", "-p", "spanscope-ffi"],
                   cwd=ROOT, check=True)
    shutil.copy(ROOT / "target/debug" / LIBRARY, folder)
    shutil.copy(ROOT / "languages/python/src/spanscope/_ffi.py", Path(folder) / "ffi_under_test.py")
    sys.path.insert(0, folder)
    import ffi_under_test
    return ffi_under_test


def record(ffi, output):
    assert ffi.contract_version() == wire.CONTRACT_VERSION
    begin, calls = time.monotonic_ns(), iter(range(1, 1 << 40))
    version = ".".join(map(str, sys.version_info[:3]))
    runtime = ffi.Runtime(language="python", version=version, package="spanscope-python",
                          package_version="0.1.0", parallelism=ffi.Parallelism.WAITS)
    settings = ffi.Config(output=output, program="check_ffi", overwrite=True)
    try:
        ffi.track_open("too early")
    except ffi.SpanscopeError.NotCollecting:
        pass
    else:
        raise AssertionError("a track opened before the start")
    ffi.start(settings, runtime)
    try:
        ffi.start(settings, runtime)
    except ffi.SpanscopeError.Config:
        pass
    else:
        raise AssertionError("collection started twice")
    ffi.calibrate(10, 10, 10, 10)
    run, work, thread = (ffi.site(name, __file__, line, []) for line, name in
                         enumerate(["run", "work", "thread"], 1))
    rows = ffi.intern("rows")

    class Track:
        def __init__(self, name):
            self.id, self.block = ffi.track_open(name), bytearray()

        def put(self, kind, flags=0, site=0, call=0, value=0, payload=None):
            if payload is not None:
                flags, value = flags | wire.FLAG_PAYLOAD, len(payload)
            self.block += struct.pack("<BBHIQQQ", kind, flags, 0, site, call, value,
                                      time.monotonic_ns() - begin)
            if payload is not None:
                self.block += payload + bytes(-len(payload) % wire.RECORD_SIZE)

        def send(self):
            view = (ctypes.c_char * len(self.block)).from_buffer(self.block)
            ffi.submit_at(self.id, ctypes.addressof(view), len(self.block))
            del view
            self.block.clear()

    main = Track("main")
    root, spawn = next(calls), next(calls)
    main.put(wire.KIND_START, wire.FLAG_ROOT, run, root)
    main.put(wire.KIND_METRIC, 0, rows, root, struct.unpack("<Q", struct.pack("<d", 3.0))[0])
    main.put(wire.KIND_OUTCOME, call=root, payload="fatto".encode())
    for _ in range(20):
        call = next(calls)
        main.put(wire.KIND_START, 0, work, call, root)
        sum(range(20_000))
        main.put(wire.KIND_PROBE_ARGUMENTS, call=call, payload=bytes([wire.TAG_TRUE]))
        main.put(wire.KIND_END, call=call)
    main.put(wire.KIND_SPAWN, call=spawn, value=root)
    main.send()

    def other():
        track, attachment, call = Track("other"), next(calls), next(calls)
        track.put(wire.KIND_ATTACH, call=attachment, value=spawn)
        track.put(wire.KIND_START, 0, thread, call, root)
        time.sleep(0.001)
        track.put(wire.KIND_END, call=call)
        track.put(wire.KIND_DETACH, wire.FLAG_LAST, call=attachment)
        track.send()
        ffi.track_close(track.id)

    worker = threading.Thread(target=other)
    worker.start()
    worker.join()
    main.put(wire.KIND_JOIN, call=spawn, value=root)
    main.put(wire.KIND_RELEASE, call=spawn)
    main.put(wire.KIND_END, call=root)
    ffi.submit_bytes(main.id, bytes(main.block))
    if hasattr(os, "fork"):
        child = os.fork()
        if child == 0:
            try:
                ffi.flush(None, 0)
            except ffi.SpanscopeError.Export:
                try:
                    ffi.submit_bytes(main.id, bytes(32))
                except ffi.SpanscopeError.NotCollecting:
                    os._exit(0)
            os._exit(1)
        assert os.waitpid(child, 0)[1] == 0, "a forked child collected"
    assert ffi.flush(main.id, time.monotonic_ns() - begin) == output


def main():
    from jsonschema import Draft7Validator
    output = sys.argv[1] if len(sys.argv) > 1 else None
    with tempfile.TemporaryDirectory() as folder:
        output = str(Path(output or Path(folder) / "profile.json").resolve())
        ffi = load(folder)
        record(ffi, output)
        text = Path(output).read_text(encoding="utf-8")
        profile = json.loads(text)
        made = ffi.report([output, "--output", str(Path(folder) / "report"), "--no-open"])
        assert made.success and not made.errors, made
        page = Path(made.output.strip()).read_text(encoding="utf-8")
        assert '<script id="spanscope-profile"' in page
        refused = ffi.report(["missing.json"])
        assert not refused.success and "spanscope: missing.json" in refused.errors, refused
    Draft7Validator(json.loads(SCHEMA.read_text(encoding="utf-8"))).validate(profile)
    validate_relations(profile)
    assert profile["meta"]["runtime"]["language"] == "python", profile["meta"]
    assert profile["meta"]["capture"]["dropped_records"] == 0, profile["meta"]
    # Advice is written for the language of the program.
    assert "#[" not in text and "cargo" not in text, text
    assert "probe(result=True)" in text, "the profile has no advice for Python"
    (run,) = profile["roots"]
    assert run["outcome"] == "fatto" and run["metrics"] == {"rows": 3.0}, run
    assert run["execution"]["status"] == "complete", run["execution"]["status"]
    counts = {tuple(chain["path"]): chain["count"] for chain in profile["chains"]}
    assert sorted(counts.values()) == [1, 1, 20], counts
    print("a program that only writes events gives a valid profile")


if __name__ == "__main__":
    main()
