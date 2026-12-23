//! Causal evidence of one root: exclusive segments and what ordered them.
//!
//! The collector records invocation intervals and the few events that cannot be
//! derived from them. Segments and dependencies are reconstructed at export, so
//! a plain synchronous call costs no more than its interval.

use crate::profile::{DependencyKind, EvidenceStatus};
use crate::runtime::RootSnapshot;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Something that divides or orders execution besides calls and returns.
/// Times come from `ThreadState::tick`: distinct on each thread, and never
/// earlier than an event known to have happened before.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Event {
    /// A future was polled. Between polls it was suspended.
    Poll {
        invocation: u64,
        thread: u32,
        start_ns: u64,
        end_ns: u64,
    },
    /// Attached work could run. A wrapped future has one of these per poll.
    Attached {
        attachment: u64,
        spawn: u64,
        thread: u32,
        start_ns: u64,
        end_ns: u64,
        /// The attachment ended here.
        last: bool,
    },
    /// Work of another root interrupted this one on its thread.
    Foreign {
        thread: u32,
        start_ns: u64,
        end_ns: u64,
    },
    /// `propagate()` was called.
    Spawn { spawn: u64, thread: u32, at_ns: u64 },
    /// `join_point()` was called.
    Join { spawn: u64, thread: u32, at_ns: u64 },
}

/// Exclusive active interval of one invocation, on one thread.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Segment {
    /// Index into the root's invocations.
    pub(crate) invocation: usize,
    pub(crate) thread: u32,
    pub(crate) start_ns: u64,
    pub(crate) end_ns: u64,
}

/// Who a call returned to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Container {
    /// Index of the calling invocation.
    Invocation(usize),
    /// Attachment identity: the call was the outermost work of a worker.
    Attachment(u64),
}

/// One uninterrupted stay in an invocation: a synchronous call, or one poll.
/// Fields are segment indexes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Call {
    /// Index into the root's invocations.
    #[cfg_attr(not(feature = "dataflow"), allow(dead_code))]
    pub(crate) invocation: usize,
    pub(crate) container: Container,
    pub(crate) before: Option<usize>,
    pub(crate) first: usize,
    pub(crate) last: usize,
    pub(crate) after: Option<usize>,
}

/// An attachment that ran at least one recorded invocation.
#[derive(Clone, Debug, Default)]
pub(crate) struct Attachment {
    /// Segment that ended at `propagate()`.
    pub(crate) spawned_by: Option<usize>,
    /// Segment that started at the first `join_point()` after the attachment ended.
    pub(crate) joined_by: Option<usize>,
}

/// Everything derived from one root's intervals and events.
#[derive(Debug)]
pub(crate) struct Causality {
    pub(crate) status: EvidenceStatus,
    /// Ordered by start.
    pub(crate) segments: Vec<Segment>,
    /// Segment indexes; the source always precedes the destination.
    pub(crate) dependencies: Vec<(usize, usize, DependencyKind)>,
    /// Ordered by start within each container.
    pub(crate) calls: Vec<Call>,
    pub(crate) attachments: BTreeMap<u64, Attachment>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    Invocation(usize),
    Attachment(u64),
    /// Time that belongs to no invocation of this root.
    Nobody,
}

#[derive(Clone, Copy)]
enum Boundary {
    Open(usize),
    Close(usize),
    Spawn(u64),
    Join(u64),
}

#[derive(Default)]
struct Thread {
    windows: Vec<Owner>,
    boundaries: Vec<(u64, Boundary)>,
}

impl Thread {
    fn window(&mut self, owner: Owner, start_ns: u64, end_ns: u64) {
        let window = self.windows.len();
        self.windows.push(owner);
        self.boundaries.push((start_ns, Boundary::Open(window)));
        self.boundaries.push((end_ns, Boundary::Close(window)));
    }
}

/// A window open during the sweep, with the call it stands for.
struct Open {
    window: usize,
    before: Option<usize>,
    first: usize,
}

impl Causality {
    fn incomplete(status: EvidenceStatus) -> Self {
        Self {
            status,
            segments: Vec::new(),
            dependencies: Vec::new(),
            calls: Vec::new(),
            attachments: BTreeMap::new(),
        }
    }

