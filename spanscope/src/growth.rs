//! `analysis.sections["growth"]`: how the duration of single calls grows with the
//! input size that `#[trace(size = ...)]` or `size!` declares.
//!
//! The `ml` feature fits whole runs against root metrics and so needs many runs.
//! Here every call is a sample: one run over inputs of different sizes is enough.

use crate::profile::{self, AnalysisStatus};
use crate::stats::bucket_upper;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const MIN_CALLS: u64 = 8;
const MIN_SIZES: usize = 4;
/// Largest size over smallest: a narrow range fits every curve.
const MIN_RANGE: f64 = 8.0;
/// Largest typical relative error of a reported model.
const MAX_ERROR: f64 = 0.25;
/// A simpler model wins when its error is not much larger.
const SIMPLER: f64 = 1.25;
const MAX_INSIGHTS: usize = 5;
/// Calls faster than this at the largest size are not worth an insight.
const MIN_LARGEST_NS: f64 = 10_000.0;

/// Calls of one function, in buckets of nearly equal size.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sizes(BTreeMap<u64, Bucket>);

#[derive(Clone, Copy, Debug, Default)]
struct Bucket {
    calls: u64,
    size_sum: u128,
    total_ns: u128,
    /// Fastest call, which other work on the machine disturbs least.
    min_ns: u64,
}

impl Bucket {
    fn add(&mut self, other: &Self) {
        self.min_ns = if self.calls == 0 {
            other.min_ns
        } else {
            self.min_ns.min(other.min_ns)
        };
        self.calls += other.calls;
        self.size_sum += other.size_sum;
        self.total_ns += other.total_ns;
    }
}

impl Sizes {
    /// Adds a call that took `duration_ns` without the cost of tracing.
    pub(crate) fn observe(&mut self, size: u64, duration_ns: u64) {
        self.0.entry(bucket_upper(size)).or_default().add(&Bucket {
            calls: 1,
            size_sum: size.into(),
            total_ns: duration_ns.into(),
            min_ns: duration_ns,
        });
    }

    pub(crate) fn merge(&mut self, other: &Self) {
        for (upper, bucket) in &other.0 {
            self.0.entry(*upper).or_default().add(bucket);
        }
    }

    fn points(&self) -> Vec<Point> {
        let buckets = self.0.values();
        buckets
            .map(|bucket| Point {
                size: bucket.size_sum as f64 / bucket.calls as f64,
                mean_ns: bucket.total_ns as f64 / bucket.calls as f64,
                min_ns: bucket.min_ns,
                calls: bucket.calls,
            })
            .collect()
    }
}

struct Point {
    size: f64,
    mean_ns: f64,
    min_ns: u64,
    calls: u64,
}

struct Model {
    label: &'static str,
    basis: fn(f64) -> f64,
    superlinear: bool,
}

const MODELS: [Model; 6] = [
    Model {
        label: "O(1)",
        basis: |_| 0.0,
        superlinear: false,
    },
    Model {
        label: "O(log n)",
        basis: |n| n.max(1.0).ln(),
        superlinear: false,
    },
    Model {
        label: "O(n)",
        basis: |n| n,
        superlinear: false,
    },
    Model {
        label: "O(n log n)",
        basis: |n| n * n.max(1.0).ln(),
        superlinear: false,
    },
    Model {
        label: "O(n²)",
        basis: |n| n * n,
        superlinear: true,
    },
    Model {
        label: "O(n³)",
        basis: |n| n * n * n,
        superlinear: true,
    },
];

/// `duration = base + slope · f(size)`, with the relative error of a typical point.
#[derive(Clone, Copy)]
struct Fit {
    base: f64,
    slope: f64,
    error: f64,
}

