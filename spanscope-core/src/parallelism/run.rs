//! One retained root: its schedule and the pairs of calls it contributes.

use super::schedule::Dag;
use super::set::Set;
use super::CORES;
use crate::dataflow::{depths, Graph};
use crate::evidence::{Causality, Container, Event};
use crate::profile::{AccessMode, DataDependencyKind, DependencyKind, EvidenceStatus};
use crate::runtime::RootSnapshot;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Work and best times of one root under the declared dependencies.
#[derive(Clone, Debug)]
pub(crate) struct Schedule {
    /// T1: the exclusive active time of every call.
    pub(crate) work_ns: u64,
    /// T∞: the longest chain of dependencies.
    pub(crate) span_ns: u64,
    /// The longest chain as the program ran.
    pub(crate) observed_ns: u64,
    /// Finish times for each of [`CORES`].
    pub(crate) by_cores: [u64; CORES.len()],
}

/// A datum that two calls have in common.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Datum {
    pub(crate) kind: Option<DataDependencyKind>,
    pub(crate) name: &'static str,
    pub(crate) type_name: &'static str,
}

/// One direct call of a caller.
#[derive(Clone, Debug)]
pub(crate) struct Child {
    pub(crate) invocation: usize,
    pub(crate) start_ns: u64,
    pub(crate) end_ns: u64,
    /// Active time, including nested calls.
    pub(crate) active_ns: u64,
    /// The time that its caller spent on it: with the waiting of an asynchronous call.
    pub(crate) length_ns: u64,
    pub(crate) asynchronous: bool,
    pub(crate) complete: bool,
    pub(crate) untraced: bool,
}

/// How two calls of one caller are related by their data.
#[derive(Clone, Debug, Default)]
pub(crate) struct Relation {
    /// Proven conflicts, with an example of each datum.
    pub(crate) conflicts: BTreeMap<Datum, String>,
    /// A weak or approximate dependency.
    pub(crate) uncertain: bool,
}