    pub(crate) fn of(root: &RootSnapshot) -> Self {
        // Exclusive time needs every child: without some of them, segments
        // would silently charge their time to the parents.
        if root.evidence_truncated {
            return Self::incomplete(EvidenceStatus::Truncated);
        }
        let index = root
            .invocations
            .iter()
            .enumerate()
            .map(|(index, invocation)| (invocation.id, index))
            .collect::<HashMap<_, _>>();
        let mut complete = !root.evidence_lost
            && !root.incomplete
            && root.invocations.iter().all(|invocation| {
                invocation.id == root.invocation
                    || invocation
                        .parent
                        .is_some_and(|parent| index.contains_key(&parent))
            });
        let mut derived = Self::incomplete(EvidenceStatus::Partial);
        let mut threads = BTreeMap::<u32, Thread>::new();
        let mut polled = HashSet::new();
        // Attachment to its handle, and to its end once it was observed.
        let mut spawns = BTreeMap::<u64, (u64, Option<u64>)>::new();
        for event in root.events.iter() {
            match *event {
                Event::Poll {
                    invocation,
                    thread,
                    start_ns,
                    end_ns,
                } => {
                    let owner = match index.get(&invocation) {
                        Some(&owner) => {
                            polled.insert(owner);
                            Owner::Invocation(owner)
                        }
                        None => {
                            complete = false;
                            Owner::Nobody
                        }
                    };
                    let thread = threads.entry(thread).or_default();
                    thread.window(owner, start_ns, end_ns);
                }
                Event::Attached {
                    attachment,
                    spawn,
                    thread,
                    start_ns,
                    end_ns,
                    last,
                } => {
                    let entry = spawns.entry(attachment).or_insert((spawn, None));
                    if last {
                        entry.1 = Some(end_ns);
                    }
                    let thread = threads.entry(thread).or_default();
                    thread.window(Owner::Attachment(attachment), start_ns, end_ns);
                }
                Event::Foreign {
                    thread,
                    start_ns,
                    end_ns,
                } => {
                    let thread = threads.entry(thread).or_default();
                    thread.window(Owner::Nobody, start_ns, end_ns);
                }
                Event::Spawn {
                    spawn,
                    thread,
                    at_ns,
                } => {
                    let thread = threads.entry(thread).or_default();
                    thread.boundaries.push((at_ns, Boundary::Spawn(spawn)));
                }
                Event::Join {
                    spawn,
                    thread,
                    at_ns,
                } => {
                    let thread = threads.entry(thread).or_default();
                    thread.boundaries.push((at_ns, Boundary::Join(spawn)));
                }
            }
        }
        #[cfg(feature = "dataflow")]
        for record in &root.flow.records {
            let thread = threads.entry(record.thread).or_default();
            thread.window(Owner::Nobody, record.start_ns, record.end_ns);
        }
        for (owner, invocation) in root.invocations.iter().enumerate() {
            if !polled.contains(&owner) {
                let thread = threads.entry(invocation.thread).or_default();
                let owner = Owner::Invocation(owner);
                thread.window(owner, invocation.start_ns, invocation.end_ns);
            }
        }

        let mut spawned_by = HashMap::<u64, usize>::new();
        let mut joins = Vec::<(u64, u64, usize)>::new();
        for (thread, windows) in &mut threads {
            let own = index.get(&root.invocation).copied();
            complete &= derived.sweep(*thread, windows, own, &mut spawned_by, &mut joins);
        }

        let mut edges = BTreeSet::new();
        for call in &derived.calls {
            if let Some(before) = call.before {
                edges.insert((before, call.first, DependencyKind::Sequential));
            }
            if let Some(after) = call.after {
                edges.insert((call.last, after, DependencyKind::Sequential));
            }
        }
        // Consecutive segments of an invocation, also across suspensions and threads.
        let mut order = (0..derived.segments.len()).collect::<Vec<_>>();
        order.sort_by_key(|&segment| {
            let segment = &derived.segments[segment];
            (segment.invocation, segment.start_ns, segment.end_ns)
        });
        for pair in order.windows(2) {
            if derived.segments[pair[0]].invocation == derived.segments[pair[1]].invocation {
                edges.insert((pair[0], pair[1], DependencyKind::Sequential));
            }
        }
        let start = |call: &Call| derived.segments[call.first].start_ns;
        derived
            .calls
            .sort_by_key(|call| (call.container, start(call)));
        for calls in derived.calls.chunk_by(|a, b| a.container == b.container) {
            let Container::Attachment(id) = calls[0].container else {
                continue;
            };
            for pair in calls.windows(2) {
                edges.insert((pair[0].last, pair[1].first, DependencyKind::Sequential));
            }
            let (spawn, end) = spawns[&id];
            let joined_by = joins
                .iter()
                .filter(|(joined, at, _)| *joined == spawn && end.is_some_and(|end| end <= *at))
                .min_by_key(|(_, at, _)| *at)
                .map(|(_, _, segment)| *segment);
            let attachment = Attachment {
                spawned_by: spawned_by.get(&spawn).copied(),
                joined_by,
            };
            complete &= attachment.spawned_by.is_some() && joined_by.is_some();
            if let Some(from) = attachment.spawned_by {
                edges.insert((from, calls[0].first, DependencyKind::Spawn));
            }
            if let Some(to) = joined_by {
                edges.insert((calls[calls.len() - 1].last, to, DependencyKind::Join));
            }
            derived.attachments.insert(id, attachment);
        }

        derived.dependencies = edges.into_iter().collect();
        complete &= derived.renumber();
        if complete {
            derived.status = EvidenceStatus::Complete;
        }
        derived
    }