/// Least squares on relative errors, so that small inputs count as much as large
/// ones. Neither term may be negative: no call takes less than nothing.
fn fit(points: &[Point], basis: fn(f64) -> f64) -> Fit {
    let samples = points
        .iter()
        .map(|point| (basis(point.size), point.mean_ns.max(1.0)))
        .collect::<Vec<_>>();
    // With weights 1/y², the sums below are those of the scaled system.
    let sum = |term: fn(f64, f64) -> f64| samples.iter().map(|&(f, y)| term(f, y)).sum::<f64>();
    let (s, sf, sff) = (
        sum(|_, y| 1.0 / (y * y)),
        sum(|f, y| f / (y * y)),
        sum(|f, y| f * f / (y * y)),
    );
    let (sy, sfy) = (sum(|_, y| 1.0 / y), sum(|f, y| f / y));
    let error = |base: f64, slope: f64| {
        let squares = samples.iter().map(|&(f, y)| {
            let relative = (base + slope * f) / y - 1.0;
            relative * relative
        });
        (squares.sum::<f64>() / samples.len() as f64).sqrt()
    };
    let determinant = s * sff - sf * sf;
    let both = (determinant > f64::EPSILON * s * sff).then(|| {
        (
            (sy * sff - sfy * sf) / determinant,
            (s * sfy - sf * sy) / determinant,
        )
    });
    let constant = (sy / s, 0.0);
    let proportional = (sff > 0.0).then(|| (0.0, sfy / sff));
    both.into_iter()
        .chain(proportional)
        .chain([constant])
        .filter(|(base, slope)| *base >= 0.0 && *slope >= 0.0)
        .map(|(base, slope)| Fit {
            base,
            slope,
            error: error(base, slope),
        })
        .min_by(|a, b| a.error.total_cmp(&b.error))
        .expect("a constant always fits somehow")
}

