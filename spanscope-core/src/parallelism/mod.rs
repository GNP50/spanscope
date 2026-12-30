//! `analysis.sections["parallelism"]`: which sibling calls showed no data
//! conflict, and how much time running them together could save at most.
//!
//! Everything rests on what `#[trace(flow)]` functions declare. The result is a
//! list of places to look at, never a statement that they are safe to change.

mod run;
mod schedule;
mod set;

use crate::language;
use crate::profile::{self, AnalysisStatus, DataDependencyKind, EvidenceStatus};
use crate::runtime::RootSnapshot;
use crate::stats::Stats;
use run::{Datum, Family, Relation, Run, Schedule};
use serde_json::{json, Value};
use set::Set;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

/// Core counts simulated for each root.
const CORES: [usize; 4] = [2, 4, 8, 16];
const MAX_ROOTS: usize = 200;
const MAX_PAIRS: usize = 500;
const MAX_GROUPS: usize = 100;
const MAX_DATA: usize = 8;
const MAX_INSIGHTS: usize = 10;
/// Thresholds for the `parallel.candidate` insight.
const MIN_CASES: u64 = 10;
const MIN_SHARE: f64 = 0.05;
/// Largest share of doubtful cases that still counts as probably independent.
const MAX_DOUBT: f64 = 0.05;

/// What no declaration shows, whatever the language.
const UNSEEN: [&str; 3] = [
    "I/O",
    "code without a flow declaration",
    "locks, allocator, and cache contention",
];

fn explanation() -> String {
    let language = language::current();
    format!(
        "Dependencies come from the data that {} functions declare. The profile cannot see {}, \
         I/O, or code without a declaration, including the caller's own lines between two \
         calls, so a pair without an observed conflict may still depend on each other. Times \
         are upper bounds on the gain: they ignore the cost of {}.",
        language.flow,
        language.hidden.join(", "),
        language.contention,
    )
}

/// Two functions called by the same caller; the lower span ID comes first.
type PairKey = (u32, u32, u32);

#[derive(Default)]
struct Pair {
    /// Observed pairs of calls where one returned before the other started.
    cases: u64,
    /// Cases where the later call needed the earlier one, also through others.
    conflicts: u64,
    /// Cases where a weak, approximate, or ambiguous dependency may exist.
    uncertain: u64,
    /// How the first of the conflicts came about.
    through: Option<Through>,
    /// Cases where a call did not declare or identify all its data.
    incomplete: u64,
    /// Cases whose later call read data of unknown origin.
    untraced: u64,
    /// Cases in a root whose evidence proves nothing.
    unproven: u64,
    overlap_ns: u64,
    data: BTreeMap<Datum, (u64, String)>,
    shared: BTreeMap<Datum, (u64, String)>,
}

impl Pair {
    fn class(&self) -> &'static str {
        if self.conflicts > 0 {
            "conflict"
        } else if self.independent() {
            "independent_observed"
        } else if self.probable() {
            "likely_independent"
        } else {
            "unknown"
        }
    }

    /// Cases that prove nothing. One case can be doubtful for several reasons.
    fn doubtful(&self) -> u64 {
        (self.uncertain + self.incomplete + self.unproven).min(self.cases)
    }

    /// No conflict in many cases, and only a few of them in doubt.
    fn probable(&self) -> bool {
        self.conflicts == 0
            && self.cases >= MIN_CASES
            && self.doubtful() as f64 <= self.cases as f64 * MAX_DOUBT
    }

    fn accepted(&self, trust: Trust) -> bool {
        match trust {
            Trust::Proven => self.independent(),
            Trust::Probable => self.independent() || self.probable(),
        }
    }

    fn independent(&self) -> bool {
        self.conflicts + self.uncertain + self.incomplete + self.unproven == 0
    }
}

/// Which pairs a group may contain.
#[derive(Clone, Copy, PartialEq)]
enum Trust {
    /// Every case had complete evidence.
    Proven,
    /// A few cases may have been in doubt.
    Probable,
}

/// Calls that led from one call to another by their data.
struct Through {
    /// Functions in between; empty for a direct dependency.
    spans: Vec<u32>,
    /// Data that the last of them left for the later call.
    data: BTreeMap<Datum, String>,
}