    /// Cuts one thread into segments. The latest opened window owns the time.
    /// Returns whether every window was properly nested.
    fn sweep(
        &mut self,
        thread: u32,
        input: &mut Thread,
        root: Option<usize>,
        spawned_by: &mut HashMap<u64, usize>,
        joins: &mut Vec<(u64, u64, usize)>,
    ) -> bool {
        let mut nested = true;
        input.boundaries.sort_by_key(|(at, _)| *at);
        let owner = |stack: &[Open]| {
            stack
                .last()
                .map_or(Owner::Nobody, |open| input.windows[open.window])
        };
        let mut stack = Vec::<Open>::new();
        let mut current: Option<usize> = None;
        for &(at, boundary) in &input.boundaries {
            let closed = current.take();
            if let Some(segment) = closed {
                self.segments[segment].end_ns = at;
            }
            let mut finished = None;
            match boundary {
                Boundary::Open(window) => {
                    if let Owner::Invocation(invocation) = input.windows[window] {
                        // Work that no caller or attachment of this root explains.
                        nested &= owner(&stack) != Owner::Nobody || Some(invocation) == root;
                    }
                    stack.push(Open {
                        window,
                        before: closed,
                        first: self.segments.len(),
                    });
                }
                Boundary::Close(window) => {
                    if stack.last().is_some_and(|open| open.window == window) {
                        finished = stack.pop();
                    } else {
                        nested = false;
                        stack.retain(|open| open.window != window);
                    }
                }
                Boundary::Spawn(spawn) => {
                    if let Some(segment) = closed {
                        spawned_by.insert(spawn, segment);
                    }
                }
                Boundary::Join(_) => {}
            }
            if let Owner::Invocation(invocation) = owner(&stack) {
                current = Some(self.segments.len());
                self.segments.push(Segment {
                    invocation,
                    thread,
                    start_ns: at,
                    end_ns: at,
                });
            }
            if let (Boundary::Join(spawn), Some(segment)) = (boundary, current) {
                joins.push((spawn, at, segment));
            }
            if let Some(open) = finished {
                let container = match owner(&stack) {
                    Owner::Invocation(caller) => Container::Invocation(caller),
                    Owner::Attachment(id) => Container::Attachment(id),
                    Owner::Nobody => continue,
                };
                if let (Owner::Invocation(invocation), Some(last)) =
                    (input.windows[open.window], closed)
                {
                    self.calls.push(Call {
                        invocation,
                        container,
                        before: open.before,
                        first: open.first,
                        last,
                        after: current,
                    });
                }
            }
        }
        nested
    }

    /// Orders segments by time and drops edges that would point backwards.
    /// Returns whether there were none.
    fn renumber(&mut self) -> bool {
        let mut order = (0..self.segments.len()).collect::<Vec<_>>();
        order.sort_by_key(|&index| {
            let segment = &self.segments[index];
            (segment.start_ns, segment.end_ns, segment.thread)
        });
        let mut position = vec![0; order.len()];
        for (new, &old) in order.iter().enumerate() {
            position[old] = new;
        }
        self.segments = order.iter().map(|&old| self.segments[old]).collect();
        for call in &mut self.calls {
            call.first = position[call.first];
            call.last = position[call.last];
            call.before = call.before.map(|segment| position[segment]);
            call.after = call.after.map(|segment| position[segment]);
        }
        for attachment in self.attachments.values_mut() {
            attachment.spawned_by = attachment.spawned_by.map(|segment| position[segment]);
            attachment.joined_by = attachment.joined_by.map(|segment| position[segment]);
        }
        for edge in &mut self.dependencies {
            *edge = (position[edge.0], position[edge.1], edge.2);
        }
        let total = self.dependencies.len();
        let segments = &self.segments;
        self.dependencies
            .retain(|(from, to, _)| from < to && segments[*from].end_ns <= segments[*to].start_ns);
        self.dependencies.sort_unstable();
        self.dependencies.len() == total
    }
}
