//! Data dependencies of one root, reconstructed from its recorded accesses.

use super::identity::{Content, Object};
use super::{Access, Record, Region};
use crate::profile::{AccessMode, DataDependencyKind, EvidenceStatus, ValueIdentity};
use crate::runtime::RootSnapshot;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Edges kept for one root, so that shared memory cannot grow without bound.
const MAX_EDGES: usize = 65_536;

/// A datum that at least one access named.
#[derive(Clone, Debug)]
pub(crate) struct Value {
    pub(crate) identity: ValueIdentity,
    pub(crate) type_name: &'static str,
    /// Instance key of an object.
    pub(crate) key: Option<String>,
    pub(crate) bytes: Option<u64>,
    /// Too small or uniform for equal content to prove a common origin.
    pub(crate) weak: bool,
}

impl Value {
    pub(crate) fn label(&self) -> String {
        match &self.key {
            Some(key) => format!("{} {key}", self.type_name),
            None => self.type_name.to_owned(),
        }
    }
}

/// One access, by index into the root's invocations and the graph's values.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ValueAccess {
    pub(crate) invocation: usize,
    pub(crate) name: &'static str,
    pub(crate) mode: AccessMode,
    pub(crate) value: usize,
    pub(crate) version: Option<u64>,
    /// Content that no recorded access had produced, or an object that changed
    /// without a declared write.
    pub(crate) untraced: bool,
}

/// Order between two invocations that touched the same datum.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Edge {
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) kind: DataDependencyKind,
    pub(crate) value: usize,
    pub(crate) weak: bool,
    /// Only the memory address links the two accesses.
    pub(crate) approximate: bool,
}

/// Data accesses of one root and the dependencies between them.
#[derive(Debug)]
pub(crate) struct Graph {
    pub(crate) status: EvidenceStatus,
    pub(crate) values: Vec<Value>,
    /// In the order in which they were recorded.
    pub(crate) accesses: Vec<ValueAccess>,
    pub(crate) edges: Vec<Edge>,
    /// Whether each invocation declared its data; `None` without `flow`.
    pub(crate) coverage: Vec<Option<bool>>,
}

/// Who touched something, and the telling content it had then.
#[derive(Clone, Copy)]
struct Touch {
    invocation: usize,
    hash: Option<u64>,
    /// Known by its instance ID, which is better evidence than its address.
    tracked: bool,
}

#[derive(Clone)]
struct Cell {
    end: usize,
    writer: Option<Touch>,
    readers: Vec<Touch>,
}

struct ObjectState {
    value: usize,
    state: u64,
    version: u64,
    seen_at: usize,
    changed_at: usize,
    writer: Option<usize>,
    readers: Vec<usize>,
}

struct ContentState {
    value: usize,
    writer: Option<usize>,
}

struct Builder<'a> {
    root: Option<usize>,
    parents: Vec<Option<usize>>,
    depths: Vec<u32>,
    objects: HashMap<(&'static str, &'a str), ObjectState>,
    contents: HashMap<u64, ContentState>,
    /// Untracked arguments without content, by type and address.
    opaque: HashMap<(&'static str, usize), usize>,
    memory: BTreeMap<usize, Cell>,
    values: Vec<Value>,
    accesses: Vec<ValueAccess>,
    edges: BTreeMap<(usize, usize, DataDependencyKind, usize), Edge>,
    truncated: bool,
}

impl Graph {
    /// `None` when no call of this root declared its data.
    pub(crate) fn of(root: &RootSnapshot) -> Option<Self> {
        if root.flow.records.is_empty() && !root.flow.truncated {
            return None;
        }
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
        let own = index.get(&root.invocation).copied();
        let mut builder = Builder {
            root: own,
            depths: depths(&parents),
            parents,
            objects: HashMap::new(),
            contents: HashMap::new(),
            opaque: HashMap::new(),
            memory: BTreeMap::new(),
            values: Vec::new(),
            accesses: Vec::new(),
            edges: BTreeMap::new(),
            truncated: root.flow.truncated || root.evidence_truncated,
        };
        let mut records = root.flow.records.iter().collect::<Vec<_>>();
        records.sort_by_key(|record| (record.end_ns, record.thread));
        let mut coverage = vec![None; root.invocations.len()];
        let mut entries = HashMap::<u64, &Record>::new();
        let mut unknown = HashSet::new();
        for (time, record) in records.into_iter().enumerate() {
            let Some(&invocation) = index.get(&record.invocation) else {
                continue;
            };
            let entry = entries.get(&record.invocation).copied();
            // Complete once the exit was recorded too.
            coverage[invocation] = Some(record.exit && entry.is_some());
            if !record.exit {
                entries.insert(record.invocation, record);
            }
            for access in &record.accesses {
                let known = if record.exit {
                    let before = entry
                        .into_iter()
                        .flat_map(|entry| &entry.accesses)
                        .find(|before| before.name == access.name);
                    builder.write(time, invocation, access, before)
                } else {
                    builder.read(time, invocation, access)
                };
                if !known {
                    unknown.insert(invocation);
                }
            }
        }
        for invocation in unknown {
            coverage[invocation] = Some(false);
        }
        let covered = coverage
            .iter()
            .enumerate()
            .all(|(index, coverage)| *coverage == Some(true) || Some(index) == own);
        let status = if builder.truncated {
            EvidenceStatus::Truncated
        } else if covered && !root.evidence_lost && !root.incomplete {
            EvidenceStatus::Complete
        } else {
            EvidenceStatus::Partial
        };
        let proven = builder
            .edges
            .values()
            .filter(|edge| !edge.approximate)
            .map(|edge| (edge.from, edge.to, edge.kind))
            .collect::<HashSet<_>>();
        let edges = builder
            .edges
            .into_values()
            .filter(|edge| !edge.approximate || !proven.contains(&(edge.from, edge.to, edge.kind)))
            .collect();
        Some(Self {
            status,
            values: builder.values,
            accesses: builder.accesses,
            edges,
            coverage,
        })
    }
}

