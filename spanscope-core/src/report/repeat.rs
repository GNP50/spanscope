//! Several recordings of each version: medians, ranges, and whether a difference is
//! larger than the noise.
//!
//! Two recordings of the same program always differ. One profile per side cannot tell
//! that apart from an improvement; the spread of several can.

use super::compare::{self, Metric, Routine};
use crate::profile::{Build, Profile};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};

/// With fewer recordings per side, even a clean separation happens by chance too often.
pub(super) const MIN_RECORDINGS: usize = 5;
/// Probability of calling two samples of the same program different. Low, because a
/// comparison tests every routine.
const SIGNIFICANCE: f64 = 0.01;
/// Beyond this many recordings the normal approximation is as good as the exact count.
const MAX_EXACT: usize = 40;

/// What is kept of one version's profiles.
pub(super) struct Side {
    wall_ns: Vec<u128>,
    routines: Vec<HashMap<String, Routine>>,
    runs: Vec<usize>,
    evicted: bool,
    /// Distinct builds, in order of appearance.
    builds: Vec<Build>,
    /// Distinct languages with their versions, in order of appearance.
    runtimes: Vec<String>,
}

impl Side {
    pub(super) fn new() -> Self {
        Self {
            wall_ns: Vec::new(),
            routines: Vec::new(),
            runs: Vec::new(),
            evicted: false,
            builds: Vec::new(),
            runtimes: Vec::new(),
        }
    }

    pub(super) fn add(&mut self, profile: &Profile) {
        self.wall_ns.push(compare::wall_ns(profile));
        self.routines.push(compare::aggregate(profile));
        self.runs.push(profile.roots.len());
        self.evicted |= profile.meta.capture.evicted_roots > 0;
        if let Some(runtime) = &profile.meta.runtime {
            let name = &crate::language::of(Some(runtime)).name;
            let runtime = format!("{name} {}", runtime.version);
            if !self.runtimes.contains(&runtime) {
                self.runtimes.push(runtime);
            }
        }
        if let Some(build) = &profile.meta.build {
            if !self.builds.contains(build) {
                self.builds.push(build.clone());
            }
        }
    }

    pub(super) fn recordings(&self) -> usize {
        self.wall_ns.len()
    }

    pub(super) fn evicted(&self) -> bool {
        self.evicted
    }

    /// Retained runs of each recording, `min-max` when they differ.
    pub(super) fn runs(&self) -> String {
        let least = self.runs.iter().min().copied().unwrap_or(0);
        let most = self.runs.iter().max().copied().unwrap_or(0);
        if least == most {
            least.to_string()
        } else {
            format!("{least}-{most}")
        }
    }

    /// Position of the recording that stands for all: the one with the median time.
    pub(super) fn typical(&self) -> usize {
        let mut order = (0..self.wall_ns.len()).collect::<Vec<_>>();
        order.sort_by_key(|&position| self.wall_ns[position]);
        order[(order.len() - 1) / 2]
    }

    pub(super) fn keys(&self) -> BTreeSet<&String> {
        self.routines.iter().flat_map(HashMap::keys).collect()
    }

    pub(super) fn routine(&self, key: &str) -> Option<&Routine> {
        self.routines.iter().find_map(|routines| routines.get(key))
    }

    /// One value per recording. A routine that a recording did not call counts as zero.
    pub(super) fn values(&self, key: &str, metric: Metric) -> Vec<u128> {
        if metric == Metric::Wall {
            return self.wall_ns.clone();
        }
        let recordings = self.routines.iter();
        recordings
            .map(|routines| routines.get(key).map_or(0, |at| at.value(metric)))
            .collect()
    }
}

/// The versions of the language, if there are several.
pub(super) fn runtime_differences<'a>(baseline: &'a Side, candidate: &'a Side) -> Vec<&'a String> {
    let mut runtimes = baseline.runtimes.iter().collect::<Vec<_>>();
    for runtime in &candidate.runtimes {
        if !runtimes.contains(&runtime) {
            runtimes.push(runtime);
        }
    }
    if runtimes.len() < 2 {
        runtimes.clear();
    }
    runtimes
}