impl Through {
    /// `needs` holds what every call up to `to` certainly needs, `to` excluded.
    fn of(
        from: usize,
        to: usize,
        sources: &[Vec<(usize, &Relation)>],
        needs: &[(Set, Set)],
        span_of: impl Fn(usize) -> u32,
    ) -> Self {
        let mut through = Self {
            spans: Vec::new(),
            data: BTreeMap::new(),
        };
        let mut current = to;
        while current != from {
            let proven = sources[current]
                .iter()
                .filter(|(_, relation)| !relation.conflicts.is_empty());
            let next = proven
                .filter(|(source, _)| *source == from || needs[*source].0.contains(from))
                .min_by_key(|(source, _)| (*source != from, *source));
            let Some(&(source, relation)) = next else {
                break;
            };
            if current == to {
                through.data.clone_from(&relation.conflicts);
            }
            if source != from {
                through.spans.push(span_of(source));
            }
            current = source;
        }
        through.spans.reverse();
        through
    }
}

/// Calls of one caller that ran one after the other, for the savings.
struct Sequence {
    root: usize,
    calls: Vec<Step>,
}

struct Step {
    span: u32,
    active_ns: u64,
    length_ns: u64,
    asynchronous: bool,
}

struct RootTimes {
    uid: String,
    duration_ns: u64,
    flow: EvidenceStatus,
    schedule: Option<Schedule>,
}

#[derive(Default)]
struct Observations {
    pairs: BTreeMap<PairKey, Pair>,
    /// By chain of the caller.
    sequences: BTreeMap<u32, Vec<Sequence>>,
    roots: Vec<RootTimes>,
    released: u64,
    /// Callers already counted: nested roots observe the same calls.
    seen: HashSet<u64>,
}

struct Group {
    parent: u32,
    members: Vec<u32>,
    cases: u64,
    conflicts: u64,
    untraced: u64,
    /// Doubtful cases, and all cases, of the pairs that had any.
    doubtful: (u64, u64),
    occurrences: u64,
    saved_ns: u64,
    saved_by_cores: [u64; CORES.len()],
    /// Share of the time of the roots where the caller ran.
    share: f64,
    /// Whether that time includes waiting, because a member is asynchronous.
    waits: bool,
    roots: Vec<usize>,
}

/// Adds the section and its insights.
pub(crate) fn extend<'a>(
    analysis: &mut profile::Analysis,
    spans: &[profile::Span],
    chains: &[(Vec<u32>, Stats)],
    roots: impl Iterator<Item = &'a RootSnapshot>,
    resolve: impl Fn(&[u32]) -> Option<u32>,
) {
    let observations = Observations::collect(roots, resolve, chains);
    let groups = observations.groups();
    let report = Report {
        observations: &observations,
        spans,
        chains,
    };
    if observations.roots.is_empty() {
        analysis.sections.insert(
            "parallelism".into(),
            profile::AnalysisSection {
                status: AnalysisStatus::InsufficientData,
                explanation: format!(
                    "No retained root ran a function with {}.",
                    language::current().flow
                ),
                data: report.data(&groups),
            },
        );
        return;
    }
    let candidates = groups.iter().filter(|group| group.is_candidate());
    analysis.insights.extend(
        candidates
            .take(MAX_INSIGHTS)
            .map(|group| report.insight(group)),
    );
    analysis.sections.insert(
        "parallelism".into(),
        profile::AnalysisSection {
            status: AnalysisStatus::Complete,
            explanation: explanation(),
            data: report.data(&groups),
        },
    );
}