/// Distance of each invocation from its outermost recorded ancestor.
pub(crate) fn depths(parents: &[Option<usize>]) -> Vec<u32> {
    let mut depths = vec![None; parents.len()];
    for start in 0..parents.len() {
        let mut path = Vec::new();
        let mut next = Some(start);
        let mut depth = 0;
        while let Some(index) = next {
            if let Some(known) = depths[index] {
                depth = known + 1;
                break;
            }
            path.push(index);
            next = parents[index];
        }
        for index in path.into_iter().rev() {
            depths[index] = Some(depth);
            depth += 1;
        }
    }
    depths.into_iter().map(Option::unwrap_or_default).collect()
}

/// Whether equal content could easily be a coincidence.
fn is_weak(content: &Content) -> bool {
    content.uniform || content.bytes < super::limits().min_bytes
}

/// Values without data, such as `()` and unit structs, cannot carry a dependency.
fn is_empty(access: &Access) -> bool {
    let identity = &access.identity;
    let nothing = match identity.content {
        Some(content) => content.bytes == 0,
        None => access.region[0].0 != 0 && access.region[0].0 == access.region[0].1,
    };
    nothing && !identity.tracked && identity.objects.is_empty()
}

impl<'a> Builder<'a> {
    /// Whether one invocation ran inside the other.
    fn nested(&self, a: usize, b: usize) -> bool {
        let (mut inner, outer) = if self.depths[a] >= self.depths[b] {
            (a, b)
        } else {
            (b, a)
        };
        for _ in self.depths[outer]..self.depths[inner] {
            match self.parents[inner] {
                Some(parent) => inner = parent,
                None => return false,
            }
        }
        inner == outer
    }

    fn edge(&mut self, from: usize, to: usize, kind: DataDependencyKind, value: usize, sure: bool) {
        if self.nested(from, to) {
            return;
        }
        if self.edges.len() >= MAX_EDGES {
            self.truncated = true;
            return;
        }
        let edge = Edge {
            from,
            to,
            kind,
            value,
            weak: self.values[value].weak,
            approximate: !sure,
        };
        let entry = self.edges.entry((from, to, kind, value)).or_insert(edge);
        entry.approximate &= !sure;
    }

    fn value(&mut self, value: Value) -> usize {
        self.values.push(value);
        self.values.len() - 1
    }

    fn access(&mut self, invocation: usize, access: &Access, mode: AccessMode, value: usize) {
        self.accesses.push(ValueAccess {
            invocation,
            name: access.name,
            mode,
            value,
            version: None,
            untraced: false,
        });
    }

    /// Records a read. Returns whether its origin was fully identified.
    fn read(&mut self, time: usize, invocation: usize, access: &'a Access) -> bool {
        if is_empty(access) {
            return true;
        }
        let mut known = true;
        // Nested instances first: their changes explain those of their owner.
        for object in access.identity.objects.iter().rev() {
            known &= self.read_object(time, invocation, access, object);
        }
        let mut value = access
            .identity
            .objects
            .first()
            .map(|object| self.objects[&(object.type_name, object.key.as_str())].value);
        if !access.identity.tracked {
            let (index, identified) = self.untracked(access);
            known &= identified;
            value = Some(index);
            self.access(invocation, access, AccessMode::Read, index);
            if let Some(content) = &access.identity.content {
                let first = !self.contents.contains_key(&content.hash);
                let state = self.contents.entry(content.hash).or_insert(ContentState {
                    value: index,
                    writer: None,
                });
                if let Some(writer) = state.writer {
                    self.edge(
                        writer,
                        invocation,
                        DataDependencyKind::ReadAfterWrite,
                        index,
                        true,
                    );
                } else if first && Some(invocation) != self.root {
                    self.accesses.last_mut().expect("just added").untraced = true;
                }
            }
        }
        if let Some(value) = value {
            let touch = touch(invocation, access);
            for range in access.region {
                self.read_memory(range, touch, value);
            }
        }
        known
    }

