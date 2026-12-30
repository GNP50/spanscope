---
title: Patterns across runs
description: Shapes of runs, outliers, shifts, and growth with a metric.
---

When a profile has enough runs, spanscope looks for patterns among them. In Rust this needs
the feature `ml`; the other languages always do it.

| Section | Method | Finds |
| --- | --- | --- |
| `clusters` | k-means over each run's per-routine time shares and log duration; k by silhouette, no cluster smaller than 3 runs | Distinct shapes of execution and the routines that set them apart |
| `anomalies` | median/MAD robust z of log duration within each shape | Runs much slower or faster than runs like them |
| `changepoints` | binary segmentation with a Mann–Whitney rank statistic over runs in start order | When run duration shifted, and by how much |
| `complexity` | least-squares fits of log n, n, n log n, n² against numeric root metrics, for run duration and top routines | Routines that grow quadratically with input size |
| `object_churn` | robust z of version counts within each tracked type | Instances that change far more than their peers |

The results are the same every time, and `insufficient_data` says that there are too few runs.
In Rust, try `cargo run -p spanscope --features ml,object-tracking --example ml_patterns`.

To see how single calls of one function grow, declare the size of its input; see
[Growth with the input](/spanscope/guides/growth/).