impl Observations {
    fn collect<'a>(
        roots: impl Iterator<Item = &'a RootSnapshot>,
        resolve: impl Fn(&[u32]) -> Option<u32>,
        chains: &[(Vec<u32>, Stats)],
    ) -> Self {
        let mut observations = Self::default();
        let mut resolved = HashMap::<*const u32, Option<u32>>::new();
        let mut chain_of = |path: &Arc<[u32]>| {
            *resolved
                .entry(path.as_ptr())
                .or_insert_with(|| resolve(path))
        };
        // Where an inner root also saw a caller, prefer the more complete view.
        let mut unproven = Vec::new();
        for root in roots {
            if root.invocations.is_empty() && root.evidence_truncated {
                observations.released += 1;
                continue;
            }
            let Some(run) = Run::of(root) else { continue };
            if run.proven {
                observations.add(root, run, &mut chain_of, chains);
            } else {
                unproven.push((root, run));
            }
        }
        for (root, run) in unproven {
            observations.add(root, run, &mut chain_of, chains);
        }
        observations
    }

    fn add(
        &mut self,
        root: &RootSnapshot,
        run: Run,
        chain_of: &mut impl FnMut(&Arc<[u32]>) -> Option<u32>,
        chains: &[(Vec<u32>, Stats)],
    ) {
        let position = self.roots.len();
        for (&caller, family) in &run.families {
            let caller = &root.invocations[caller];
            let Some(parent) = chain_of(&caller.path) else {
                continue;
            };
            if !self.seen.insert(caller.id) {
                continue;
            }
            let span_of =
                |invocation: usize, chain_of: &mut dyn FnMut(&Arc<[u32]>) -> Option<u32>| {
                    let chain = chain_of(&root.invocations[invocation].path)?;
                    chains[chain as usize].0.last().copied()
                };
            let spans = family
                .children
                .iter()
                .map(|child| Some((child.invocation, span_of(child.invocation, chain_of)?)))
                .collect::<Option<HashMap<_, _>>>();
            let Some(spans) = spans else { continue };
            self.count(parent, family, &spans, run.proven);
            self.data(parent, family, &spans, &run);
            let ordered = family
                .children
                .windows(2)
                .all(|pair| pair[0].end_ns <= pair[1].start_ns);
            if ordered && run.schedule.is_some() {
                let calls = family.children.iter();
                self.sequences.entry(parent).or_default().push(Sequence {
                    root: position,
                    calls: calls
                        .map(|child| Step {
                            span: spans[&child.invocation],
                            active_ns: child.active_ns,
                            length_ns: child.length_ns,
                            asynchronous: child.asynchronous,
                        })
                        .collect(),
                });
            }
        }
        self.roots.push(RootTimes {
            uid: root.uid.clone(),
            duration_ns: root.duration_ns,
            flow: run.graph.status,
            schedule: run.schedule,
        });
    }

    /// Counts the cases of every pair without listing them one by one. A call
    /// also depends on whatever the calls that it depends on needed.
    fn count(&mut self, parent: u32, family: &Family, spans: &HashMap<usize, u32>, proven: bool) {
        let children = &family.children;
        let mut by_span = BTreeMap::<u32, Set>::new();
        let mut complete = Set::new(children.len());
        for (position, child) in children.iter().enumerate() {
            by_span
                .entry(spans[&child.invocation])
                .or_insert_with(|| Set::new(children.len()))
                .insert(position);
            if child.complete {
                complete.insert(position);
            }
        }
        let mut by_end = (0..children.len()).collect::<Vec<_>>();
        by_end.sort_by_key(|&position| children[position].end_ns);
        let mut by_end = by_end.into_iter().peekable();
        let mut finished = Set::new(children.len());
        // What each call needs: for certain, and perhaps.
        let mut needs = Vec::<(Set, Set)>::with_capacity(children.len());
        let mut sources = vec![Vec::new(); children.len()];
        for (&(from, to), relation) in &family.relations {
            sources[to].push((from, relation));
        }
        for (position, child) in children.iter().enumerate() {
            while let Some(earlier) =
                by_end.next_if(|&earlier| children[earlier].end_ns <= child.start_ns)
            {
                finished.insert(earlier);
            }
            let mut certain = Set::new(children.len());
            let mut possible = Set::new(children.len());
            for &(from, relation) in &sources[position] {
                possible.insert(from);
                possible.extend(&needs[from].1);
                if !relation.conflicts.is_empty() {
                    certain.insert(from);
                    certain.extend(&needs[from].0);
                }
            }
            if let Some(origins) = family.origins.get(&position) {
                for from in origins.iter().filter(|&from| from < position) {
                    possible.insert(from);
                    possible.extend(&needs[from].1);
                }
            }
            let span = spans[&child.invocation];
            for (&earlier, calls) in &by_span {
                let cases = finished.common(calls, None);
                if cases == 0 {
                    continue;
                }
                let key = (parent, earlier.min(span), earlier.max(span));
                let pair = self.pairs.entry(key).or_default();
                let conflicts = finished.common(calls, Some(&certain));
                pair.cases += cases;
                pair.conflicts += conflicts;
                pair.uncertain += finished.common(calls, Some(&possible)) - conflicts;
                pair.untraced += if child.untraced { cases } else { 0 };
                pair.unproven += if proven { 0 } else { cases };
                pair.incomplete += if child.complete {
                    cases - finished.common(calls, Some(&complete))
                } else {
                    cases
                };
                if conflicts > 0 && pair.through.is_none() {
                    let from = certain.first_common(calls).unwrap_or(position);
                    pair.through = Some(Through::of(from, position, &sources, &needs, |call| {
                        spans[&children[call].invocation]
                    }));
                }
            }
            needs.push((certain, possible));
        }
        self.overlap(parent, family, spans);
    }

    /// Adds the time that the calls of each pair could share at most.
    fn overlap(&mut self, parent: u32, family: &Family, spans: &HashMap<usize, u32>) {
        let mut times = BTreeMap::<u32, (u64, u64)>::new();
        for child in &family.children {
            let (total, longest) = times.entry(spans[&child.invocation]).or_default();
            *total += child.length_ns;
            *longest = (*longest).max(child.length_ns);
        }
        for (&a, &(total_a, longest)) in &times {
            for (&b, &(total_b, _)) in times.range(a..) {
                if let Some(pair) = self.pairs.get_mut(&(parent, a, b)) {
                    pair.overlap_ns += if a == b {
                        total_a - longest
                    } else {
                        total_a.min(total_b)
                    };
                }
            }
        }
    }

    /// Adds the data that ordered the calls of each pair, or that both read.
    fn data(&mut self, parent: u32, family: &Family, spans: &HashMap<usize, u32>, run: &Run) {
        let span_at = |position: usize| spans[&family.children[position].invocation];
        for (&(from, to), relation) in &family.relations {
            let (a, b) = (span_at(from), span_at(to));
            // Calls that overlapped were not counted as a pair.
            if let Some(pair) = self.pairs.get_mut(&(parent, a.min(b), a.max(b))) {
                for (datum, example) in &relation.conflicts {
                    let entry = pair
                        .data
                        .entry(datum.clone())
                        .or_insert_with(|| (0, example.clone()));
                    entry.0 += 1;
                }
            }
        }
        let mut readers = BTreeMap::<usize, BTreeMap<u32, &'static str>>::new();
        for (invocation, reads) in &family.reads {
            for &(value, name) in reads {
                let spans = spans.get(invocation).map(|span| (*span, name));
                readers.entry(value).or_default().extend(spans);
            }
        }
        for (value, readers) in readers {
            let value = &run.graph.values[value];
            for (&a, &name) in &readers {
                for &b in readers.range(a..).skip(1).map(|(b, _)| b) {
                    if let Some(pair) = self.pairs.get_mut(&(parent, a, b)) {
                        let datum = Datum {
                            kind: None,
                            name,
                            type_name: value.type_name,
                        };
                        let entry = pair
                            .shared
                            .entry(datum)
                            .or_insert_with(|| (0, value.label()));
                        entry.0 += 1;
                    }
                }
            }
        }
    }

    fn pair(&self, parent: u32, a: u32, b: u32) -> Option<&Pair> {
        self.pairs.get(&(parent, a.min(b), a.max(b)))
    }

    /// Sets of functions under one caller without a conflict between any two,
    /// built greedily from the longest running ones. Largest saving first.
    ///
    /// Groups that rest on a few doubtful cases are listed only where they would
    /// save more than the proven groups inside them.
    fn groups(&self) -> Vec<Group> {
        let mut groups = self.groups_with(Trust::Proven);
        let mut probable = self.groups_with(Trust::Probable);
        probable.retain(|group| {
            let inside = |other: &&Group| {
                let mut members = other.members.iter();
                other.parent == group.parent && members.all(|span| group.members.contains(span))
            };
            let proven_ns = groups
                .iter()
                .filter(inside)
                .map(|group| group.saved_ns)
                .max();
            group.doubtful.0 > 0 && group.saved_ns > proven_ns.unwrap_or(0)
        });
        groups.append(&mut probable);
        groups.sort_by(|a, b| {
            let key = |group: &Group| (std::cmp::Reverse(group.saved_ns), group.parent);
            key(a).cmp(&key(b)).then_with(|| a.members.cmp(&b.members))
        });
        groups
    }

    fn groups_with(&self, trust: Trust) -> Vec<Group> {
        let mut groups = Vec::new();
        for (&parent, sequences) in &self.sequences {
            let mut totals = BTreeMap::<u32, u64>::new();
            for step in sequences.iter().flat_map(|sequence| &sequence.calls) {
                *totals.entry(step.span).or_default() += step.length_ns;
            }
            let mut remaining = totals.into_iter().collect::<Vec<_>>();
            remaining.sort_by_key(|&(span, total)| (std::cmp::Reverse(total), span));
            while !remaining.is_empty() {
                let mut members = Vec::<u32>::new();
                remaining.retain(|&(span, _)| {
                    let joins = members.iter().all(|&member| {
                        self.pair(parent, member, span)
                            .is_some_and(|pair| pair.accepted(trust))
                    });
                    if joins {
                        members.push(span);
                    }
                    !joins
                });
                groups.extend(self.group(parent, members, sequences, trust));
            }
        }
        groups
    }

    fn repeats_independently(&self, parent: u32, span: u32, trust: Trust) -> bool {
        self.pair(parent, span, span)
            .is_some_and(|pair| pair.accepted(trust))
    }

    fn group(
        &self,
        parent: u32,
        mut members: Vec<u32>,
        sequences: &[Sequence],
        trust: Trust,
    ) -> Option<Group> {
        members.sort_unstable();
        let mut cases = u64::MAX;
        let mut conflicts = 0;
        let mut untraced = 0;
        let mut doubtful = (0, 0);
        for (index, &a) in members.iter().enumerate() {
            for &b in &members[index..] {
                let Some(pair) = self.pair(parent, a, b) else {
                    continue;
                };
                conflicts += pair.conflicts;
                if pair.accepted(trust) {
                    cases = cases.min(pair.cases);
                    untraced += pair.untraced;
                    if !pair.independent() {
                        doubtful.0 += pair.doubtful();
                        doubtful.1 += pair.cases;
                    }
                }
            }
        }
        if cases == u64::MAX {
            return None;
        }
        let mut group = Group {
            parent,
            cases,
            conflicts,
            untraced,
            doubtful,
            occurrences: 0,
            saved_ns: 0,
            saved_by_cores: [0; CORES.len()],
            share: 0.0,
            waits: false,
            roots: Vec::new(),
            members,
        };
        for sequence in sequences {
            // Any other call in between may need what came before it.
            let is_member = |span: &u32| group.members.binary_search(span).is_ok();
            let windows = sequence
                .calls
                .split(|step| !is_member(&step.span))
                .map(|window| {
                    // Waiting takes no processor, however many calls do it at once.
                    let waits = window.iter().all(|step| step.asynchronous);
                    (self.jobs(parent, window, trust), waits)
                })
                .filter(|(jobs, _)| jobs.len() > 1)
                .collect::<Vec<_>>();
            if windows.is_empty() {
                continue;
            }
            group.occurrences += 1;
            group.roots.push(sequence.root);
            for (mut jobs, waits) in windows {
                let total = jobs.iter().sum::<u64>();
                let longest = jobs.iter().max().copied().unwrap_or(0);
                group.saved_ns += total - longest;
                for (saved, cores) in group.saved_by_cores.iter_mut().zip(CORES) {
                    *saved += total
                        - if waits {
                            longest
                        } else {
                            schedule::makespan(&mut jobs, cores)
                        };
                }
            }
        }
        group.roots.dedup();
        if group.saved_ns == 0 {
            return None;
        }
        // Runs of the caller without such a window count too.
        let waits = sequences
            .iter()
            .flat_map(|sequence| &sequence.calls)
            .any(|step| step.asynchronous && group.members.contains(&step.span));
        let work_ns = sequences
            .iter()
            .map(|sequence| sequence.root)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|root| Some((root, self.roots[root].schedule.as_ref()?)))
            .map(|(root, schedule)| {
                if waits {
                    schedule.work_ns.max(self.roots[root].duration_ns)
                } else {
                    schedule.work_ns
                }
            })
            .sum::<u64>();
        group.waits = waits;
        group.share = group.saved_ns as f64 / work_ns.max(1) as f64;
        Some(group)
    }

    /// Durations that could overlap: one for each call, or one for all calls of
    /// a function whose own repetitions are not known to be independent.
    fn jobs(&self, parent: u32, window: &[Step], trust: Trust) -> Vec<u64> {
        let mut jobs = Vec::new();
        let mut ordered = BTreeMap::<u32, u64>::new();
        for step in window {
            if self.repeats_independently(parent, step.span, trust) {
                jobs.push(step.length_ns);
            } else {
                *ordered.entry(step.span).or_default() += step.length_ns;
            }
        }
        jobs.extend(ordered.into_values());
        jobs
    }
}

