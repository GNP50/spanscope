---
title: Results on real projects
description: Changes that came from a profile, with links to the measurements.
sidebar:
  order: 4
---

| Project | What the profile pointed to | Result | Status |
| --- | --- | --- | --- |
| [Qdrant](https://github.com/qdrant/qdrant/pull/12389) | Payload field indexes are built one after the other, but do not depend on each other | Indexing stage with 24 fields on 8 threads: 15.1 s → 2.4 s. The Qdrant team then took it further with a single pass over the payloads | Merged |
| [sculta](https://github.com/wrong-nebula/sculta/issues/908) | Each cut scanned every face once per cylinder, so many holes got very slow | Plate with 400 holes: 3.4 s → 0.67 s | [Merged](https://github.com/wrong-nebula/sculta/commit/34f8c0003ba385028db191e54b840762da9e9eb1) |
| [LALRPOP](https://github.com/lalrpop/lalrpop/pull/1155) | Hot spots in lane table construction | Parser generation for the Solidity grammar: 645 ms → 63 ms | Under review |

The links have the full measurements and how they were taken.