    /// Records a write, given the same argument on entry.
    fn write(
        &mut self,
        time: usize,
        invocation: usize,
        access: &'a Access,
        before: Option<&Access>,
    ) -> bool {
        if is_empty(access) {
            return true;
        }
        let mut known = true;
        let entry = before
            .into_iter()
            .flat_map(|before| &before.identity.objects)
            .map(|object| ((object.type_name, object.key.as_str()), object.state))
            .collect::<HashMap<_, _>>();
        for (position, object) in access.identity.objects.iter().enumerate().rev() {
            // The declaration names the outer value; inside it, only instances
            // that did change were written.
            let declared = access.identity.tracked && position == 0;
            let previous = entry.get(&(object.type_name, object.key.as_str()));
            if declared || previous != Some(&object.state) {
                self.write_object(time, invocation, access, object);
            }
        }
        let mut value = access
            .identity
            .objects
            .first()
            .and_then(|object| self.objects.get(&(object.type_name, object.key.as_str())))
            .map(|state| state.value);
        if !access.identity.tracked {
            let (index, identified) = self.untracked(access);
            known &= identified;
            value = Some(index);
            self.access(invocation, access, AccessMode::Write, index);
            if let Some(content) = &access.identity.content {
                // An argument left as it was still comes from its first producer.
                let kept = before
                    .and_then(|before| before.identity.content)
                    .is_some_and(|before| before.hash == content.hash);
                if !kept {
                    let state = ContentState {
                        value: index,
                        writer: Some(invocation),
                    };
                    self.contents.insert(content.hash, state);
                }
            }
        }
        if let Some(value) = value {
            let origin = before.and_then(|before| touch(invocation, before).hash);
            let touch = touch(invocation, access);
            let nothing: Region = super::NOWHERE;
            // A reallocation moves the elements: both places were written.
            for range in before.map_or(nothing, |before| before.region) {
                self.write_memory(range, touch, origin, value);
            }
            for range in access.region {
                self.write_memory(range, touch, origin, value);
            }
        }
        known
    }

    /// Finds or adds the value of an access without an instance ID, and
    /// returns whether its type gave it an identity.
    fn untracked(&mut self, access: &Access) -> (usize, bool) {
        let type_name = access.identity.type_name;
        if let Some(content) = &access.identity.content {
            if let Some(state) = self.contents.get(&content.hash) {
                return (state.value, true);
            }
            let value = self.value(Value {
                identity: ValueIdentity::Fingerprint,
                type_name,
                key: None,
                bytes: Some(content.bytes),
                weak: is_weak(content),
            });
            return (value, true);
        }
        let address = access.region[0].0;
        let mut value = Value {
            identity: ValueIdentity::Address,
            type_name,
            key: None,
            bytes: None,
            weak: true,
        };
        if address == 0 {
            value.identity = ValueIdentity::Unidentified;
            return (self.value(value), false);
        }
        if let Some(&known) = self.opaque.get(&(type_name, address)) {
            return (known, false);
        }
        let value = self.value(value);
        self.opaque.insert((type_name, address), value);
        (value, false)
    }

    fn object(&mut self, time: usize, object: &'a Object) -> (&mut ObjectState, bool) {
        let key = (object.type_name, object.key.as_str());
        let first = !self.objects.contains_key(&key);
        if first {
            let value = self.value(Value {
                identity: ValueIdentity::Object,
                type_name: object.type_name,
                key: Some(object.key.clone()),
                bytes: None,
                weak: false,
            });
            self.objects.insert(
                key,
                ObjectState {
                    value,
                    state: object.state,
                    version: 0,
                    seen_at: time,
                    changed_at: 0,
                    writer: None,
                    readers: Vec::new(),
                },
            );
        }
        (self.objects.get_mut(&key).expect("just inserted"), first)
    }