/// The direct calls of one invocation, in order.
#[derive(Debug, Default)]
pub(crate) struct Family {
    pub(crate) children: Vec<Child>,
    /// Keyed by the positions of the earlier and the later call.
    pub(crate) relations: BTreeMap<(usize, usize), Relation>,
    /// Earlier calls that produced content equal to what a call read, so that
    /// any of them may have been its source. Can contain the call itself.
    pub(crate) origins: HashMap<usize, Set>,
    /// Data read by each child that no call had to produce first.
    pub(crate) reads: BTreeMap<usize, BTreeSet<(usize, &'static str)>>,
}

/// Everything the analysis needs from one root.
pub(crate) struct Run {
    pub(crate) graph: Graph,
    pub(crate) schedule: Option<Schedule>,
    /// By index of the caller.
    pub(crate) families: BTreeMap<usize, Family>,
    /// Whether the pairs of this root can prove anything.
    pub(crate) proven: bool,
}

struct Tree {
    parents: Vec<Option<usize>>,
    depths: Vec<u32>,
}

impl Tree {
    /// The closest common caller and the calls of it that lead to `a` and `b`.
    fn siblings(&self, mut a: usize, mut b: usize) -> Option<(usize, usize, usize)> {
        while self.depths[a] > self.depths[b] {
            a = self.parents[a]?;
        }
        while self.depths[b] > self.depths[a] {
            b = self.parents[b]?;
        }
        while a != b {
            let (above_a, above_b) = (self.parents[a]?, self.parents[b]?);
            if above_a == above_b {
                return Some((above_a, a, b));
            }
            (a, b) = (above_a, above_b);
        }
        None
    }
}

impl Run {
    pub(crate) fn of(root: &RootSnapshot) -> Option<Self> {
        let graph = Graph::of(root)?;
        let causality = Causality::of(root);
        let index = root
            .invocations
            .iter()
            .enumerate()
            .map(|(index, invocation)| (invocation.id, index))
            .collect::<HashMap<_, _>>();
        let parents = root
            .invocations
            .iter()
            .map(|invocation| index.get(&invocation.parent?).copied())
            .collect::<Vec<_>>();
        let tree = Tree {
            depths: depths(&parents),
            parents,
        };
        let origins = Origins::of(&graph);
        let complete = causality.status == EvidenceStatus::Complete;
        let mut families = families(root, &causality, &graph, &tree);
        relate(&graph, &origins, &tree, &mut families);
        let schedule = complete
            .then(|| schedule(&causality, &graph, &origins))
            .flatten();
        Some(Self {
            proven: complete && graph.status != EvidenceStatus::Truncated,
            graph,
            schedule,
            families,
        })
    }
}

/// Accesses that make the origin of some content ambiguous: it was produced
/// more than once, so any of the producers could be the one that mattered.
struct Origins {
    /// For each such value, its accesses in recorded order.
    values: Vec<Vec<(usize, AccessMode)>>,
}

impl Origins {
    fn of(graph: &Graph) -> Self {
        let mut writers = vec![0_usize; graph.values.len()];
        for access in &graph.accesses {
            // Objects have versions, so their last writer is known.
            if access.version.is_none() && access.mode == AccessMode::Write {
                writers[access.value] += 1;
            }
        }
        let mut position = vec![None; graph.values.len()];
        let mut values = Vec::new();
        for access in &graph.accesses {
            if writers[access.value] < 2 {
                continue;
            }
            let position = *position[access.value].get_or_insert_with(|| {
                values.push(Vec::new());
                values.len() - 1
            });
            values[position].push((access.invocation, access.mode));
        }
        Self { values }
    }
}

/// Groups the direct calls of each invocation. Attached work that ran next to
/// another call is left out: nothing is to be gained there.
fn families(
    root: &RootSnapshot,
    causality: &Causality,
    graph: &Graph,
    tree: &Tree,
) -> BTreeMap<usize, Family> {
    // Active time of a thread up to each segment, and before it.
    let mut elapsed = HashMap::<u32, u64>::new();
    let bounds = causality
        .segments
        .iter()
        .map(|segment| {
            let total = elapsed.entry(segment.thread).or_default();
            let before = *total;
            *total += segment.end_ns - segment.start_ns;
            (before, *total)
        })
        .collect::<Vec<_>>();
    let mut direct = HashMap::<usize, u64>::new();
    let mut attached = vec![false; root.invocations.len()];
    for call in &causality.calls {
        *direct.entry(call.invocation).or_default() += bounds[call.last].1 - bounds[call.first].0;
        attached[call.invocation] |= matches!(call.container, Container::Attachment(_));
    }
    let mut untraced = vec![false; root.invocations.len()];
    for access in &graph.accesses {
        untraced[access.invocation] |= access.untraced;
    }
    let polled = root
        .events
        .iter()
        .filter_map(|event| match *event {
            Event::Poll { invocation, .. } => Some(invocation),
            _ => None,
        })
        .collect::<HashSet<_>>();
    let alone = alone(root, tree);
    let mut families = BTreeMap::<usize, Family>::new();
    for (index, invocation) in root.invocations.iter().enumerate() {
        let Some(parent) = tree.parents[index] else {
            continue;
        };
        if attached[index] && !alone[index] {
            continue;
        }
        let asynchronous = polled.contains(&invocation.id);
        let active_ns = direct.get(&index).copied().unwrap_or(0);
        let family = families.entry(parent).or_default();
        family.children.push(Child {
            invocation: index,
            start_ns: invocation.start_ns,
            end_ns: invocation.end_ns,
            active_ns,
            length_ns: if asynchronous {
                active_ns.max(invocation.end_ns.saturating_sub(invocation.start_ns))
            } else {
                active_ns
            },
            asynchronous,
            complete: graph.coverage[index] == Some(true),
            untraced: untraced[index],
        });
    }
    for family in families.values_mut() {
        family
            .children
            .sort_by_key(|child| (child.start_ns, child.end_ns, child.invocation));
    }
    for access in &graph.accesses {
        let value = &graph.values[access.value];
        if access.mode == AccessMode::Read && !value.weak {
            if let Some(family) =
                tree.parents[access.invocation].and_then(|parent| families.get_mut(&parent))
            {
                let reads = family.reads.entry(access.invocation).or_default();
                reads.insert((access.value, access.name));
            }
        }
    }
    families
}

/// Which calls ran while no other call of their caller did.
fn alone(root: &RootSnapshot, tree: &Tree) -> Vec<bool> {
    let mut siblings = HashMap::<usize, Vec<usize>>::new();
    for (index, parent) in tree.parents.iter().enumerate() {
        if let Some(parent) = parent {
            siblings.entry(*parent).or_default().push(index);
        }
    }
    let mut alone = vec![true; root.invocations.len()];
    for calls in siblings.values_mut() {
        calls.sort_by_key(|&call| root.invocations[call].start_ns);
        // The call that ends last among those that started before.
        let mut latest: Option<usize> = None;
        for &call in calls.iter() {
            if let Some(earlier) = latest {
                if root.invocations[earlier].end_ns > root.invocations[call].start_ns {
                    alone[earlier] = false;
                    alone[call] = false;
                }
            }
            if latest.is_none_or(|latest| {
                root.invocations[latest].end_ns < root.invocations[call].end_ns
            }) {
                latest = Some(call);
            }
        }
    }
    alone
}

/// Lifts every dependency to the two sibling calls that contain its ends.
fn relate(graph: &Graph, origins: &Origins, tree: &Tree, families: &mut BTreeMap<usize, Family>) {
    let mut names = HashMap::<(usize, usize), &'static str>::new();
    for access in &graph.accesses {
        names
            .entry((access.invocation, access.value))
            .or_insert(access.name);
    }
    let positions = families
        .values()
        .flat_map(|family| family.children.iter().enumerate())
        .map(|(position, child)| (child.invocation, position))
        .collect::<HashMap<_, _>>();
    let mut relation = |from: usize, to: usize, update: &mut dyn FnMut(&mut Relation)| {
        if let Some((parent, from, to)) = tree.siblings(from, to) {
            // Attached work has no position: it already ran next to its caller.
            let (from, to) = (positions.get(&from), positions.get(&to));
            if let (Some(family), Some(&from), Some(&to)) = (families.get_mut(&parent), from, to) {
                let key = (from.min(to), from.max(to));
                update(family.relations.entry(key).or_default());
            }
        }
    };
    for edge in &graph.edges {
        let value = &graph.values[edge.value];
        relation(edge.from, edge.to, &mut |relation| {
            if edge.weak || edge.approximate {
                relation.uncertain = true;
                return;
            }
            let datum = Datum {
                kind: Some(edge.kind),
                name: names.get(&(edge.to, edge.value)).copied().unwrap_or(""),
                type_name: value.type_name,
            };
            relation
                .conflicts
                .entry(datum)
                .or_insert_with(|| value.label());
        });
    }
    for accesses in &origins.values {
        // Positions of the producers so far, under each caller above them.
        let mut writers = HashMap::<usize, Set>::new();
        for &(invocation, mode) in accesses {
            let mut current = invocation;
            while let Some(parent) = tree.parents[current] {
                let family = families.get_mut(&parent);
                if let (Some(family), Some(&position)) = (family, positions.get(&current)) {
                    let calls = family.children.len();
                    if mode == AccessMode::Write {
                        let writers = writers.entry(parent).or_insert_with(|| Set::new(calls));
                        writers.insert(position);
                    } else if let Some(writers) = writers.get(&parent) {
                        family
                            .origins
                            .entry(position)
                            .or_insert_with(|| Set::new(calls))
                            .extend(writers);
                    }
                }
                current = parent;
            }
        }
    }
}

/// Lets every call that declared its data start as soon as its caller reaches it
/// and its data exists, and finish as late as its caller. All other calls keep
/// the place they had, after everything their caller did before.
fn schedule(causality: &Causality, graph: &Graph, origins: &Origins) -> Option<Schedule> {
    let segments = &causality.segments;
    let duration = |index: usize| segments[index].end_ns - segments[index].start_ns;
    let mut observed = Dag::default();
    let mut relaxed = Dag::default();
    for index in 0..segments.len() {
        observed.add(duration(index));
        relaxed.add(duration(index));
    }
    let mut calls = HashMap::<usize, usize>::new();
    let mut bounds = HashMap::<usize, (usize, usize)>::new();
    for call in &causality.calls {
        *calls.entry(call.invocation).or_default() += 1;
        let bounds = bounds
            .entry(call.invocation)
            .or_insert((call.first, call.last));
        *bounds = (bounds.0.min(call.first), bounds.1.max(call.last));
    }
    let mut last_own = HashMap::<usize, usize>::new();
    for (index, segment) in segments.iter().enumerate() {
        last_own.insert(segment.invocation, index);
    }
    // A future's polls depend on its executor, so async calls stay where they were.
    let movable = |invocation: usize| {
        graph.status != EvidenceStatus::Truncated
            && graph.coverage[invocation] == Some(true)
            && calls[&invocation] == 1
    };
    let mut returns = BTreeSet::new();
    let mut earlier = HashMap::<usize, Vec<usize>>::new();
    // Undeclared work may use whatever the caller obtained before it.
    let mut barriers = Vec::new();
    for call in &causality.calls {
        if let (Container::Invocation(caller), Some(after)) = (call.container, call.after) {
            if movable(call.invocation) {
                returns.insert((call.last, after));
                barriers.push((call.last, last_own[&caller]));
                earlier.entry(caller).or_default().push(call.last);
            }
        }
    }
    let previous = |caller: usize, before: usize| {
        let calls = earlier.get(&caller).map_or(&[][..], Vec::as_slice);
        calls[..calls.partition_point(|&last| last < before)].iter()
    };
    let mut settled = HashMap::<usize, usize>::new();
    for call in &causality.calls {
        if let Container::Invocation(caller) = call.container {
            if !movable(call.invocation) {
                // Calls before the previous such call are already behind it.
                let settled = settled.insert(caller, call.first).unwrap_or(0);
                let calls = previous(caller, call.first).filter(|&&last| last >= settled);
                barriers.extend(calls.map(|&last| (last, call.first)));
            }
        }
    }
    let mut attached = BTreeMap::<u64, (usize, bool)>::new();
    for call in &causality.calls {
        if let Container::Attachment(id) = call.container {
            let entry = attached.entry(id).or_insert((call.first, true));
            entry.0 = entry.0.min(call.first);
            entry.1 &= movable(call.invocation);
        }
    }
    for (id, (first, declared)) in attached {
        if let (Some(spawn), false) = (causality.attachments[&id].spawned_by, declared) {
            let caller = segments[spawn].invocation;
            barriers.extend(previous(caller, spawn).map(|&last| (last, first)));
        }
    }
    for &(from, to, kind) in &causality.dependencies {
        observed.order(from, to);
        if kind != DependencyKind::Sequential || !returns.contains(&(from, to)) {
            relaxed.order(from, to);
        }
    }
    let mut data = |from: usize, to: usize| {
        if let (Some(from), Some(to)) = (bounds.get(&from), bounds.get(&to)) {
            if from.1 < to.0 && segments[from.1].end_ns <= segments[to.0].start_ns {
                relaxed.order(from.1, to.0);
            }
        }
    };
    for edge in &graph.edges {
        data(edge.from, edge.to);
    }
    for (from, to) in barriers {
        if from < to {
            relaxed.order(from, to);
        }
    }
    // Any earlier producer of equal content may be the one that was used. A task
    // without duration collects them, so that many producers need few edges.
    for accesses in &origins.values {
        // Each task with the time when its last producer returned.
        let mut collected = Vec::<(u64, usize)>::new();
        for &(invocation, mode) in accesses {
            let Some(&(first, last)) = bounds.get(&invocation) else {
                continue;
            };
            if mode == AccessMode::Write {
                let task = relaxed.add(0);
                relaxed.order(last, task);
                let end = segments[last].end_ns;
                let previous = collected.last().copied();
                if let Some((_, previous)) = previous {
                    relaxed.order(previous, task);
                }
                collected.push((previous.map_or(end, |(latest, _)| latest.max(end)), task));
            } else {
                let ready = collected.partition_point(|(end, _)| *end <= segments[first].start_ns);
                if let Some((_, task)) = ready.checked_sub(1).map(|index| collected[index]) {
                    relaxed.order(task, first);
                }
            }
        }
    }
    let mut by_cores = [0; CORES.len()];
    for (duration, cores) in by_cores.iter_mut().zip(CORES) {
        *duration = relaxed.schedule(cores)?;
    }
    Some(Schedule {
        work_ns: (0..segments.len()).map(duration).sum(),
        span_ns: relaxed.critical_path()?,
        observed_ns: observed.critical_path()?,
        by_cores,
    })
}