/// Adds the section and its insights, if any function declared sizes.
pub(crate) fn extend(
    analysis: &mut profile::Analysis,
    spans: &[profile::Span],
    sizes: &BTreeMap<u32, Sizes>,
) {
    if sizes.is_empty() {
        return;
    }
    let mut functions = Vec::new();
    let mut insights = Vec::new();
    for (&span, sizes) in sizes {
        let points = sizes.points();
        let calls = points.iter().map(|point| point.calls).sum::<u64>();
        let (first, last) = (&points[0], &points[points.len() - 1]);
        let enough = calls >= MIN_CALLS
            && points.len() >= MIN_SIZES
            && last.size >= first.size.max(1.0) * MIN_RANGE;
        let fits = MODELS
            .iter()
            .map(|model| (model, fit(&points, model.basis)))
            .collect::<Vec<_>>();
        let best = fits
            .iter()
            .map(|(_, fit)| fit.error)
            .fold(f64::INFINITY, f64::min);
        let chosen = fits
            .iter()
            .find(|(_, fit)| fit.error <= best * SIMPLER + 0.01)
            .filter(|(_, fit)| enough && fit.error <= MAX_ERROR);
        functions.push(json!({
            "span": span,
            "calls": calls,
            "enough_data": enough,
            "model": chosen.map(|(model, _)| model.label),
            "error": chosen.map(|(_, fit)| fit.error),
            "base_ns": chosen.map(|(_, fit)| fit.base),
            "slope_ns": chosen.map(|(_, fit)| fit.slope),
            "fits": fits
                .iter()
                .map(|(model, fit)| json!({ "model": model.label, "error": fit.error }))
                .collect::<Vec<_>>(),
            "points": points
                .iter()
                .map(|point| json!({
                    "size": point.size,
                    "mean_ns": point.mean_ns,
                    "min_ns": point.min_ns,
                    "calls": point.calls,
                }))
                .collect::<Vec<Value>>(),
        }));
        let Some((model, fit)) = chosen else { continue };
        if !model.superlinear || last.mean_ns < MIN_LARGEST_NS {
            continue;
        }
        let at = |size: f64| fit.base + fit.slope * (model.basis)(size);
        let doubled = at(last.size * 2.0) / at(last.size);
        insights.push((
            points
                .iter()
                .map(|point| point.mean_ns * point.calls as f64)
                .sum::<f64>(),
            profile::Insight {
                kind: "growth.superlinear".into(),
                severity: profile::Severity::Warning,
                title: format!(
                    "{} grows like {} with its input",
                    spans[span as usize].name, model.label
                ),
                explanation: format!(
                    "Over {calls} calls with sizes from {:.0} to {:.0}, the model is off by \
                     {:.0}% on a typical size. A call of the largest size took {:.3} ms on \
                     average; twice the size would take about {doubled:.1} times as long. \
                     The time includes callees, but not the cost of tracing them.",
                    first.size,
                    last.size,
                    fit.error * 100.0,
                    last.mean_ns / 1e6,
                ),
                evidence: profile::Evidence {
                    chains: Vec::new(),
                    roots: Vec::new(),
                    spans: vec![span],
                },
                data: json!({
                    "model": model.label,
                    "relative_error": fit.error,
                    "calls": calls,
                    "largest_size": last.size,
                    "largest_mean_ns": last.mean_ns,
                    "doubling_factor": doubled,
                }),
            },
        ));
    }
    insights.sort_by(|a, b| b.0.total_cmp(&a.0));
    let insights = insights.into_iter().take(MAX_INSIGHTS);
    analysis
        .insights
        .extend(insights.map(|(_, insight)| insight));
    analysis.sections.insert(
        "growth".into(),
        profile::AnalysisSection {
            status: AnalysisStatus::Complete,
            explanation: format!(
                "Mean duration of single calls against the size they declared, without the \
                 estimated cost of tracing. Models of the form a + b·f(n) minimize the relative \
                 error; the simplest one that comes close to the best is named when its typical \
                 error is at most {:.0}%, with at least {MIN_CALLS} calls and {MIN_SIZES} sizes \
                 that span a factor of {MIN_RANGE:.0}. Caches make large inputs slower per \
                 element, so check a curve between two models by hand.",
                MAX_ERROR * 100.0
            ),
            data: json!({ "algorithm": "relative-least-squares-v1", "functions": functions }),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chosen(duration: impl Fn(f64) -> f64, sizes: &[u64]) -> (Value, usize) {
        let mut observed = Sizes::default();
        for (index, &size) in sizes.iter().enumerate() {
            // Two percent of noise, alternating.
            let noise = if index % 2 == 0 { 1.02 } else { 0.98 };
            observed.observe(size, (duration(size as f64) * noise) as u64);
            observed.observe(size, (duration(size as f64) / noise) as u64);
        }
        let spans = [profile::Span {
            id: 0,
            name: "f".into(),
            file: "f.rs".into(),
            line: 1,
            tags: Vec::new(),
        }];
        let mut analysis = profile::Analysis {
            status: AnalysisStatus::Complete,
            insights: Vec::new(),
            sections: BTreeMap::new(),
        };
        extend(&mut analysis, &spans, &BTreeMap::from([(0, observed)]));
        let function = &analysis.sections["growth"].data["functions"][0];
        (function["model"].clone(), analysis.insights.len())
    }

    #[test]
    fn names_the_growth_of_known_curves() {
        let sizes = [10, 30, 100, 300, 1_000, 3_000, 10_000];
        for (expected, insights, curve) in [
            ("O(1)", 0, (|_| 5_000.0) as fn(f64) -> f64),
            ("O(log n)", 0, |n| 100.0 + 900.0 * n.ln()),
            ("O(n)", 0, |n| 400.0 + 7.0 * n),
            ("O(n log n)", 0, |n| 50.0 + 12.0 * n * n.ln()),
            ("O(n²)", 1, |n| 800.0 + 0.9 * n * n),
            ("O(n³)", 1, |n| 90.0 + 0.02 * n * n * n),
        ] {
            assert_eq!(chosen(curve, &sizes), (expected.into(), insights));
        }
    }

    #[test]
    fn says_nothing_without_a_wide_range_or_a_clear_curve() {
        let square = |n: f64| 100.0 * n * n;
        assert_eq!(chosen(square, &[100, 120, 140, 160, 180]).0, Value::Null);
        assert_eq!(chosen(square, &[1, 1_000]).0, Value::Null);
        // Large and small inputs take the same time, those in between do not.
        let bump = |n: f64| {
            if n > 20.0 && n < 2_000.0 {
                90_000.0
            } else {
                900.0
            }
        };
        assert_eq!(chosen(bump, &[10, 30, 100, 1_000, 5_000]).0, Value::Null);
    }

    #[test]
    fn merging_threads_keeps_every_call() {
        let (mut left, mut right) = (Sizes::default(), Sizes::default());
        left.observe(100, 10);
        right.observe(100, 30);
        right.observe(5, 7);
        left.merge(&right);
        let points = left.points();
        assert_eq!((points[0].calls, points[0].min_ns), (1, 7));
        assert_eq!(
            (points[1].calls, points[1].mean_ns, points[1].min_ns),
            (2, 20.0, 10)
        );
    }
}