    fn read_object(
        &mut self,
        time: usize,
        invocation: usize,
        access: &'a Access,
        object: &'a Object,
    ) -> bool {
        let nested = access
            .identity
            .objects
            .iter()
            .filter(|other| !std::ptr::eq(*other, object))
            .filter_map(|other| self.objects.get(&(other.type_name, other.key.as_str())))
            .map(|state| state.changed_at)
            .max()
            .unwrap_or(0);
        let (state, _) = self.object(time, object);
        let mut explained = true;
        if state.state != object.state {
            state.state = object.state;
            state.version += 1;
            // Neither a declared write nor a nested instance accounts for it.
            explained = nested > state.seen_at;
        }
        state.seen_at = time;
        state.readers.push(invocation);
        let (value, version, writer) = (state.value, state.version, state.writer);
        self.access(invocation, access, AccessMode::Read, value);
        let last = self.accesses.last_mut().expect("just added");
        last.version = Some(version);
        last.untraced = !explained;
        if let Some(writer) = writer {
            self.edge(
                writer,
                invocation,
                DataDependencyKind::ReadAfterWrite,
                value,
                true,
            );
        }
        explained
    }

    fn write_object(
        &mut self,
        time: usize,
        invocation: usize,
        access: &'a Access,
        object: &'a Object,
    ) {
        let (state, first) = self.object(time, object);
        if first || state.state != object.state {
            state.state = object.state;
            state.version += 1;
            state.changed_at = time;
        }
        state.seen_at = time;
        let (value, version) = (state.value, state.version);
        let writer = state.writer.replace(invocation);
        let readers = std::mem::take(&mut state.readers);
        self.access(invocation, access, AccessMode::Write, value);
        self.accesses.last_mut().expect("just added").version = Some(version);
        if let Some(writer) = writer {
            self.edge(
                writer,
                invocation,
                DataDependencyKind::WriteAfterWrite,
                value,
                true,
            );
        }
        for reader in readers {
            self.edge(
                reader,
                invocation,
                DataDependencyKind::WriteAfterRead,
                value,
                true,
            );
        }
    }

    /// Makes cell boundaries at both ends and fills the gaps between them.
    fn cells(&mut self, (start, end): (usize, usize)) {
        for at in [start, end] {
            let Some((_, cell)) = self.memory.range_mut(..at).next_back() else {
                continue;
            };
            if cell.end > at {
                let rest = cell.clone();
                cell.end = at;
                self.memory.insert(at, rest);
            }
        }
        let mut gaps = Vec::new();
        let mut next = start;
        for (&at, cell) in self.memory.range(start..end) {
            if at > next {
                gaps.push((next, at));
            }
            next = cell.end;
        }
        if next < end {
            gaps.push((next, end));
        }
        for (at, end) in gaps {
            let cell = Cell {
                end,
                writer: None,
                readers: Vec::new(),
            };
            self.memory.insert(at, cell);
        }
    }

    fn read_memory(&mut self, range: (usize, usize), touch: Touch, value: usize) {
        if range.0 >= range.1 {
            return;
        }
        self.cells(range);
        let mut writers = Vec::new();
        for cell in self
            .memory
            .range_mut(range.0..range.1)
            .map(|(_, cell)| cell)
        {
            writers.extend(cell.writer);
            if cell.readers.last().map(|last| last.invocation) != Some(touch.invocation) {
                cell.readers.push(touch);
            }
        }
        for writer in writers {
            if !(writer.tracked && touch.tracked) {
                let sure = writer.hash.is_some() && writer.hash == touch.hash;
                let kind = DataDependencyKind::ReadAfterWrite;
                self.edge(writer.invocation, touch.invocation, kind, value, sure);
            }
        }
    }

    /// `origin` is the telling content that the writer found there on entry.
    /// The same content at the same address proves that both used one place.
    fn write_memory(
        &mut self,
        range: (usize, usize),
        touch: Touch,
        origin: Option<u64>,
        value: usize,
    ) {
        if range.0 >= range.1 {
            return;
        }
        self.cells(range);
        let mut conflicts = Vec::new();
        for cell in self.memory.range(range.0..range.1).map(|(_, cell)| cell) {
            let writes = cell.writer.iter();
            let reads = cell.readers.iter();
            conflicts.extend(writes.map(|other| (*other, DataDependencyKind::WriteAfterWrite)));
            conflicts.extend(reads.map(|other| (*other, DataDependencyKind::WriteAfterRead)));
        }
        while let Some((&at, _)) = self.memory.range(range.0..range.1).next() {
            self.memory.remove(&at);
        }
        let cell = Cell {
            end: range.1,
            writer: Some(touch),
            readers: Vec::new(),
        };
        self.memory.insert(range.0, cell);
        for (other, kind) in conflicts {
            if !(other.tracked && touch.tracked) {
                let sure = origin.is_some() && other.hash == origin;
                self.edge(other.invocation, touch.invocation, kind, value, sure);
            }
        }
    }
}

fn touch(invocation: usize, access: &Access) -> Touch {
    let content = access.identity.content.as_ref();
    Touch {
        invocation,
        hash: content
            .filter(|content| !is_weak(content))
            .map(|content| content.hash),
        tracked: access.identity.tracked,
    }
}
