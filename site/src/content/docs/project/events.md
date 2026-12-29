---
title: Event format
description: What the language packages send to the engine.
sidebar:
  order: 3
---

The spanscope packages for languages other than Rust write what happens into a buffer and
hand it to the engine through `spanscope-ffi`. This page describes those events. You need
it to write or change a package, not to use one.

The numbers are defined in `spanscope-core/src/ingest/wire.rs`. `scripts/generate_wire.py`
copies them to every package.

## Records

A block is a sequence of 32-byte records. All numbers are little-endian.

| Offset | Type | Field |
| --- | --- | --- |
| 0 | `u8` | kind |
| 1 | `u8` | flags |
| 2 | `u16` | zero |
| 4 | `u32` | `site`: number of a place from `site()`, or of a name from `intern()` |
| 8 | `u64` | `call`: number of the call, unique in the process and never zero |
| 16 | `u64` | `value` |
| 24 | `u64` | `at`: nanoseconds on the clock of the package |

With the flag `PAYLOAD`, `value` bytes follow the record. Zeros fill them up to a multiple of
32 bytes.

| Kind | `site` | `call` | `value` | Flags and meaning |
| --- | --- | --- | --- | --- |
| `START` | place | the new call | parent call, or 0 | `ROOT`: a run of its own. `ASYNC`: it can be suspended, and first runs at its first `RESUME`. `DETACHED`, with `ASYNC`: the language does not show when it runs |
| `END` | | call | | `CANCELLED`: it ended with an exception or was abandoned |
| `RESUME`, `SUSPEND` | | asynchronous call | | It runs on this track between the two |
| `SIZE` | | innermost call | size | Size of the input |
| `METRIC` | name | call | bits of an `f64` | Metric of the open runs |
| `ATTRIBUTE` | name | call | length | The payload is UTF-8 text |
| `OUTCOME` | | call | length | The payload is UTF-8 text |
| `SPAWN` | | the new spawn | parent call | Work is about to be started elsewhere |
| `ATTACH` | | the attachment | spawn | The work runs on this track from here. `ASYNC`: it comes and goes with the steps of a task |
| `DETACH` | | attachment | | It stops running. `LAST`: it ended |
| `JOIN` | | spawn | parent call | The parent waited for all work of the spawn |
| `RELEASE` | | spawn | | No more work will be attached |
| `PROBE_ARGUMENTS` | | call | length | The payload is a value. Without `PAYLOAD` the arguments are unobservable |
| `PROBE_RESULT` | | call | length | The payload is a value |
| `PROBE_TEXT` | | call | length | The payload is the text of the arguments, only on request |
| `FLOW` | name of the datum | call | length | `EXIT`: as the call left it. `MORE`: another datum of the same moment follows |
| `TRACK` | | call | length | The payload is an object. `EXIT`: as the call left it |
| `ACCESS` | name of a path | call | count | Fields of a tracked argument were read, written, or called. `at` is not a time |
| `MEMO` | name of the cache | operation | amount | Counts what happened in a cache |
| `PROCESSOR` | | | nanoseconds | Processor time of the process, written before the `START` and the `END` of a run |
| `OVERHEAD` | | call | nanoseconds | The package itself worked for this long, for example to encode arguments |
| `ALLOCATED` | | | bytes | The thread allocated this much that belongs to what runs innermost. `DETACHED`: the language cannot count what that call allocates. `at` is not read |
| `STREAM` | | stream, or 0 | | The next records belong to another ordered sequence on the same track. `LAST`: that sequence ended |

## Rules

- **The parent is explicit.** Tasks alternate on one thread, so a stack for each thread would
  give wrong parents. Synchronous calls of one stream must nest.
- **Order.** Events of a stream are in order. Between streams, the cause comes first: code that
  starts work submits its block before the work can run, and code that ends work submits its
  block before it reports the end.
- **What runs is a stack.** `SUSPEND` and `DETACH` count only for the innermost one, and a call
  that runs is suspended before its `END`. An attachment that has stopped is attached once more
  for its last `DETACH`.
- **Clock.** `at` comes from a monotonic clock of the language. `start` gets what it says at that
  moment as `origin_ns`, and the engine subtracts it. The engine has no clock of its own.
- **Numbers of calls are never reused.** The engine survives it, but the profile is wrong.
- **Bad input.** A record that makes no sense is dropped and counted in `dropped_records`. When
  the length of a payload is wrong, the rest of the block is dropped as well.
- **Fork.** A child process created with `fork` does not collect. Every call fails with
  `NotCollecting`.

Polls that no caller, attachment, or awaiting parent explains leave the evidence of a run
`partial`. A package that starts a task therefore writes `SPAWN` and `ATTACH` for it, and
`JOIN` after the wait.

## Accesses to fields

A language that can rewrite the code of a function counts its reads and writes of the fields of
the tracked arguments, and writes one `ACCESS` record for each path, kind, and line, before the
`EXIT` records of the call. `value` is how often it happened, `site` is the number that `intern`
gave the path, such as `items[*].price`, and `at` holds:

| Bits | Content |
| --- | --- |
| 0 to 31 | line in the source |
| 32 to 47 | position of the argument among the `TRACK` records of the call, from 0 |
| 48 to 55 | 0 read, 1 write, 2 receiver of a method call |

Paths are relative to the argument, and empty for the argument itself. The meaning is that of
`#[derive(Tracked)]` in Rust: only the code of the function counts, not of what it calls; the
longest path of an expression counts once; `x.f += 1` is one write. An argument that is passed on
whole is a call of the empty path. A call keeps 4,096 records.

## Allocated bytes

A language whose runtime counts the bytes that a thread allocates reads that counter and writes
`ALLOCATED` with the difference, before any event that changes what runs innermost on the thread.
It reads the counter again when its own work is done, so that what the package allocates is left
out. The first record of the process sets `meta.capture.alloc_bytes_tracked`.

A package that cannot count the bytes of one call, such as of a virtual thread of Java, writes the
record with `DETACHED`, after the `START` or `RESUME` of that call. The chain then has
`alloc_unknown` and no number; a zero would look like a measurement. The same holds for a
`DETACHED` asynchronous call.

Only bytes come from this record. The profile has no `memory` section for them, `allocs` stays
zero, and nothing about freed, retained, or peak memory can be read from it.

## Values

Arguments, data, and objects are written in one canonical encoding, so that equal values
have equal bytes. The first byte is the type. Lengths and counts are `u32`.

| Type | Content |
| --- | --- |
| null, false, true | nothing |
| integer | length, then two's complement. The length is `bits(abs(n)) / 8 + 1`, rounded down |
| float | bits of an `f64`. `0.0` and `-0.0` differ, a NaN equals itself |
| text | length, then UTF-8 |
| bytes | length, then the bytes |
| list, tuple | count, then the values |
| set | count, then the values ordered by their encoding |
| map | count, then keys and values, ordered by the encoding of the key |
| object | length and text of the type name, a value that identifies the object or null, count, then for each field the length and text of its name and its value |
| buffer | length and text of the element type, then length and bytes |
| address | `u64`, only in `FLOW` |
| unobservable | nothing. For a generator, a stream, or anything that reading would change |

The payload of `FLOW` is a list of four values: the name of the type as text, an address or
null, the size in bytes as an integer or null, and the value itself.

Values can be nested 64 levels deep. `conformance/values.json` holds examples that every
package encodes in its tests.
