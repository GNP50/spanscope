//! Fast, deterministic diagnostics computed from aggregate capture evidence.

use crate::profile;
use crate::stats::Stats;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

const MAX_PER_KIND: usize = 3;

#[derive(Default)]
struct Routine {
    stats: Stats,
    chains: Vec<u32>,
}

fn evidence(span: u32, routine: &Routine) -> profile::Evidence {
    profile::Evidence {
        chains: routine.chains.iter().copied().take(32).collect(),
        roots: Vec::new(),
        spans: vec![span],
    }
}

fn span_name(spans: &[profile::Span], id: u32) -> &str {
    spans
        .get(id as usize)
        .map(|span| span.name.as_str())
        .unwrap_or("unknown span")
}

fn insight(
    kind: &str,
    severity: profile::Severity,
    title: String,
    explanation: String,
    evidence: profile::Evidence,
    data: serde_json::Value,
) -> profile::Insight {
    profile::Insight {
        kind: kind.into(),
        severity,
        title,
        explanation,
        evidence,
        data,
    }
}

pub(crate) fn analyze(
    spans: &[profile::Span],
    chains: &[(Vec<u32>, Stats)],
    graph: &profile::Graph,
) -> profile::Analysis {
    if chains.is_empty() {
        return profile::Analysis {
            status: profile::AnalysisStatus::InsufficientData,
            insights: Vec::new(),
            sections: BTreeMap::from([(
                "deterministic_diagnostics".into(),
                profile::AnalysisSection {
                    status: profile::AnalysisStatus::InsufficientData,
                    explanation: "No observed chains were available for deterministic diagnostics."
                        .into(),
                    data: json!({ "algorithm": "deterministic-v1" }),
                },
            )]),
        };
    }

    let mut routines = BTreeMap::<u32, Routine>::new();
    for (chain_id, (path, stats)) in chains.iter().enumerate() {
        let Some(&span) = path.last() else { continue };
        let routine = routines.entry(span).or_default();
        routine.stats.merge(stats);
        routine.chains.push(chain_id as u32);
    }
    let mut insights = Vec::new();

    let total_self = routines.values().fold(0u64, |total, routine| {
        total.saturating_add(routine.stats.self_ns)
    });
    if total_self > 0 {
        let mut ranked = routines.iter().collect::<Vec<_>>();
        ranked.sort_by_key(|(span, routine)| (std::cmp::Reverse(routine.stats.self_ns), **span));
        for (&span, routine) in ranked.into_iter().take(MAX_PER_KIND) {
            let share = routine.stats.self_ns as f64 / total_self as f64;
            if share < 0.15 {
                continue;
            }
            let severity = if share >= 0.75 {
                profile::Severity::Critical
            } else if share >= 0.40 {
                profile::Severity::Warning
            } else {
                profile::Severity::Info
            };
            let name = span_name(spans, span);
            insights.push(insight(
                "hotspot.self_time",
                severity,
                format!("{name} concentrates active self time"),
                format!(
                    "This routine accounts for {:.1}% of observed exclusive active time across instrumented chains.",
                    share * 100.0
                ),
                evidence(span, routine),
                json!({
                    "share": share,
                    "self_ns": routine.stats.self_ns,
                    "total_self_ns": total_self,
                    "calls": routine.stats.count,
                    "matching_chains": routine.chains.len(),
                }),
            ));
        }
    }

    let mut tails = routines
        .iter()
        .filter_map(|(&span, routine)| {
            let p50 = routine.stats.percentile(50, 100);
            let p99 = routine.stats.percentile(99, 100);
            let long_enough = p99.saturating_sub(p50) >= 1_000;
            (routine.stats.count >= 20 && p50 > 0 && p99 >= p50.saturating_mul(4) && long_enough)
                .then_some((p99 as f64 / p50 as f64, span, p50, p99, routine))
        })
        .collect::<Vec<_>>();
    tails.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| left.1.cmp(&right.1))
    });
    for (ratio, span, p50, p99, routine) in tails.into_iter().take(MAX_PER_KIND) {
        let name = span_name(spans, span);
        insights.push(insight(
            "latency.long_tail",
            if ratio >= 10.0 {
                profile::Severity::Critical
            } else {
                profile::Severity::Warning
            },
            format!("{name} has a long latency tail"),
            format!(
                "Its approximate p99 is {ratio:.1}× its median across {} observations.",
                routine.stats.count
            ),
            evidence(span, routine),
            json!({ "p50_ns": p50, "p99_ns": p99, "ratio": ratio, "calls": routine.stats.count }),
        ));
    }

    let mut variable = routines
        .iter()
        .filter_map(|(&span, routine)| {
            let mean = routine.stats.mean_ns;
            let coefficient = if mean > 0.0 {
                routine.stats.std_ns() / mean
            } else {
                0.0
            };
            (routine.stats.count >= 20 && mean >= 1_000.0 && coefficient >= 1.0).then_some((
                coefficient,
                span,
                routine,
            ))
        })
        .collect::<Vec<_>>();
    variable.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| left.1.cmp(&right.1))
    });
    for (coefficient, span, routine) in variable.into_iter().take(MAX_PER_KIND) {
        let name = span_name(spans, span);
        insights.push(insight(
            "latency.high_variance",
            if coefficient >= 2.0 { profile::Severity::Critical } else { profile::Severity::Warning },
            format!("{name} has high duration variance"),
            format!("The standard deviation is {coefficient:.1}× the observed mean across {} calls.", routine.stats.count),
            evidence(span, routine),
            json!({ "mean_ns": routine.stats.mean_ns, "std_ns": routine.stats.std_ns(), "coefficient_of_variation": coefficient, "calls": routine.stats.count }),
        ));
    }

    let mut cancellations = routines
        .iter()
        .filter_map(|(&span, routine)| {
            let rate = if routine.stats.count > 0 {
                routine.stats.cancelled as f64 / routine.stats.count as f64
            } else {
                0.0
            };
            (routine.stats.count >= 10 && rate >= 0.05).then_some((rate, span, routine))
        })
        .collect::<Vec<_>>();
    cancellations.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| left.1.cmp(&right.1))
    });
    for (rate, span, routine) in cancellations.into_iter().take(MAX_PER_KIND) {
        let name = span_name(spans, span);
        insights.push(insight(
            "completion.cancellations",
            if rate >= 0.25 { profile::Severity::Critical } else { profile::Severity::Warning },
            format!("{name} is frequently cancelled"),
            format!("{:.1}% of {} observed invocations did not complete normally.", rate * 100.0, routine.stats.count),
            evidence(span, routine),
            json!({ "cancelled": routine.stats.cancelled, "calls": routine.stats.count, "rate": rate }),
        ));
    }

    let total_alloc = routines.values().fold(0u64, |total, routine| {
        total.saturating_add(routine.stats.alloc_bytes)
    });
    // A share of a total with holes would be a guess.
    #[cfg(feature = "ingest")]
    let uncounted = routines
        .values()
        .any(|routine| routine.stats.memory.unknown || routine.stats.detached);
    #[cfg(not(feature = "ingest"))]
    let uncounted = false;
    if total_alloc > 0 && !uncounted {
        let mut allocations = routines.iter().collect::<Vec<_>>();
        allocations
            .sort_by_key(|(span, routine)| (std::cmp::Reverse(routine.stats.alloc_bytes), **span));
        for (&span, routine) in allocations.into_iter().take(MAX_PER_KIND) {
            let share = routine.stats.alloc_bytes as f64 / total_alloc as f64;
            if routine.stats.alloc_bytes < 1_024 || share < 0.20 {
                continue;
            }
            let name = span_name(spans, span);
            // The runtime of another language counts bytes, not allocations.
            let (counted, data) = if routine.stats.allocs == 0 {
                (
                    "allocated bytes",
                    json!({ "alloc_bytes": routine.stats.alloc_bytes, "total_alloc_bytes": total_alloc, "share": share }),
                )
            } else {
                (
                    "gross requested allocation bytes",
                    json!({ "alloc_bytes": routine.stats.alloc_bytes, "allocations": routine.stats.allocs, "total_alloc_bytes": total_alloc, "share": share }),
                )
            };
            insights.push(insight(
                "allocation.hotspot",
                if share >= 0.50 && routine.stats.alloc_bytes >= 1_048_576 { profile::Severity::Warning } else { profile::Severity::Info },
                format!("{name} dominates recorded allocations"),
                format!("This routine accounts for {:.1}% of {counted} attributed directly to instrumented chains.", share * 100.0),
                evidence(span, routine),
                data,
            ));
        }
    }

    let top_level = chains
        .iter()
        .filter(|(path, _)| path.len() == 1)
        .map(|(path, _)| path[0])
        .collect::<BTreeSet<_>>();
    memory_insights(spans, &routines, &top_level, &mut insights);

    // Chains at the depth limit also hold every deeper call.
    let limit = crate::runtime::MAX_CHAIN_DEPTH;
    let deepest = chains
        .iter()
        .enumerate()
        .filter(|(_, (path, _))| path.len() >= limit as usize)
        .map(|(id, (path, _))| (id as u32, path[path.len() - 1]))
        .collect::<Vec<_>>();
    if !deepest.is_empty() {
        let spans = deepest.iter().map(|(_, span)| *span);
        insights.push(insight(
            "capture.depth_limit",
            profile::Severity::Info,
            format!("Call chains stop at {limit} levels"),
            format!("Recursion went at least {limit} levels deep. Deeper calls are counted at the last level, so their exact depth and nesting are not in this profile."),
            profile::Evidence {
                chains: deepest.iter().map(|(chain, _)| *chain).take(32).collect(),
                roots: Vec::new(),
                spans: spans.collect::<BTreeSet<_>>().into_iter().take(32).collect(),
            },
            json!({ "depth_limit": limit, "chains": deepest.len() }),
        ));
    }

    let mut fanout = BTreeMap::<u32, (BTreeSet<u32>, u64)>::new();
    for edge in &graph.edges {
        let entry = fanout.entry(edge.from).or_default();
        entry.0.insert(edge.to);
        entry.1 = entry.1.saturating_add(edge.calls);
    }
    let mut fanout = fanout
        .into_iter()
        .filter(|(_, (children, _))| children.len() >= 8)
        .collect::<Vec<_>>();
    fanout.sort_by_key(|(span, (children, _))| (std::cmp::Reverse(children.len()), *span));
    for (span, (children, calls)) in fanout.into_iter().take(MAX_PER_KIND) {
        let Some(routine) = routines.get(&span) else {
            continue;
        };
        let name = span_name(spans, span);
        insights.push(insight(
            "structure.high_fanout",
            if children.len() >= 16 { profile::Severity::Warning } else { profile::Severity::Info },
            format!("{name} calls many distinct routines"),
            format!("The observed call graph contains {} direct callees and {calls} child calls from this routine.", children.len()),
            evidence(span, routine),
            json!({ "direct_callees": children.len(), "child_calls": calls, "callee_spans": children }),
        ));
    }

    profile::Analysis {
        status: profile::AnalysisStatus::Complete,
        insights,
        sections: BTreeMap::from([(
            "deterministic_diagnostics".into(),
            profile::AnalysisSection {
                status: profile::AnalysisStatus::Complete,
                explanation: "Bounded rule-based diagnostics computed from observed aggregate evidence; severity is presentation priority, not probability.".into(),
                data: json!({
                    "algorithm": "deterministic-v1",
                    "thresholds": {
                        "hotspot_min_share": 0.15,
                        "long_tail_min_calls": 20,
                        "long_tail_min_ratio": 4.0,
                        "long_tail_min_spread_ns": 1_000,
                        "high_variance_min_calls": 20,
                        "high_variance_min_coefficient": 1.0,
                        "cancellation_min_calls": 10,
                        "cancellation_min_rate": 0.05,
                        "allocation_min_bytes": 1_024,
                        "allocation_min_share": 0.20,
                        "fanout_min_callees": 8,
                        "max_insights_per_kind": MAX_PER_KIND,
                    }
                }),
            },
        )]),
    }
}