impl Group {
    fn is_candidate(&self) -> bool {
        self.cases >= MIN_CASES && self.share > MIN_SHARE
    }

    fn is_proven(&self) -> bool {
        self.doubtful.0 == 0
    }
}

fn millis(nanoseconds: u64) -> f64 {
    nanoseconds as f64 / 1e6
}

/// Turns the observations into profile records.
struct Report<'a> {
    observations: &'a Observations,
    spans: &'a [profile::Span],
    chains: &'a [(Vec<u32>, Stats)],
}

impl Report<'_> {
    fn name(&self, span: u32) -> &str {
        &self.spans[span as usize].name
    }

    fn parent_span(&self, chain: u32) -> u32 {
        self.chains[chain as usize].0.last().copied().unwrap_or(0)
    }

    fn data(&self, groups: &[Group]) -> Value {
        let observations = self.observations;
        let mut pairs = observations.pairs.iter().collect::<Vec<_>>();
        pairs.sort_by_key(|(key, pair)| (std::cmp::Reverse(pair.overlap_ns), **key));
        let mut roots = observations
            .roots
            .iter()
            .filter_map(|root| Some((root, root.schedule.as_ref()?)))
            .collect::<Vec<_>>();
        let analysed = roots.len();
        // The longest runs first, in a stable order.
        roots.sort_by(|(a, x), (b, y)| (y.work_ns, &a.uid).cmp(&(x.work_ns, &b.uid)));
        let truncated = observations
            .roots
            .iter()
            .filter(|root| root.flow == EvidenceStatus::Truncated);
        let hidden = language::current().hidden.iter().map(String::as_str);
        json!({
            "algorithm": "declared-data-flow-v1",
            "upper_bound": true,
            "blind_spots": hidden.chain(UNSEEN).collect::<Vec<_>>(),
            "cores": CORES,
            "runs": {
                "with_flow": observations.roots.len(),
                "analysed": analysed,
                "truncated": truncated.count(),
                "released": observations.released,
            },
            "roots": roots
                .iter()
                .take(MAX_ROOTS)
                .map(|(root, schedule)| root_times(root, schedule))
                .collect::<Vec<_>>(),
            "roots_omitted": analysed.saturating_sub(MAX_ROOTS),
            "groups": groups
                .iter()
                .take(MAX_GROUPS)
                .map(|group| self.group(group))
                .collect::<Vec<_>>(),
            "groups_omitted": groups.len().saturating_sub(MAX_GROUPS),
            "pairs": pairs
                .iter()
                .take(MAX_PAIRS)
                .map(|(key, pair)| self.pair(**key, pair))
                .collect::<Vec<_>>(),
            "pairs_omitted": pairs.len().saturating_sub(MAX_PAIRS),
        })
    }

    fn pair(&self, (parent, first, second): PairKey, pair: &Pair) -> Value {
        // Without a direct dependency, show the last link of an indirect one.
        let indirect = pair.through.as_ref().filter(|_| pair.data.is_empty());
        let last = indirect.map(|through| {
            let data = through.data.iter();
            data.map(|(datum, example)| (datum.clone(), (1, example.clone())))
                .collect()
        });
        json!({
            "parent_chain": parent,
            "first": first,
            "second": second,
            "class": pair.class(),
            "cases": pair.cases,
            "conflicting_cases": pair.conflicts,
            "uncertain_cases": pair.uncertain,
            "incomplete_cases": pair.incomplete,
            "unproven_cases": pair.unproven,
            "untraced_cases": pair.untraced,
            "overlap_ns": pair.overlap_ns,
            "conflicts": data(last.as_ref().unwrap_or(&pair.data)),
            "through": indirect.map_or(&[][..], |through| &through.spans),
            "shared_data": data(&pair.shared),
        })
    }

    fn members(&self, group: &Group) -> Vec<Value> {
        let observations = self.observations;
        let sequences = &observations.sequences[&group.parent];
        let members = group.members.iter();
        members
            .map(|&member| {
                let calls = sequences
                    .iter()
                    .flat_map(|sequence| &sequence.calls)
                    .filter(|step| step.span == member);
                let (count, active_ns) = calls.fold((0_u64, 0_u64), |(count, total), step| {
                    (count + 1, total + step.active_ns)
                });
                let repeats = match observations.pair(group.parent, member, member) {
                    None => "single",
                    Some(pair) if pair.independent() => "independent_observed",
                    Some(pair) if !group.is_proven() && pair.probable() => "likely_independent",
                    Some(_) => "ordered",
                };
                let span = &self.spans[member as usize];
                json!({
                    "span": member,
                    "name": span.name,
                    "file": span.file,
                    "line": span.line,
                    "calls": count,
                    "active_ns": active_ns,
                    "repeats": repeats,
                })
            })
            .collect()
    }

    fn group(&self, group: &Group) -> Value {
        let observations = self.observations;
        let mut shared = BTreeMap::<Datum, (u64, String)>::new();
        for (index, &a) in group.members.iter().enumerate() {
            for &b in &group.members[index + 1..] {
                let pair = observations.pair(group.parent, a, b);
                for (datum, (cases, example)) in pair.into_iter().flat_map(|pair| &pair.shared) {
                    let entry = shared
                        .entry(datum.clone())
                        .or_insert_with(|| (0, example.clone()));
                    entry.0 = entry.0.max(*cases);
                }
            }
        }
        let by_cores = CORES.iter().zip(group.saved_by_cores);
        let roots = group.roots.iter().take(MAX_DATA);
        json!({
            "parent_chain": group.parent,
            "parent": self.name(self.parent_span(group.parent)),
            "members": self.members(group),
            "class": if group.is_proven() { "independent_observed" } else { "likely_independent" },
            "cases": group.cases,
            "doubtful_cases": group.doubtful.0,
            "doubtful_of": group.doubtful.1,
            "conflicting_cases": group.conflicts,
            "untraced_cases": group.untraced,
            "occurrences": group.occurrences,
            "saved_ns": group.saved_ns,
            "saved_by_cores": by_cores
                .map(|(cores, saved_ns)| json!({ "cores": cores, "saved_ns": saved_ns }))
                .collect::<Vec<_>>(),
            "root_share": group.share,
            "shared_data": data(&shared),
            "roots": roots
                .map(|&root| &observations.roots[root].uid)
                .collect::<Vec<_>>(),
            "candidate": group.is_candidate(),
        })
    }

    fn insight(&self, group: &Group) -> profile::Insight {
        let parent = self.parent_span(group.parent);
        let mut names = group
            .members
            .iter()
            .take(4)
            .map(|&span| self.name(span))
            .collect::<Vec<_>>()
            .join(", ");
        if group.members.len() > 4 {
            names.push_str(&format!(" and {} more", group.members.len() - 4));
        }
        let title = match (group.members.len(), group.is_proven()) {
            (1, true) => format!("Calls of {names} showed no data conflict with each other"),
            (1, false) => format!("Calls of {names} probably have no data conflict"),
            (_, true) => format!("{names} showed no data conflict"),
            (_, false) => format!("{names} probably have no data conflict"),
        };
        let doubt = if group.is_proven() {
            String::new()
        } else {
            format!(
                " Only probable: in {} of {} cases the declared data did not settle it. The \
                 pairs in the section say why.",
                group.doubtful.0, group.doubtful.1
            )
        };
        let untraced = if group.untraced == 0 {
            String::new()
        } else {
            format!(
                " In {} cases a call read data that no recorded call had produced; check that \
                 the caller did not derive it from an earlier result.",
                group.untraced
            )
        };
        let mut chains = vec![group.parent];
        let path = &self.chains[group.parent as usize].0;
        chains.extend(
            self.chains
                .iter()
                .enumerate()
                .filter_map(|(id, (chain, _))| {
                    let (last, prefix) = chain.split_last()?;
                    (prefix == path && group.members.contains(last)).then_some(id as u32)
                }),
        );
        let language = language::current();
        let asynchronous = chains.len() > 1
            && chains[1..].iter().all(|&id| {
                let stats = &self.chains[id as usize].1;
                stats.polls > 0 || stats.detached
            });
        let advice = language
            .overlap(asynchronous, language::runtime())
            .map(|advice| format!(" {advice}"))
            .unwrap_or_default();
        let mut spans = group.members.clone();
        spans.push(parent);
        let uids = group.roots.iter().take(MAX_DATA);
        profile::Insight {
            kind: "parallel.candidate".into(),
            severity: if group.share >= 0.25 && group.is_proven() {
                profile::Severity::Warning
            } else {
                profile::Severity::Info
            },
            title,
            explanation: format!(
                "{} calls them one after the other. In at least {} observed cases for each pair, \
                 the declared data of one did not affect the other. Overlapping them would save \
                 at most {:.3} ms, {:.1}% of the {} of these runs, not counting \
                 {}.{doubt}{untraced} This is no proof of independence: the profile cannot see \
                 {}, I/O, or code without a flow declaration.{advice}",
                self.name(parent),
                group.cases,
                millis(group.saved_ns),
                group.share * 100.0,
                if group.waits { "time" } else { "active time" },
                language.contention,
                language.hidden.join(", "),
            ),
            evidence: profile::Evidence {
                chains,
                roots: uids
                    .map(|&root| self.observations.roots[root].uid.clone())
                    .collect(),
                spans,
            },
            data: self.group(group),
        }
    }
}

