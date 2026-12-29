//! `analysis.sections["io"]`: file, network, and waiting calls of each function.
//!
//! With the `io-tracker` feature the program contains its own definitions of the C
//! library's I/O functions, which the linker prefers over the shared library's.
//! Each one calls the original and adds the call to thread-local counters. Those
//! hold the calls of the innermost open span; the runtime moves them to its chain
//! whenever another span opens or closes.
//!
//! The wrappers may run inside signal handlers and before `main`, so they touch
//! nothing but thread-local cells that need no initialization and no destructor.

use crate::profile::{self, AnalysisStatus};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// What a call is for, which decides how to read its numbers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
// Unused where there are no wrappers.
#[cfg_attr(
    not(all(
        target_os = "linux",
        target_env = "gnu",
        not(target_feature = "crt-static")
    )),
    allow(dead_code)
)]
pub(crate) enum Kind {
    Read,
    Write,
    /// Names, attributes, and descriptors.
    Metadata,
    /// Blocks until something happens.
    Wait,
    /// Blocks until another thread releases a lock.
    Lock,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Read => "read",
            Kind::Write => "write",
            Kind::Metadata => "metadata",
            Kind::Wait => "wait",
            Kind::Lock => "lock",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Counts {
    pub(crate) calls: u64,
    pub(crate) errors: u64,
    pub(crate) bytes: u64,
    pub(crate) total_ns: u64,
}

impl Counts {
    const ZERO: Self = Self {
        calls: 0,
        errors: 0,
        bytes: 0,
        total_ns: 0,
    };

    fn add(&mut self, other: &Self) {
        self.calls = self.calls.saturating_add(other.calls);
        self.errors = self.errors.saturating_add(other.errors);
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.total_ns = self.total_ns.saturating_add(other.total_ns);
    }
}

/// Counts by function of the C library, only those called.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Calls(BTreeMap<usize, Counts>);

impl Calls {
    pub(crate) fn merge(&mut self, other: &Self) {
        for (operation, counts) in &other.0 {
            self.0.entry(*operation).or_default().add(counts);
        }
    }

    /// Calls of the given kinds.
    fn of(&self, kinds: &[Kind]) -> Counts {
        let mut total = Counts::ZERO;
        for (operation, counts) in &self.0 {
            if kinds.contains(&hooks::OPERATIONS[*operation].1) {
                total.add(counts);
            }
        }
        total
    }

    fn total(&self) -> Counts {
        let mut total = Counts::ZERO;
        self.0.values().for_each(|counts| total.add(counts));
        total
    }
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    not(target_feature = "crt-static"),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod hooks;

/// Platforms without the wrappers record nothing.
#[cfg(not(all(
    target_os = "linux",
    target_env = "gnu",
    not(target_feature = "crt-static"),
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
mod hooks {
    use super::{Calls, Kind};

    pub(crate) const SUPPORTED: bool = false;
    pub(super) const OPERATIONS: [(&str, Kind); 0] = [];

    pub(crate) struct Pause;

    impl Pause {
        pub(crate) fn new() -> Self {
            Self
        }
    }

    pub(crate) fn take() -> Option<Calls> {
        None
    }

