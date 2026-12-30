//! What changed between two versions, and the thresholds that make it a failure.

use super::repeat::{self, verdict, Side, Spread, Verdict};
use crate::profile::{Chain, Profile};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Metric {
    SelfTime,
    P99,
    Calls,
    AllocBytes,
    /// Time during which at least one root ran, for the whole profile.
    Wall,
}

impl Metric {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "self" | "self_time" => Ok(Self::SelfTime),
            "p99" => Ok(Self::P99),
            "calls" => Ok(Self::Calls),
            "alloc" | "alloc_bytes" => Ok(Self::AllocBytes),
            "wall" => Ok(Self::Wall),
            _ => Err(format!(
                "unknown comparison metric {value:?}; expected self, p99, calls, alloc, or wall"
            )),
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::SelfTime => "self",
            Self::P99 => "p99",
            Self::Calls => "calls",
            Self::AllocBytes => "alloc",
            Self::Wall => "wall",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct GateRule {
    pub(super) metric: Metric,
    /// Percentage threshold in basis points: 10% is 1,000 basis points.
    pub(super) basis_points: u64,
}

impl GateRule {
    pub(super) fn parse(value: &str) -> Result<Self, String> {
        let (metric, threshold) = value
            .split_once(':')
            .ok_or("--fail-if expects METRIC:+PERCENT%, for example p99:+10%")?;
        let threshold = threshold
            .strip_suffix('%')
            .ok_or("--fail-if percentage must end with %")?;
        let threshold = threshold.strip_prefix('+').unwrap_or(threshold);
        let percent = threshold
            .parse::<f64>()
            .map_err(|_| "--fail-if percentage is not a number")?;
        if !percent.is_finite() || percent < 0.0 {
            return Err("--fail-if percentage must be finite and non-negative".into());
        }
        let basis_points = (percent * 100.0).round();
        if basis_points > u64::MAX as f64 {
            return Err("--fail-if percentage is too large".into());
        }
        Ok(Self {
            metric: Metric::parse(metric)?,
            basis_points: basis_points as u64,
        })
    }

    pub(super) fn percent(&self) -> f64 {
        self.basis_points as f64 / 100.0
    }
}

#[derive(Clone, Debug)]
pub(super) struct Routine {
    pub(super) name: String,
    pub(super) file: String,
    calls: u128,
    self_ns: u128,
    p99_ns: u128,
    alloc_bytes: u128,
    /// Some of its bytes could not be counted, so the routine has no total.
    alloc_unknown: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Violation {
    pub(super) routine: String,
    pub(super) file: String,
    pub(super) metric: Metric,
    pub(super) baseline: u128,
    pub(super) candidate: u128,
    pub(super) threshold_percent: f64,
}

impl Violation {
    pub(super) fn delta_percent(&self) -> f64 {
        self.candidate as f64 / self.baseline as f64 * 100.0 - 100.0
    }
}

fn merge_histogram(target: &mut BTreeMap<u64, u128>, chain: &Chain) {
    for bucket in &chain.histogram.buckets {
        *target.entry(bucket.upper_ns).or_default() += u128::from(bucket.count);
    }
}

fn p99(buckets: &BTreeMap<u64, u128>, count: u128) -> u128 {
    if count == 0 {
        return 0;
    }
    let target = (count * 99).div_ceil(100);
    let mut seen = 0u128;
    for (upper, bucket_count) in buckets {
        seen += bucket_count;
        if seen >= target {
            return u128::from(*upper);
        }
    }
    0
}

pub(super) fn aggregate(profile: &Profile) -> HashMap<String, Routine> {
    let spans = profile
        .spans
        .iter()
        .map(|span| (span.id, span))
        .collect::<HashMap<_, _>>();
    let mut routines = HashMap::<String, (Routine, BTreeMap<u64, u128>)>::new();
    for chain in &profile.chains {
        let Some(span) = chain.path.last().and_then(|id| spans.get(id)) else {
            continue;
        };
        let key = format!("{}\0{}", span.name, span.file);
        let (routine, buckets) = routines.entry(key).or_insert_with(|| {
            (
                Routine {
                    name: span.name.clone(),
                    file: span.file.clone(),
                    calls: 0,
                    self_ns: 0,
                    p99_ns: 0,
                    alloc_bytes: 0,
                    alloc_unknown: false,
                },
                BTreeMap::new(),
            )
        });
        routine.calls += u128::from(chain.count);
        routine.self_ns += u128::from(chain.self_ns);
        routine.alloc_bytes += u128::from(chain.alloc_bytes);
        routine.alloc_unknown |= chain.alloc_unknown;
        merge_histogram(buckets, chain);
    }
    routines
        .into_iter()
        .map(|(key, (mut routine, buckets))| {
            routine.p99_ns = p99(&buckets, routine.calls);
            (key, routine)
        })
        .collect()
}

impl Routine {
    /// Zero for a metric of the whole profile.
    pub(super) fn value(&self, metric: Metric) -> u128 {
        match metric {
            Metric::SelfTime => self.self_ns,
            Metric::P99 => self.p99_ns,
            Metric::Calls => self.calls,
            // Zero, which no rule compares.
            Metric::AllocBytes if self.alloc_unknown => 0,
            Metric::AllocBytes => self.alloc_bytes,
            Metric::Wall => 0,
        }
    }

