//! `analysis.sections["cores"]`: how many processors the runs kept busy.

use crate::profile::{self, AnalysisStatus};
use crate::runtime::Busy;
use serde_json::json;

/// The clocks say little about shorter periods.
const MIN_ELAPSED_NS: u64 = 10_000_000;
/// Threads that together do less than half of what they could.
const IDLE: f64 = 0.5;

/// Adds the section, and an insight when threads mostly waited.
pub(crate) fn extend(analysis: &mut profile::Analysis, busy: Option<Busy>, threads: usize) {
    let available = std::thread::available_parallelism().map_or(1, usize::from);
    let Some(busy) = busy else {
        analysis.sections.insert(
            "cores".into(),
            profile::AnalysisSection {
                status: AnalysisStatus::Skipped,
                explanation: "This needs a completed root on Linux or macOS.".into(),
                data: json!({ "algorithm": "process-cpu-time-v1" }),
            },
        );
        return;
    };
    let average = busy.cpu_ns as f64 / busy.elapsed_ns as f64;
    let enough = busy.elapsed_ns >= MIN_ELAPSED_NS;
    let usable = threads.min(available);
    if enough && usable >= 2 && average < IDLE * usable as f64 {
        analysis.insights.push(profile::Insight {
            kind: "cores.idle".into(),
            severity: profile::Severity::Info,
            title: format!("{threads} threads kept {average:.1} cores busy"),
            explanation: format!(
                "While runs were open, the program used {:.1} ms of processor time in {:.1} ms, on \
                 a machine that offers {available} cores. The threads took turns or waited: look \
                 for a lock held during the work, for fewer workers than intended, or for one \
                 long piece of work at the end. The `io-tracker` feature shows the waits of each \
                 function. Waiting for a network or a disk is no fault. Other programs that used the \
                 processors at the same time lower the number too: record on a quiet machine.",
                busy.cpu_ns as f64 / 1e6,
                busy.elapsed_ns as f64 / 1e6,
            ),
            evidence: profile::Evidence {
                chains: Vec::new(),
                roots: Vec::new(),
                spans: Vec::new(),
            },
            data: json!({
                "average_cores": average,
                "threads": threads,
                "available_cores": available,
            }),
        });
    }
    analysis.sections.insert(
        "cores".into(),
        profile::AnalysisSection {
            status: if enough {
                AnalysisStatus::Complete
            } else {
                AnalysisStatus::InsufficientData
            },
            explanation: "Processor time of the whole process, threads without spans included, \
                          divided by the time during which at least one run was open."
                .into(),
            data: json!({
                "algorithm": "process-cpu-time-v1",
                "elapsed_ns": busy.elapsed_ns,
                "cpu_ns": busy.cpu_ns,
                "average_cores": average,
                "available_cores": available,
                "threads": threads,
            }),
        },
    );
}
