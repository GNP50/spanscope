---
title: Add a language
description: The steps from an empty folder to a package.
sidebar:
  order: 2
---

1. **Bindings.** Find a generator that supports UniFFI 0.31, and add it to
   `scripts/generate_bindings.py` with a fixed version. Add the language to
   `scripts/generate_wire.py`, which writes the numbers of the event format.
2. **Recorder.** Write [events](/spanscope/project/events/) into a buffer for each thread, and
   hand it over when it is full. Measure what a span costs from the first day.
3. **Values.** Encode arguments as the event format says, and test against
   `conformance/values.json`.
4. **Marks.** Offer the [same marks](/spanscope/reference/annotations/) in the usual way of the
   language. Result, exceptions, and signature of a marked function must not change.
5. **Conformance.** Write the scenarios in `conformance/<language>`, and name the command in
   `scripts/check_conformance.py`. List in `conformance/languages/<language>.json` what the
   language can do and what it does differently.
6. **Advice.** Add the texts of the language to `spanscope-core/src/languages.json`, so that the
   report never shows a mark from another one.
7. **Documentation.** Add the language to `site/languages.json`, its examples to
   `site/examples/<language>`, its page, and its column in the tables. Then run
   `scripts/check_examples.py`.

A package must stay out of the way: when the library is missing it warns once and the program
runs on, and with `SPANSCOPE_ENABLED=0` it does nothing.