    /// `None` when some of its bytes could not be counted.
    #[cfg(feature = "catalog")]
    pub(super) fn allocated(&self) -> Option<u128> {
        (!self.alloc_unknown).then_some(self.alloc_bytes)
    }
}

/// Time during which at least one retained root ran. Self times of threads that
/// work at once add up, so they hide what running in parallel gained.
pub(super) fn wall_ns(profile: &Profile) -> u128 {
    let mut intervals = profile
        .roots
        .iter()
        .map(|root| {
            let start = root.t_start_ns;
            (start, start.saturating_add(root.duration_ns))
        })
        .collect::<Vec<_>>();
    intervals.sort_unstable();
    let (mut total, mut reached) = (0, 0);
    for (start, end) in intervals {
        total += u128::from(end.saturating_sub(start.max(reached)));
        reached = reached.max(end);
    }
    total
}

/// Whether a rule fails. A percentage increase from zero is undefined.
fn exceeds(rule: &GateRule, baseline: u128, candidate: u128) -> bool {
    if baseline == 0 {
        return false;
    }
    let threshold = baseline
        .saturating_mul(10_000u128 + u128::from(rule.basis_points))
        .div_ceil(10_000);
    if rule.basis_points == 0 {
        candidate > baseline
    } else {
        candidate >= threshold
    }
}

/// Compares medians. With enough recordings, a difference within the noise passes.
pub(super) fn evaluate(baseline: &Side, candidate: &Side, rules: &[GateRule]) -> Vec<Violation> {
    let mut violations = Vec::new();
    let mut check = |key: &str, name: &str, file: &str, rule: &GateRule| {
        let before = baseline.values(key, rule.metric);
        let after = candidate.values(key, rule.metric);
        let medians = (Spread::of(&before).median, Spread::of(&after).median);
        if exceeds(rule, medians.0, medians.1) && verdict(&before, &after) != Verdict::Noise {
            violations.push(Violation {
                routine: name.into(),
                file: file.into(),
                metric: rule.metric,
                baseline: medians.0,
                candidate: medians.1,
                threshold_percent: rule.percent(),
            });
        }
    };
    let (of_all, of_routines) = rules
        .iter()
        .partition::<Vec<_>, _>(|rule| rule.metric == Metric::Wall);
    // New and non-zero metrics remain visible in the HTML diff but do not
    // fail percentage-only CI gates.
    for key in candidate.keys().intersection(&baseline.keys()) {
        let Some(routine) = candidate.routine(key) else {
            continue;
        };
        for rule in &of_routines {
            check(key, &routine.name, &routine.file, rule);
        }
    }
    for rule in of_all {
        check("", "all runs", "", rule);
    }
    violations.sort_by(|left, right| {
        right
            .delta_percent()
            .total_cmp(&left.delta_percent())
            .then_with(|| left.routine.cmp(&right.routine))
    });
    violations
}

pub(super) fn markdown_text(value: &str) -> String {
    value.replace(['\r', '\n'], " ").replace('|', "\\|")
}

pub(super) fn markdown(
    (baseline_name, baseline): (&str, &Side),
    (candidate_name, candidate): (&str, &Side),
    rules: &[GateRule],
    violations: &[Violation],
) -> String {
    let mut output = String::from("# SpanScope regression gate\n\n");
    output.push_str(if violations.is_empty() {
        "**Result: PASS**\n\n"
    } else {
        "**Result: FAIL**\n\n"
    });
    output.push_str(&format!(
        "Baseline: `{}`  \nCandidate: `{}`\n\n",
        markdown_text(baseline_name),
        markdown_text(candidate_name)
    ));
    let differences = repeat::build_differences(baseline, candidate);
    if !differences.is_empty() {
        output.push_str(
            "**The programs were compiled differently**, so this compares more than the code:\n\n",
        );
        for difference in &differences {
            output.push_str(&format!("- {}\n", markdown_text(difference)));
        }
        output.push('\n');
    }
    let runtimes = repeat::runtime_differences(baseline, candidate);
    if !runtimes.is_empty() {
        output.push_str(
            "**The programs ran on different versions**, so this compares more than the code:\n\n",
        );
        for runtime in runtimes {
            output.push_str(&format!("- {}\n", markdown_text(runtime)));
        }
        output.push('\n');
    }
    let median = |side: &Side| Spread::of(&side.values("", Metric::Wall)).median;
    let (before, after) = (median(baseline), median(candidate));
    if before > 0 && after > 0 {
        output.push_str(&format!(
            "Elapsed time of all runs: {:.3} ms → {:.3} ms ({:+.1}%), {} → {} runs.{}\n\n",
            before as f64 / 1e6,
            after as f64 / 1e6,
            after as f64 / before as f64 * 100.0 - 100.0,
            baseline.runs(),
            candidate.runs(),
            if baseline.evicted() || candidate.evicted() {
                " Runs that the recording limit evicted are missing from it."
            } else {
                ""
            },
        ));
    }
    if baseline.recordings() > 1 || candidate.recordings() > 1 {
        output.push_str(&repeat::markdown(baseline, candidate));
        output.push('\n');
    }
    if rules.is_empty() {
        output.push_str("No failure thresholds were configured.\n");
        return output;
    }
    output.push_str("Configured thresholds: ");
    output.push_str(
        &rules
            .iter()
            .map(|rule| format!("`{}:+{}%`", rule.metric.name(), rule.percent()))
            .collect::<Vec<_>>()
            .join(", "),
    );
    output.push_str(".\n\n");
    if violations.is_empty() {
        output.push_str("Nothing exceeded a configured threshold.\n");
    } else {
        output.push_str("| Routine | Metric | Baseline | Candidate | Delta | Threshold |\n");
        output.push_str("| --- | ---: | ---: | ---: | ---: | ---: |\n");
        for violation in violations.iter().take(50) {
            output.push_str(&format!(
                "| {}<br><sub>{}</sub> | {} | {} | {} | +{:.2}% | +{:.2}% |\n",
                markdown_text(&violation.routine),
                markdown_text(&violation.file),
                violation.metric.name(),
                violation.baseline,
                violation.candidate,
                violation.delta_percent(),
                violation.threshold_percent,
            ));
        }
        if violations.len() > 50 {
            output.push_str(&format!(
                "\n{} additional violations omitted.\n",
                violations.len() - 50
            ));
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_threshold_rules() {
        assert_eq!(
            GateRule::parse("p99:+10.5%").unwrap(),
            GateRule {
                metric: Metric::P99,
                basis_points: 1050
            }
        );
        assert!(GateRule::parse("mean:+10%").is_err());
        assert!(GateRule::parse("p99:10").is_err());
        assert!(GateRule::parse("p99:-1%").is_err());
    }
}