fn root_times(root: &RootTimes, schedule: &Schedule) -> Value {
    let speedup = |duration: u64| {
        if duration == 0 {
            1.0
        } else {
            schedule.work_ns as f64 / duration as f64
        }
    };
    let by_cores = CORES.iter().zip(schedule.by_cores);
    json!({
        "uid": root.uid,
        "flow_status": root.flow,
        "t1_ns": schedule.work_ns,
        "t_inf_ns": schedule.span_ns,
        "parallelism": speedup(schedule.span_ns),
        "observed_critical_path_ns": schedule.observed_ns,
        "by_cores": by_cores
            .map(|(cores, duration)| json!({
                "cores": cores,
                "duration_ns": duration,
                "speedup": speedup(duration),
            }))
            .collect::<Vec<_>>(),
    })
}

fn data(entries: &BTreeMap<Datum, (u64, String)>) -> Value {
    let mut entries = entries.iter().collect::<Vec<_>>();
    entries.sort_by_key(|(datum, (cases, _))| (std::cmp::Reverse(*cases), *datum));
    entries
        .into_iter()
        .take(MAX_DATA)
        .map(|(datum, (cases, example))| {
            let mut entry = json!({
                "name": datum.name,
                "type": datum.type_name,
                "example": example,
                "cases": cases,
            });
            if let Some(kind) = datum.kind {
                entry["kind"] = kind_name(kind).into();
            }
            entry
        })
        .collect()
}

fn kind_name(kind: DataDependencyKind) -> &'static str {
    match kind {
        DataDependencyKind::ReadAfterWrite => "read_after_write",
        DataDependencyKind::WriteAfterRead => "write_after_read",
        DataDependencyKind::WriteAfterWrite => "write_after_write",
    }
}