/// Names small functions that cost more to trace than to run.
pub(crate) fn tracing_cost(
    analysis: &mut profile::Analysis,
    spans: &[profile::Span],
    chains: &[(Vec<u32>, Stats)],
    span_cost_ns: u64,
) {
    const MIN_COST_NS: u64 = 1_000_000;
    const MIN_SHARE: f64 = 0.10;
    let mut routines = BTreeMap::<u32, Routine>::new();
    let mut observed_ns = 0_u64;
    for (id, (path, stats)) in chains.iter().enumerate() {
        let Some(&span) = path.last() else { continue };
        if path.len() == 1 {
            observed_ns = observed_ns.saturating_add(stats.active_ns);
        }
        let routine = routines.entry(span).or_default();
        routine.stats.merge(stats);
        routine.chains.push(id as u32);
    }
    let mut costly = routines
        .iter()
        // Futures are not part of the estimate.
        .filter(|(_, routine)| routine.stats.polls == 0)
        .filter_map(|(&span, routine)| {
            let cost_ns = routine.stats.count.saturating_mul(span_cost_ns);
            let share = cost_ns as f64 / observed_ns.max(1) as f64;
            (cost_ns >= MIN_COST_NS && share >= MIN_SHARE && cost_ns > routine.stats.self_ns)
                .then_some((cost_ns, share, span, routine))
        })
        .collect::<Vec<_>>();
    costly.sort_by_key(|(cost_ns, _, span, _)| (std::cmp::Reverse(*cost_ns), *span));
    for (cost_ns, share, span, routine) in costly.into_iter().take(MAX_PER_KIND) {
        let name = span_name(spans, span);
        let stats = &routine.stats;
        analysis.insights.push(insight(
            "capture.overhead",
            if share >= 0.5 { profile::Severity::Warning } else { profile::Severity::Info },
            format!("Tracing {name} costs more than running it"),
            format!(
                "Tracing its {} calls took about {:.1} ms, against {:.1} ms of its own work: {:.0}% \
                 of the time under observation. Exclusive times leave this out, but inclusive times, \
                 percentiles, and the duration of the runs still contain it. Remove the attribute \
                 from this function to measure its callers undisturbed.",
                stats.count,
                cost_ns as f64 / 1e6,
                stats.self_ns as f64 / 1e6,
                share.min(1.0) * 100.0,
            ),
            evidence(span, routine),
            json!({
                "calls": stats.count,
                "tracing_ns": cost_ns,
                "self_ns": stats.self_ns,
                "share": share.min(1.0),
                "span_cost_ns": span_cost_ns,
            }),
        ));
    }
}

