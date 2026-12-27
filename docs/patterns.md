# Find patterns across runs

With the `ml` feature, export adds statistical sections to `analysis.sections` and turns strong findings into insights:

| Section | Method | Finds |
| --- | --- | --- |
| `clusters` | k-means over each run's per-routine time shares and log duration; k by silhouette, no cluster smaller than 3 runs | Distinct shapes of execution and the routines that set them apart |
| `anomalies` | median/MAD robust z of log duration within each shape | Runs much slower or faster than runs like them |
| `changepoints` | binary segmentation with a Mann–Whitney rank statistic over runs in start order | When run duration shifted, and by how much |
| `complexity` | least-squares fits of log n, n, n log n, n² against numeric root metrics, for run duration and top routines | Routines that grow quadratically with input size |
| `object_churn` | robust z of version counts within each tracked type | Instances that change far more than their peers |

Everything is deterministic and dependency-free, runs offline at export, and reports `insufficient_data` when there are too few runs. Try `cargo run -p spanscope --features ml,object-tracking --example ml_patterns`.

The `complexity` section relates whole runs to a metric. To see how single calls of one function grow, declare the size of its input instead; it needs no feature beyond `enabled`. See [Find hidden costs](hidden-costs.md#growth-with-the-input).