/// Settings that differ between the versions, or within one of them.
pub(super) fn build_differences(baseline: &Side, candidate: &Side) -> Vec<String> {
    let builds = baseline.builds.iter().chain(&candidate.builds);
    let mut builds = builds.collect::<Vec<_>>();
    let Some(first) = (!builds.is_empty()).then(|| builds.remove(0)) else {
        return Vec::new();
    };
    let mut differences = Vec::new();
    for build in builds {
        for difference in first.differences(build) {
            if !differences.contains(&difference) {
                differences.push(difference);
            }
        }
    }
    differences
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Verdict {
    /// Not enough recordings to tell.
    Unknown,
    /// Two recordings of the same version differ as much.
    Noise,
    Lower,
    Higher,
}

impl Verdict {
    fn name(self) -> &'static str {
        match self {
            Verdict::Unknown => "unknown",
            Verdict::Noise => "noise",
            Verdict::Lower => "lower",
            Verdict::Higher => "higher",
        }
    }

    fn text(self) -> &'static str {
        match self {
            Verdict::Unknown => "too few recordings",
            Verdict::Noise => "within the noise",
            Verdict::Lower => "lower",
            Verdict::Higher => "higher",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Spread {
    pub(super) median: u128,
    min: u128,
    max: u128,
}

impl Spread {
    /// Of at least one value.
    pub(super) fn of(values: &[u128]) -> Self {
        let mut sorted = values.to_vec();
        sorted.sort_unstable();
        let middle = sorted.len() / 2;
        let median = if sorted.len() % 2 == 1 {
            sorted[middle]
        } else {
            (sorted[middle - 1] + sorted[middle]) / 2
        };
        Self {
            median,
            min: sorted[0],
            max: sorted[sorted.len() - 1],
        }
    }

    fn json(self) -> Value {
        // Exact in JavaScript up to 104 days.
        json!([self.median as u64, self.min as u64, self.max as u64])
    }

    fn milliseconds(self) -> String {
        let ms = |ns: u128| format!("{:.3}", ns as f64 / 1e6);
        format!("{} ({}-{})", ms(self.median), ms(self.min), ms(self.max))
    }
}

/// Mann-Whitney test: it only compares ranks, so one slow outlier cannot decide.
pub(super) fn verdict(baseline: &[u128], candidate: &[u128]) -> Verdict {
    if baseline.len() < MIN_RECORDINGS || candidate.len() < MIN_RECORDINGS {
        return Verdict::Unknown;
    }
    let mut all = baseline
        .iter()
        .chain(candidate)
        .copied()
        .collect::<Vec<_>>();
    all.sort_unstable();
    // Twice the rank, so that ties, which share the mean of their ranks, stay whole.
    let rank = |value: u128| {
        let below = all.partition_point(|&other| other < value);
        let up_to = all.partition_point(|&other| other <= value);
        below + up_to + 1
    };
    let ranks = all.iter().map(|&value| rank(value)).collect::<Vec<_>>();
    let sum = candidate.iter().map(|&value| rank(value)).sum::<usize>();
    let expected = candidate.len() * (all.len() + 1);
    let chance = if all.len() <= MAX_EXACT {
        exact(&ranks, candidate.len(), sum.abs_diff(expected), expected)
    } else {
        approximate(&ranks, candidate.len(), sum.abs_diff(expected))
    };
    if chance > SIGNIFICANCE {
        Verdict::Noise
    } else if sum < expected {
        Verdict::Lower
    } else {
        Verdict::Higher
    }
}

/// Share of all ways to pick `size` ranks whose sum is at least `distance` from the
/// expected one.
fn exact(ranks: &[usize], size: usize, distance: usize, expected: usize) -> f64 {
    let most = ranks.iter().sum::<usize>();
    // ways[n][s]: how many choices of n ranks add up to s.
    let mut ways = vec![vec![0.0_f64; most + 1]; size + 1];
    ways[0][0] = 1.0;
    for &rank in ranks {
        for chosen in (1..=size).rev() {
            let (fewer, more) = ways.split_at_mut(chosen);
            let from = &fewer[chosen - 1];
            for sum in rank..=most {
                more[0][sum] += from[sum - rank];
            }
        }
    }
    let total = ways[size].iter().sum::<f64>();
    let sums = ways[size].iter().enumerate();
    let extreme = sums.filter(|(sum, _)| sum.abs_diff(expected) >= distance);
    extreme.map(|(_, count)| count).sum::<f64>() / total
}

fn approximate(ranks: &[usize], size: usize, distance: usize) -> f64 {
    let count = ranks.len() as f64;
    let mean = count + 1.0;
    let squares = ranks.iter().map(|&rank| (rank as f64 - mean).powi(2));
    let variance = squares.sum::<f64>() / count;
    let size = size as f64;
    let deviation = (size * (count - size) / (count - 1.0) * variance).sqrt();
    if deviation == 0.0 {
        return 1.0;
    }
    let z = distance as f64 / deviation;
    // Upper bound of the normal tail, within 1% of it at the significance used here.
    let tail = (-z * z / 2.0).exp() / (z * (2.0 * std::f64::consts::PI).sqrt());
    (2.0 * tail).min(1.0)
}

struct Change<'a> {
    key: &'a str,
    routine: &'a Routine,
    before: Spread,
    after: Spread,
    verdict: Verdict,
}

/// Self time of every routine, the largest change first.
fn changes<'a>(baseline: &'a Side, candidate: &'a Side) -> Vec<Change<'a>> {
    let mut keys = baseline.keys();
    keys.extend(candidate.keys());
    let mut changes = Vec::with_capacity(keys.len());
    for key in keys {
        let Some(routine) = candidate.routine(key).or_else(|| baseline.routine(key)) else {
            continue;
        };
        let before = baseline.values(key, Metric::SelfTime);
        let after = candidate.values(key, Metric::SelfTime);
        changes.push(Change {
            key,
            routine,
            before: Spread::of(&before),
            after: Spread::of(&after),
            verdict: verdict(&before, &after),
        });
    }
    changes.sort_by_key(|change| {
        let size = change.before.median.abs_diff(change.after.median);
        (std::cmp::Reverse(size), change.key)
    });
    changes
}

/// For the report: `[median, min, max]` in nanoseconds of each side.
pub(super) fn report(baseline: &Side, candidate: &Side) -> Value {
    json!({
        "baseline": baseline.recordings(),
        "candidate": candidate.recordings(),
        "min_recordings": MIN_RECORDINGS,
        "wall": {
            "baseline": Spread::of(&baseline.wall_ns).json(),
            "candidate": Spread::of(&candidate.wall_ns).json(),
            "verdict": verdict(&baseline.wall_ns, &candidate.wall_ns).name(),
        },
        "routines": changes(baseline, candidate)
            .iter()
            .map(|change| json!({
                "name": change.routine.name,
                "file": change.routine.file,
                "baseline": change.before.json(),
                "candidate": change.after.json(),
                "verdict": change.verdict.name(),
            }))
            .collect::<Vec<_>>(),
    })
}

fn delta(before: Spread, after: Spread) -> String {
    if before.median == 0 {
        return if after.median == 0 { "0.0%" } else { "new" }.into();
    }
    let ratio = after.median as f64 / before.median as f64;
    format!("{:+.1}%", ratio * 100.0 - 100.0)
}

pub(super) fn markdown(baseline: &Side, candidate: &Side) -> String {
    const ROWS: usize = 20;
    let mut output = format!(
        "## Repeated recordings\n\n{} of the baseline and {} of the candidate. Milliseconds: \
         median (lowest-highest).\n\n\
         | Time | Baseline | Candidate | Medians | Difference |\n\
         | --- | ---: | ---: | ---: | --- |\n",
        baseline.recordings(),
        candidate.recordings(),
    );
    let mut row = |name: &str, before: Spread, after: Spread, verdict: Verdict| {
        output.push_str(&format!(
            "| {name} | {} | {} | {} | {} |\n",
            before.milliseconds(),
            after.milliseconds(),
            delta(before, after),
            verdict.text(),
        ));
    };
    row(
        "**Elapsed, all runs**",
        Spread::of(&baseline.wall_ns),
        Spread::of(&candidate.wall_ns),
        verdict(&baseline.wall_ns, &candidate.wall_ns),
    );
    let changes = changes(baseline, candidate);
    for change in changes.iter().take(ROWS) {
        let name = format!("{}, self", compare::markdown_text(&change.routine.name));
        row(&name, change.before, change.after, change.verdict);
    }
    if changes.len() > ROWS {
        output.push_str(&format!(
            "\n{} smaller changes omitted.\n",
            changes.len() - ROWS
        ));
    }
    output.push_str(&format!(
        "\n\"Within the noise\" means that equal programs would differ this much in more than 1 of \
         100 comparisons. It takes at least {MIN_RECORDINGS} recordings of each version, best \
         taken in turns.\n"
    ));
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separated_samples_differ_and_mixed_ones_do_not() {
        let slow = [100, 104, 101, 108, 103];
        let fast = [90, 92, 99, 91, 95];
        assert_eq!(verdict(&slow, &fast), Verdict::Lower);
        assert_eq!(verdict(&fast, &slow), Verdict::Higher);
        assert_eq!(verdict(&slow, &[90, 92, 102, 91, 107]), Verdict::Noise);
        assert_eq!(verdict(&slow, &slow), Verdict::Noise);
        assert_eq!(verdict(&[7; 9], &[7; 9]), Verdict::Noise);
        assert_eq!(verdict(&slow[..4], &fast), Verdict::Unknown);
    }

    #[test]
    fn one_outlier_does_not_decide() {
        let calm = [100, 101, 102, 103, 104, 105, 106];
        let spiked = [100, 101, 102, 103, 104, 105, 900];
        assert_eq!(verdict(&calm, &spiked), Verdict::Noise);
        assert_eq!(Spread::of(&spiked).median, 103);
    }

    #[test]
    fn the_exact_count_matches_known_probabilities() {
        // Five against five, fully separated: 2 of the 252 choices.
        let ranks = (1..=10).map(|rank| 2 * rank).collect::<Vec<_>>();
        let chance = exact(&ranks, 5, 25, 55);
        assert!((chance - 2.0 / 252.0).abs() < 1e-12, "{chance}");
        assert!((exact(&ranks, 5, 0, 55) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn both_methods_agree_near_the_threshold() {
        let ranks = (1..=40).map(|rank| 2 * rank).collect::<Vec<_>>();
        // U = 105 of 400, where tables put the two-sided 1% limit for 20 against 20.
        let distance = 2 * (200 - 105);
        let (exact, near) = (
            exact(&ranks, 20, distance, 20 * 41),
            approximate(&ranks, 20, distance),
        );
        assert!((0.007..0.0101).contains(&exact), "{exact}");
        assert!((near - exact).abs() < 0.003, "{near} against {exact}");
    }
}