    pub(crate) fn keep_linked() {}
}

pub(crate) use hooks::{keep_linked, take, Pause};

const MAX_INSIGHTS: usize = 5;
const MANY_CALLS: u64 = 1_000;
const SMALL_BYTES: u64 = 512;
/// Lock waits below this, or below this share of the observed time, are normal.
const MIN_LOCK_NS: u64 = 1_000_000;
const MIN_LOCK_SHARE: f64 = 0.05;

/// Calls made by a function itself, and by it with its callees.
#[derive(Default)]
struct Function {
    own: Calls,
    inclusive: Counts,
}

/// Adds the section and its insights. `calls` is indexed by exported chain.
pub(crate) fn extend(
    analysis: &mut profile::Analysis,
    spans: &[profile::Span],
    chains: &[(Vec<u32>, crate::stats::Stats)],
    calls: &BTreeMap<Vec<u32>, Calls>,
) {
    let mut functions = BTreeMap::<u32, Function>::new();
    for (path, calls) in calls {
        let total = calls.total();
        let mut callers = path.clone();
        callers.sort_unstable();
        callers.dedup();
        for span in callers {
            functions.entry(span).or_default().inclusive.add(&total);
        }
        if let Some(leaf) = path.last() {
            functions.entry(*leaf).or_default().own.merge(calls);
        }
    }
    let mut ordered = functions.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|(span, function)| {
        let total = function.own.total();
        (
            std::cmp::Reverse((total.total_ns, function.inclusive.total_ns)),
            **span,
        )
    });
    let mut span_calls = BTreeMap::<u32, u64>::new();
    let mut observed_ns = 0_u64;
    for (path, stats) in chains {
        if let Some(leaf) = path.last() {
            *span_calls.entry(*leaf).or_default() += stats.count;
        }
        if path.len() == 1 {
            observed_ns = observed_ns.saturating_add(stats.active_ns);
        }
    }
    let mut insights = Vec::new();
    for (&span, function) in &functions {
        let name = &spans[span as usize].name;
        // A call still open has no count yet.
        let of_calls = span_calls.get(&span).copied().unwrap_or(0).max(1);
        for (&operation, counts) in &function.own.0 {
            let (label, kind) = hooks::OPERATIONS[operation];
            if counts.calls < MANY_CALLS {
                continue;
            }
            let average = counts.bytes / counts.calls;
            let (insight, title, advice) = match kind {
                Kind::Read | Kind::Write if average < SMALL_BYTES => (
                    "io.small_transfers",
                    format!("{name} moves its data in many small {label} calls"),
                    format!(
                        "They moved {average} bytes each on average. Buffering, or handing \
                         several buffers over at once, would need fewer of them."
                    ),
                ),
                Kind::Metadata => (
                    "io.metadata",
                    format!("{name} calls {label} {} times", counts.calls),
                    "Check whether the same names are looked up again, or whether an earlier \
                     result already has the answer."
                        .to_owned(),
                ),
                _ => continue,
            };
            let share = counts.total_ns as f64 / observed_ns.max(1) as f64;
            insights.push((
                counts.total_ns,
                profile::Insight {
                    kind: insight.into(),
                    severity: if share >= 0.1 {
                        profile::Severity::Warning
                    } else {
                        profile::Severity::Info
                    },
                    title,
                    explanation: format!(
                        "It called {label} {} times itself, {:.1} for each of its {of_calls} \
                         calls, for {:.3} ms or {:.1}% of the time under observation; {} \
                         calls failed. {advice}",
                        counts.calls,
                        counts.calls as f64 / of_calls as f64,
                        counts.total_ns as f64 / 1e6,
                        share * 100.0,
                        counts.errors,
                    ),
                    evidence: profile::Evidence {
                        chains: Vec::new(),
                        roots: Vec::new(),
                        spans: vec![span],
                    },
                    data: json!({
                        "operation": label,
                        "calls": counts.calls,
                        "errors": counts.errors,
                        "average_bytes": average,
                        "total_ns": counts.total_ns,
                        "share": share,
                    }),
                },
            ));
        }
    }
    for (&span, function) in &functions {
        let waited = function.own.of(&[Kind::Lock]);
        let share = waited.total_ns as f64 / observed_ns.max(1) as f64;
        if waited.total_ns < MIN_LOCK_NS || share < MIN_LOCK_SHARE {
            continue;
        }
        let name = &spans[span as usize].name;
        insights.push((
            waited.total_ns,
            profile::Insight {
                kind: "wait.lock".into(),
                severity: if share >= 0.1 {
                    profile::Severity::Warning
                } else {
                    profile::Severity::Info
                },
                title: format!("{name} waits for a lock that another thread holds"),
                explanation: format!(
                    "It went to sleep {} times for {:.3} ms, all threads together. The time under \
                     observation is {:.3} ms. Hold the lock for less time, for example by \
                     computing first and locking only to store the result, or give each thread \
                     its own data and merge at the end.",
                    waited.calls,
                    waited.total_ns as f64 / 1e6,
                    observed_ns as f64 / 1e6,
                ),
                evidence: profile::Evidence {
                    chains: Vec::new(),
                    roots: Vec::new(),
                    spans: vec![span],
                },
                data: json!({
                    "waits": waited.calls,
                    "total_ns": waited.total_ns,
                    "share": share,
                }),
            },
        ));
    }
    explain_hotspots(analysis, &functions);
    insights.sort_by_key(|(total_ns, _)| std::cmp::Reverse(*total_ns));
    let insights = insights.into_iter().take(MAX_INSIGHTS);
    analysis
        .insights
        .extend(insights.map(|(_, insight)| insight));
    let (status, explanation) = if hooks::SUPPORTED {
        (
            AnalysisStatus::Complete,
            "Calls of I/O functions in the C library, and waits for locks and other threads, \
             charged to the innermost open span of the thread. `lock` is a wait for a standard \
             library mutex or read-write lock, `park` for a parked thread to be woken, and \
             `futex` for a condition variable or a lock of another library. Locks taken without \
             going to sleep are not counted. Not seen: system calls that a program makes itself, for example through \
             rustix or io_uring, and calls that the C library makes inside others, such as those \
             of realpath or of buffered FILE streams. Time includes waiting.",
        )
    } else {
        (
            AnalysisStatus::Skipped,
            "I/O tracking needs Linux with a dynamically linked GNU C library on x86-64 or AArch64.",
        )
    };
    analysis.sections.insert(
        "io".into(),
        profile::AnalysisSection {
            status,
            explanation: explanation.into(),
            data: json!({
                "algorithm": "libc-wrappers-v1",
                "functions": ordered
                    .into_iter()
                    .map(|(span, function)| section_entry(*span, function))
                    .collect::<Vec<_>>(),
            }),
        },
    );
}

/// A function that waits is no hotspot: optimizing its code would gain nothing.
fn explain_hotspots(analysis: &mut profile::Analysis, functions: &BTreeMap<u32, Function>) {
    for insight in &mut analysis.insights {
        let [span] = insight.evidence.spans[..] else {
            continue;
        };
        let (Some(function), Some(self_ns)) =
            (functions.get(&span), insight.data["self_ns"].as_u64())
        else {
            continue;
        };
        if insight.kind != "hotspot.self_time" {
            continue;
        }
        let waiting = function.own.of(&[Kind::Wait, Kind::Lock]).total_ns;
        let share = waiting as f64 / self_ns.max(1) as f64;
        if share >= 0.1 {
            insight.explanation.push_str(&format!(
                " Of that time, {:.0}% went to waiting for locks, other threads, or timers, not \
                 to work.",
                share.min(1.0) * 100.0
            ));
            insight.data["waiting_ns"] = waiting.into();
        }
    }
}

fn section_entry(span: u32, function: &Function) -> Value {
    let mut operations = function.own.0.iter().collect::<Vec<_>>();
    operations.sort_by_key(|(operation, counts)| (std::cmp::Reverse(counts.total_ns), **operation));
    let total = function.own.total();
    json!({
        "span": span,
        "calls": total.calls,
        "bytes": total.bytes,
        "total_ns": total.total_ns,
        "inclusive_calls": function.inclusive.calls,
        "inclusive_bytes": function.inclusive.bytes,
        "inclusive_ns": function.inclusive.total_ns,
        "operations": operations
            .into_iter()
            .map(|(operation, counts)| {
                let (label, kind) = hooks::OPERATIONS[*operation];
                json!({
                    "name": label,
                    "kind": kind.name(),
                    "calls": counts.calls,
                    "errors": counts.errors,
                    "bytes": counts.bytes,
                    "total_ns": counts.total_ns,
                })
            })
            .collect::<Vec<_>>(),
    })
}