/// Times of an unoptimized program say little about the program people run.
pub(crate) fn unoptimized(analysis: &mut profile::Analysis, build: &profile::Build) {
    if analysis.status != profile::AnalysisStatus::Complete || !build.is_unoptimized() {
        return;
    }
    analysis.insights.push(insight(
        "capture.unoptimized",
        profile::Severity::Warning,
        "The program was compiled without optimization".into(),
        "Functions can take many times longer than in a release build, and not all by the same \
         factor, so the slowest ones here may not be the slowest there. Record again with \
         `--release`."
            .into(),
        profile::Evidence {
            chains: Vec::new(),
            roots: Vec::new(),
            spans: Vec::new(),
        },
        json!({ "debug_assertions": build.debug_assertions }),
    ));
}

const KIB: u64 = 1_024;
const MIB: u64 = 1_048_576;

fn net_bytes(stats: &Stats) -> i128 {
    i128::from(stats.memory.incl_alloc_bytes) - i128::from(stats.memory.incl_freed_bytes)
}

/// Heap diagnostics; silent unless an installed tracking allocator saw operations.
fn memory_insights(
    spans: &[profile::Span],
    routines: &BTreeMap<u32, Routine>,
    top_level: &BTreeSet<u32>,
    insights: &mut Vec<profile::Insight>,
) {
    // These need the operations of an allocator, not only a count of bytes.
    if routines
        .values()
        .all(|routine| routine.stats.allocs == 0 && routine.stats.memory.frees == 0)
    {
        return;
    }

    // Retention: most invocations return with more live heap than at entry.
    let mut retention = routines
        .iter()
        .filter_map(|(&span, routine)| {
            let stats = &routine.stats;
            let net = net_bytes(stats);
            let ratio = stats.memory.retaining_calls as f64 / stats.count.max(1) as f64;
            (net >= i128::from(64 * KIB) && ratio >= 0.5 && stats.count >= 2)
                .then_some((net, ratio, span, routine))
        })
        .collect::<Vec<_>>();
    retention.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.2.cmp(&right.2)));
    for (net, ratio, span, routine) in retention.into_iter().take(MAX_PER_KIND) {
        let name = span_name(spans, span);
        let stats = &routine.stats;
        insights.push(insight(
            "memory.retention",
            // Top-level spans hand nothing back to a caller, so retention there is suspicious.
            if top_level.contains(&span) && net >= i128::from(MIB) && ratio >= 0.9 {
                profile::Severity::Warning
            } else {
                profile::Severity::Info
            },
            format!("{name} keeps memory alive after returning"),
            format!(
                "{:.0}% of {} invocations returned with more live heap than at entry, {} net in total. This is expected for constructors and caches; otherwise it may be a leak.",
                ratio * 100.0,
                stats.count,
                format_bytes(net),
            ),
            evidence(span, routine),
            json!({
                "net_bytes": net as i64,
                "retaining_calls": stats.memory.retaining_calls,
                "calls": stats.count,
                "net_per_call_bytes": (net as f64 / stats.count.max(1) as f64),
                "net_bytes_max": stats.memory.net_max,
                "top_level": top_level.contains(&span),
            }),
        ));
    }

    // Transient peaks: a call holds far more memory than it keeps.
    let mut peaks = routines
        .iter()
        .filter_map(|(&span, routine)| {
            let memory = &routine.stats.memory;
            let kept = memory.net_max.max(0) as u64;
            (memory.peak_max >= MIB && memory.peak_max >= kept.saturating_mul(4)).then_some((
                memory.peak_max,
                span,
                routine,
            ))
        })
        .collect::<Vec<_>>();
    peaks.sort_by_key(|(peak, span, _)| (std::cmp::Reverse(*peak), *span));
    for (peak, span, routine) in peaks.into_iter().take(MAX_PER_KIND) {
        let name = span_name(spans, span);
        let memory = &routine.stats.memory;
        insights.push(insight(
            "memory.peak",
            if peak >= 64 * MIB { profile::Severity::Warning } else { profile::Severity::Info },
            format!("{name} has a high transient heap peak"),
            format!(
                "One invocation reached {} above its entry level while keeping at most {}. Streaming or reusing buffers would lower the peak.",
                format_bytes(i128::from(peak)),
                format_bytes(i128::from(memory.net_max.max(0))),
            ),
            evidence(span, routine),
            json!({
                "peak_bytes_max": peak,
                "mean_peak_bytes": memory.peak_sum as f64 / routine.stats.count.max(1) as f64,
                "net_bytes_max": memory.net_max,
                "calls": routine.stats.count,
            }),
        ));
    }

    // Churn: many short-lived direct allocations.
    let mut churn = routines
        .iter()
        .filter_map(|(&span, routine)| {
            let stats = &routine.stats;
            let per_call = stats.allocs as f64 / stats.count.max(1) as f64;
            let freed = stats.memory.frees as f64 / stats.allocs.max(1) as f64;
            (stats.allocs >= 1_000 && per_call >= 16.0 && freed >= 0.8).then_some((
                stats.allocs,
                per_call,
                span,
                routine,
            ))
        })
        .collect::<Vec<_>>();
    churn.sort_by_key(|(allocs, _, span, _)| (std::cmp::Reverse(*allocs), *span));
    for (allocs, per_call, span, routine) in churn.into_iter().take(MAX_PER_KIND) {
        let name = span_name(spans, span);
        let stats = &routine.stats;
        let average = stats.alloc_bytes / allocs.max(1);
        insights.push(insight(
            "memory.churn",
            if per_call >= 1_000.0 { profile::Severity::Warning } else { profile::Severity::Info },
            format!("{name} allocates and frees heavily"),
            format!(
                "{per_call:.0} allocations per call ({allocs} in total, {average} B on average) are mostly freed again. Preallocating with capacity or reusing buffers would cut allocator work.",
            ),
            evidence(span, routine),
            json!({
                "allocs": allocs,
                "allocs_per_call": per_call,
                "average_alloc_bytes": average,
                "alloc_bytes": stats.alloc_bytes,
                "freed_bytes": stats.memory.freed_bytes,
            }),
        ));
    }

    // Peak variance: a few invocations need far more memory than usual.
    let mut variance = routines
        .iter()
        .filter_map(|(&span, routine)| {
            let memory = &routine.stats.memory;
            let p50 = memory.peak_percentile(50, 100);
            let p99 = memory.peak_percentile(99, 100);
            (routine.stats.count >= 20 && p99 >= 256 * KIB && p99 >= p50.max(1).saturating_mul(8))
                .then_some((p99 as f64 / p50.max(1) as f64, p50, p99, span, routine))
        })
        .collect::<Vec<_>>();
    variance.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| left.3.cmp(&right.3))
    });
    for (ratio, p50, p99, span, routine) in variance.into_iter().take(MAX_PER_KIND) {
        let name = span_name(spans, span);
        insights.push(insight(
            "memory.peak_variance",
            profile::Severity::Info,
            format!("{name} occasionally needs much more memory"),
            format!(
                "The 99th percentile peak is {} against a median of {}; a minority of inputs drives memory use.",
                format_bytes(i128::from(p99)),
                format_bytes(i128::from(p50)),
            ),
            evidence(span, routine),
            json!({ "peak_p50_bytes": p50, "peak_p99_bytes": p99, "ratio": ratio, "calls": routine.stats.count }),
        ));
    }
}

