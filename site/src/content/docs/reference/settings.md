---
title: Settings
description: Environment variables and their defaults.
sidebar:
  order: 3
---

A value in the code wins over the environment variable, which wins over the default. The
variables are the same in every language.

| Variable | Default | Meaning |
| --- | --- | --- |
| `SPANSCOPE_OUTPUT` | `spanscope.json` | Where the profile goes |
| `SPANSCOPE_FORMAT` | `json` | `json`, `gzip`, or `text` for a short summary |
| `SPANSCOPE_SAMPLE_RATE` | `1` | Share of the runs to record, from 0 to 1 |
| `SPANSCOPE_MAX_ROOTS` | `10000` | Runs to keep. Older ones are dropped and counted |
| `SPANSCOPE_SUBTRACT_OVERHEAD` | `1` | `0` leaves the cost of recording in the self times |
| `SPANSCOPE_AUTO_FLUSH` | `1` | `0` writes no profile when the program ends |
| `SPANSCOPE_OVERWRITE` | `1` | `0` refuses to replace a file |
| `SPANSCOPE_PROGRAM`, `SPANSCOPE_VERSION`, `SPANSCOPE_GIT_SHA` | | Name the recording in the report |
| `SPANSCOPE_FLOW_MIN_BYTES` | `16` | Smaller data are weak evidence |
| `SPANSCOPE_FLOW_LIMIT` | `16384` | Data accesses to keep for each run |
| `SPANSCOPE_MAX_OBJECTS` | `10000` | Tracked objects to keep |
| `SPANSCOPE_OBJECT_HISTORY` | `64` | Versions to keep for each object |
| `SPANSCOPE_ENABLED` | `1` | `0` switches the packages other than Rust and C off |
| `SPANSCOPE_SAMPLER_RATE` | `250` | Interruptions for each second of work, with the Rust feature `sampler` |
| `SPANSCOPE_OPEN` | `0` | `1` opens the report when the command has made it |

Finished runs share about 32 MiB of memory beyond that. The oldest first lose the intervals of
their calls, with evidence marked `truncated`, and are then dropped.