fn format_bytes(bytes: i128) -> String {
    let magnitude = bytes.unsigned_abs() as f64;
    let sign = if bytes < 0 { "-" } else { "" };
    if magnitude >= MIB as f64 {
        format!("{sign}{:.1} MiB", magnitude / MIB as f64)
    } else if magnitude >= KIB as f64 {
        format!("{sign}{:.1} KiB", magnitude / KIB as f64)
    } else {
        format!("{sign}{magnitude:.0} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_evidence_backed_diagnostics() {
        let spans = vec![profile::Span {
            id: 0,
            name: "demo::work".into(),
            file: "demo.rs".into(),
            line: 1,
            tags: Vec::new(),
        }];
        let stats = Stats {
            count: 100,
            total_ns: 500_000,
            min_ns: 100,
            max_ns: 20_000,
            mean_ns: 2_000.0,
            m2_ns2: 1_600_000_000.0,
            self_ns: 400_000,
            cancelled: 10,
            alloc_bytes: 2_000_000,
            allocs: 100,
            buckets: BTreeMap::from([(100, 50), (2_000, 49), (20_000, 1)]),
            ..Stats::default()
        };
        let analysis = analyze(
            &spans,
            &[(vec![0], stats)],
            &profile::Graph {
                nodes: Vec::new(),
                edges: Vec::new(),
            },
        );
        let kinds = analysis
            .insights
            .iter()
            .map(|item| item.kind.as_str())
            .collect::<BTreeSet<_>>();
        assert_eq!(analysis.status, profile::AnalysisStatus::Complete);
        assert!(kinds.contains("hotspot.self_time"));
        assert!(kinds.contains("latency.long_tail"));
        assert!(kinds.contains("latency.high_variance"));
        assert!(kinds.contains("completion.cancellations"));
        assert!(kinds.contains("allocation.hotspot"));
        assert!(analysis
            .insights
            .iter()
            .all(|item| item.evidence.spans == vec![0] && item.evidence.chains == vec![0]));
    }

    #[test]
    fn empty_capture_is_explicitly_insufficient() {
        let analysis = analyze(
            &[],
            &[],
            &profile::Graph {
                nodes: Vec::new(),
                edges: Vec::new(),
            },
        );
        assert_eq!(analysis.status, profile::AnalysisStatus::InsufficientData);
        assert!(analysis.insights.is_empty());
    }
}
