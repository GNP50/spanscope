//! One ordered stream of events, and the work that moves between streams.

use super::value::{fingerprint, Value};
use super::wire::{self, flag, kind, RECORD_SIZE};
use super::{count_cache, names};
use crate::dataflow::{Access, Content, Identity, Meter, Object, Record as Flow, NOWHERE};
use crate::host::Edge;
use crate::objects::{record_calls, Access as Accessed, FieldSite, Observed};
use crate::probe::{self, MemoProbe};
use crate::runtime::{
    descriptor_id, drop_records, lock, Attachment, GuardKind, Handle, LogicalContext, Reading,
    SpanDescriptor, Task, ThreadState,
};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// Asynchronous calls, spawns, and attachments open at once.
const MAX_OPEN: usize = 1 << 20;
/// Values longer than this are cut, like in Rust.
const MAX_TEXT: usize = 120;

/// One record.
#[derive(Clone, Copy)]
struct Event<'a> {
    kind: u8,
    flags: u8,
    site: u32,
    call: u64,
    value: u64,
    at: u64,
    payload: Option<&'a [u8]>,
}

impl Event<'_> {
    fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
}

/// The time that the current event carries.
#[derive(Default)]
struct Clock {
    now: Cell<u64>,
    processor: Cell<Option<Reading>>,
}

impl Edge for Clock {
    #[inline]
    fn now(&self) -> u64 {
        self.now.get()
    }

    fn processor(&self) -> Option<Reading> {
        self.processor.get()
    }
}

/// What was recorded about a call besides its times.
#[derive(Default)]
struct Data {
    /// Fingerprint of the arguments; the inner option is empty if they are unobservable.
    arguments: Option<Option<u64>>,
    result: Option<u64>,
    text: Option<String>,
    before: Vec<Observed>,
    after: Vec<Observed>,
    /// Single accesses to fields, and how often each happened.
    accesses: (Vec<FieldSite>, Vec<AtomicU64>),
}

/// Places in the code that one call may report as having accessed a field.
const MAX_ACCESSES: usize = 4096;

enum Stay {
    /// A synchronous call.
    Call {
        guard: GuardKind,
        descriptor: &'static SpanDescriptor,
        /// Its parent was installed for it alone.
        borrowed: bool,
    },
    /// An asynchronous call runs.
    Poll,
    /// Work of a spawn runs. The parent of its calls is the span that spawned it.
    Attached { attachment: u64, timed: bool },
}

struct Open {
    /// Parent that calls started now name.
    id: u64,
    since: u64,
    stay: Stay,
    data: Option<Box<Data>>,
}

struct Stream {
    state: ThreadState<Clock>,
    open: Vec<Open>,
    sites: Vec<&'static SpanDescriptor>,
    flow: Option<Flow>,
}

/// What one package buffer carries. Its own stream begins with the first event of it, so
/// that a track which only carries other streams is no thread.
pub(super) struct Track {
    name: Option<String>,
    stream: Option<Stream>,
}

impl Track {
    pub(super) fn new(name: Option<String>) -> Self {
        Self { name, stream: None }
    }

    pub(super) fn id(&self) -> Option<u32> {
        self.stream.as_ref().map(Stream::id)
    }

    pub(super) fn close(&mut self) {
        if let Some(stream) = &mut self.stream {
            stream.close();
        }
    }

    fn stream(&mut self) -> &mut Stream {
        self.stream
            .get_or_insert_with(|| Stream::new(self.name.take()))
    }
}

struct OpenTask {
    task: Task,
    descriptor: &'static SpanDescriptor,
    data: Box<Data>,
}

struct Spawn {
    handle: Handle,
    /// Span that started the work.
    parent: u64,
}

/// What several streams may touch.
#[derive(Default)]
struct Shared {
    tasks: HashMap<u64, OpenTask>,
    spawns: HashMap<u64, Spawn>,
    attachments: HashMap<u64, (Attachment, u64)>,
    streams: HashMap<u64, Box<Stream>>,
    /// Ended streams by their latest time. A later stream continues as the same thread.
    idle: BTreeMap<(u64, u32), Box<Stream>>,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
static PROBES: Mutex<BTreeMap<u32, &'static MemoProbe>> = Mutex::new(BTreeMap::new());

fn shared<R>(work: impl FnOnce(&mut Shared) -> R) -> R {
    work(lock(&SHARED).get_or_insert_with(Shared::default))
}

/// Splits a block into records, whose clock started at `origin`. Returns the latest time.
pub(super) fn read(track: &mut Track, block: &[u8], origin: u64) -> u64 {
    let mut other: Option<(u64, Box<Stream>)> = None;
    let (mut rest, mut latest) = (block, 0);
    while let Some((record, tail)) = rest.split_first_chunk::<RECORD_SIZE>() {
        rest = tail;
        let eight = |at: usize| {
            let bytes = record[at..at + 8].try_into().expect("eight bytes");
            u64::from_le_bytes(bytes)
        };
        let mut event = Event {
            kind: record[0],
            flags: record[1],
            site: u32::from_le_bytes(record[4..8].try_into().expect("four bytes")),
            call: eight(8),
            value: eight(16),
            at: eight(24).saturating_sub(origin),
            payload: None,
        };
        if event.has(flag::PAYLOAD) {
            let taken = usize::try_from(event.value).ok().and_then(|length| {
                let padded = length.checked_next_multiple_of(RECORD_SIZE)?;
                let (payload, tail) = rest.split_at_checked(padded)?;
                Some((&payload[..length], tail))
            });
            let Some((payload, tail)) = taken else {
                // Where the next record starts is unknown.
                drop_records(1 + (rest.len() / RECORD_SIZE) as u64);
                rest = &[];
                break;
            };
            event.payload = Some(payload);
            rest = tail;
        }
        if event.kind == kind::ACCESS {
            // It says where, not when.
            event.at = eight(24);
        }
        latest = latest.max(if event.kind == kind::ACCESS {
            0
        } else {
            event.at
        });
        if event.kind == kind::STREAM {
            if let Some((id, stream)) = other.take() {
                shared(|shared| shared.streams.insert(id, stream));
            }
            other = switch(&event);
            continue;
        }
        let stream = match &mut other {
            Some((_, stream)) => stream,
            // Caches belong to no thread.
            None if event.kind == kind::MEMO => {
                if count_cache(event.site, event.call, event.value).is_none() {
                    drop_records(1);
                }
                continue;
            }
            None => track.stream(),
        };
        if stream.handle(&event).is_none() {
            drop_records(1);
        }
    }
    if !rest.is_empty() {
        drop_records(1);
    }
    if let Some((id, stream)) = other {
        shared(|shared| shared.streams.insert(id, stream));
    }
    latest
}

/// The stream that the next records belong to, or `None` for the track itself.
fn switch(event: &Event<'_>) -> Option<(u64, Box<Stream>)> {
    if event.call == 0 {
        return None;
    }
    let known = shared(|shared| shared.streams.remove(&event.call));
    if event.has(flag::LAST) {
        if let Some(mut stream) = known {
            stream.abandon();
            let key = (stream.state.latest(), stream.id());
            shared(|shared| shared.idle.insert(key, stream));
        }
        return None;
    }
    let stream = known
        .or_else(|| {
            shared(|shared| {
                let key = *shared.idle.range(..(event.at, 0)).next_back()?.0;
                shared.idle.remove(&key)
            })
        })
        .unwrap_or_else(|| Box::new(Stream::new(None)));
    Some((event.call, stream))
}

impl Stream {
    fn new(name: Option<String>) -> Self {
        Self {
            state: ThreadState::new(Clock::default(), name, super::cost().into()),
            open: Vec::new(),
            sites: Vec::new(),
            flow: None,
        }
    }

    fn id(&self) -> u32 {
        self.state.id()
    }

    /// Ends whatever is still open.
    fn abandon(&mut self) {
        drop_records(self.open.len() as u64);
        while let Some(open) = self.open.pop() {
            self.leave(open, true);
        }
    }

    fn close(&mut self) {
        self.abandon();
        self.state.close();
    }

    fn site(&mut self, id: u32) -> Option<&'static SpanDescriptor> {
        if id as usize >= self.sites.len() {
            names::update_sites(&mut self.sites);
        }
        self.sites.get(id as usize).copied()
    }

    /// Installs the parent `id` unless it is the innermost open call. Returns whether
    /// it did, or `None` if nobody knows that parent; the context is empty then.
    fn adopt(&mut self, id: u64) -> (bool, bool) {
        if self.open.last().map_or(0, |open| open.id) == id {
            return (false, true);
        }
        let context = if id == 0 {
            Some(LogicalContext::default())
        } else {
            self.context_of(id)
        };
        let known = context.is_some();
        self.state.borrow(context.unwrap_or_default());
        (true, known)
    }

    fn context_of(&self, id: u64) -> Option<LogicalContext> {
        let here = self.open.iter().rev().find(|open| open.id == id);
        match here.map(|open| &open.stay) {
            Some(Stay::Call { guard, .. }) => match guard {
                GuardKind::Active(frame) => self.state.context_of(*frame),
                GuardKind::Suppressed | GuardKind::Inactive => Some(LogicalContext::suppressed()),
            },
            Some(Stay::Attached { attachment, .. }) => shared(|shared| {
                let (attachment, _) = shared.attachments.get(attachment)?;
                Some(attachment.context())
            }),
            Some(Stay::Poll) | None => shared(|shared| Some(shared.tasks.get(&id)?.task.context())),
        }
    }

    /// Runs `work` as if inside call `id`.
    fn inside<R>(&mut self, id: u64, work: impl FnOnce(&mut Self) -> R) -> Option<R> {
        let (borrowed, known) = self.adopt(id);
        let result = work(self);
        if borrowed {
            self.state.give_back(None);
        }
        known.then_some(result)
    }

    /// Applies one event. `None` if it makes no sense.
    fn handle(&mut self, event: &Event<'_>) -> Option<()> {
        // It carries no time, so that a package need not read a clock for it.
        if event.kind == kind::ALLOCATED {
            super::COUNTED.store(true, Ordering::Relaxed);
            let bytes = (!event.has(flag::DETACHED)).then_some(event.value);
            self.state.count_allocated(bytes);
            return Some(());
        }
        if event.kind == kind::ACCESS {
            return self.access(event);
        }
        self.state.edge().now.set(event.at);
        match event.kind {
            kind::START if event.has(flag::ASYNC) => self.start_task(event),
            kind::START => self.start(event),
            kind::END => self.end(event),
            kind::RESUME => self.resume(event),
            kind::SUSPEND => self.suspend(event),
            kind::SIZE => {
                let innermost = self.open.last()?;
                let is_call = matches!(innermost.stay, Stay::Call { .. });
                (innermost.id == event.call && is_call).then(|| self.state.size(event.value))
            }
            kind::METRIC => {
                let name = names::name(event.site)?;
                let value = f64::from_bits(event.value);
                self.inside(event.call, |stream| stream.state.metric(name, value))
            }
            kind::ATTRIBUTE => {
                let name = names::name(event.site)?;
                let text = String::from_utf8_lossy(event.payload?).into_owned();
                self.inside(event.call, |stream| stream.state.attribute(name, text))
            }
            kind::OUTCOME => {
                let text = String::from_utf8_lossy(event.payload?).into_owned();
                self.inside(event.call, |stream| stream.state.outcome(text))
            }
            kind::OVERHEAD => {
                self.state.absorb_time(event.value, event.value);
                Some(())
            }
            kind::PROCESSOR => {
                self.state.edge().processor.set(Some(Reading {
                    now_ns: event.at,
                    cpu_ns: event.value,
                }));
                Some(())
            }
            kind::SPAWN => {
                let handle = self.inside(event.value, |stream| stream.state.propagate())?;
                let spawn = Spawn {
                    handle,
                    parent: event.value,
                };
                shared(|shared| {
                    let room = shared.spawns.len() < MAX_OPEN;
                    room.then(|| shared.spawns.insert(event.call, spawn))
                })
                .map(|_| ())
            }
            kind::JOIN => shared(|shared| {
                self.state.join(&shared.spawns.get(&event.call)?.handle);
                Some(())
            }),
            kind::RELEASE => shared(|shared| shared.spawns.remove(&event.call)).map(|_| ()),
            kind::ATTACH => self.attach(event),
            kind::DETACH => {
                let innermost = self.open.last()?;
                let Stay::Attached { attachment, timed } = innermost.stay else {
                    return None;
                };
                if attachment != event.call {
                    return None;
                }
                let since = innermost.since;
                self.open.pop();
                self.detach(attachment, timed, since, event.has(flag::LAST))
            }
            kind::MEMO => count_cache(event.site, event.call, event.value),
            kind::PROBE_ARGUMENTS => {
                let print = event.payload.map(fingerprint);
                self.data(event.call, |data| data.arguments = Some(print))
            }
            kind::PROBE_RESULT => {
                let print = event.payload.map(fingerprint);
                self.data(event.call, |data| data.result = print)
            }
            kind::PROBE_TEXT => {
                let text = String::from_utf8_lossy(event.payload?).into_owned();
                self.data(event.call, |data| data.text = Some(shortened(text)))
            }
            kind::TRACK => {
                let value = Value::decode(event.payload?)?;
                let observed = Observed::from_value(&value)?;
                self.data(event.call, |data| {
                    if event.has(flag::EXIT) {
                        data.after.push(observed);
                    } else {
                        data.before.push(observed);
                    }
                })
            }
            kind::FLOW => self.flow(event),
            _ => None,
        }
    }

    fn start(&mut self, event: &Event<'_>) -> Option<()> {
        let descriptor = self.site(event.site)?;
        let (borrowed, known) = self.adopt(event.value);
        self.state.name_next(event.call);
        let guard = self.state.enter(descriptor, event.has(flag::ROOT));
        self.open.push(Open {
            id: event.call,
            since: event.at,
            stay: Stay::Call {
                guard,
                descriptor,
                borrowed,
            },
            data: None,
        });
        known.then_some(())
    }

    fn start_task(&mut self, event: &Event<'_>) -> Option<()> {
        let descriptor = self.site(event.site)?;
        let mut task = self.inside(event.value, |stream| {
            stream.state.name_next(event.call);
            stream.state.start_task(descriptor, event.has(flag::ROOT))
        });
        if task.is_none() {
            // An unknown parent was counted; the call itself is still worth keeping.
            drop_records(1);
            task = self.inside(0, |stream| {
                stream.state.name_next(event.call);
                stream.state.start_task(descriptor, event.has(flag::ROOT))
            });
        }
        let mut task = task?;
        if event.has(flag::DETACHED) {
            task.detach();
        }
        let open = OpenTask {
            task,
            descriptor,
            data: Box::default(),
        };
        let refused = shared(|shared| {
            if shared.tasks.len() >= MAX_OPEN {
                return Some(open);
            }
            shared.tasks.insert(event.call, open)
        });
        match refused {
            Some(open) => {
                self.state.finish_task(open.task, true);
                None
            }
            None => Some(()),
        }
    }

    fn end(&mut self, event: &Event<'_>) -> Option<()> {
        let cancelled = event.has(flag::CANCELLED);
        let position = self
            .open
            .iter()
            .rposition(|open| open.id == event.call && matches!(open.stay, Stay::Call { .. }));
        if let Some(position) = position {
            let open = self.open.remove(position);
            self.leave(open, cancelled);
            return Some(());
        }
        let open = shared(|shared| shared.tasks.remove(&event.call))?;
        if open.task.is_observed() {
            let times = open.task.elapsed(event.at);
            report(open.descriptor, &open.data, times, event.at);
        }
        self.state.finish_task(open.task, cancelled);
        Some(())
    }

    /// Ends one stay on this stream.
    fn leave(&mut self, open: Open, cancelled: bool) {
        match open.stay {
            Stay::Call {
                guard,
                descriptor,
                borrowed,
            } => {
                if let (Some(data), GuardKind::Active(frame)) = (&open.data, &guard) {
                    if let Some(times) = self.state.elapsed(*frame) {
                        report(descriptor, data, times, self.state.edge().now());
                    }
                }
                self.state.exit(&guard, cancelled);
                if borrowed {
                    self.state.give_back(None);
                }
            }
            Stay::Poll => {
                self.stop(open.id, open.since);
            }
            Stay::Attached { attachment, timed } => {
                self.detach(attachment, timed, open.since, true);
            }
        }
    }

    fn resume(&mut self, event: &Event<'_>) -> Option<()> {
        shared(|shared| {
            let task = &mut shared.tasks.get_mut(&event.call)?.task;
            if task.is_detached() {
                self.state.borrow(task.context());
            } else {
                task.count_poll();
                self.state.begin_poll(task);
            }
            Some(())
        })?;
        self.open.push(Open {
            id: event.call,
            since: event.at,
            stay: Stay::Poll,
            data: None,
        });
        Some(())
    }

    fn suspend(&mut self, event: &Event<'_>) -> Option<()> {
        let innermost = self.open.last()?;
        if innermost.id != event.call || !matches!(innermost.stay, Stay::Poll) {
            return None;
        }
        let since = innermost.since;
        self.open.pop();
        self.stop(event.call, since)
    }

    fn stop(&mut self, call: u64, since: u64) -> Option<()> {
        let elapsed = self.state.edge().now().saturating_sub(since);
        shared(|shared| {
            let Some(open) = shared.tasks.get_mut(&call) else {
                // It ended while it ran.
                self.state.give_back(Some(elapsed));
                return None;
            };
            if open.task.is_detached() {
                self.state.give_back(Some(elapsed));
            } else {
                open.task.polled(&self.state.end_poll(elapsed, false));
            }
            Some(())
        })
    }

    fn attach(&mut self, event: &Event<'_>) -> Option<()> {
        let timed = event.has(flag::ASYNC);
        let parent = shared(|shared| {
            if !shared.attachments.contains_key(&event.call) {
                let spawn = shared.spawns.get(&event.value)?;
                let attachment = (spawn.handle.attachment(), spawn.parent);
                if shared.attachments.len() >= MAX_OPEN {
                    return None;
                }
                shared.attachments.insert(event.call, attachment);
            }
            let (attachment, parent) = &shared.attachments[&event.call];
            if timed {
                self.state.begin_attached(attachment);
            } else {
                self.state.attach(attachment);
            }
            Some(*parent)
        })?;
        self.open.push(Open {
            id: parent,
            since: event.at,
            stay: Stay::Attached {
                attachment: event.call,
                timed,
            },
            data: None,
        });
        Some(())
    }

    fn detach(&mut self, id: u64, timed: bool, since: u64, last: bool) -> Option<()> {
        let elapsed = self.state.edge().now().saturating_sub(since);
        shared(|shared| {
            let (attachment, _) = shared.attachments.get(&id)?;
            if timed {
                attachment.polled(&self.state.end_poll(elapsed, last));
            } else {
                self.state.detach(attachment);
            }
            if last {
                shared.attachments.remove(&id);
            }
            Some(())
        })
    }

    /// Adds to what is known about an open call.
    fn data(&mut self, id: u64, add: impl FnOnce(&mut Data)) -> Option<()> {
        let open = self
            .open
            .iter_mut()
            .rev()
            .find(|open| open.id == id && matches!(open.stay, Stay::Call { .. }));
        if let Some(open) = open {
            add(open.data.get_or_insert_with(Box::default));
            return Some(());
        }
        shared(|shared| {
            add(&mut shared.tasks.get_mut(&id)?.data);
            Some(())
        })
    }

    fn access(&mut self, event: &Event<'_>) -> Option<()> {
        let how = match event.at >> 48 {
            wire::access::READ => Accessed::Read,
            wire::access::WRITE => Accessed::Write,
            wire::access::CALL => Accessed::Call,
            _ => return None,
        };
        let argument = usize::from((event.at >> 32) as u16);
        let site = FieldSite::new(argument, names::name(event.site)?, how, event.at as u32);
        let count = AtomicU64::new(event.value);
        let mut kept = false;
        self.data(event.call, |data| {
            let (sites, counts) = &mut data.accesses;
            if sites.len() < MAX_ACCESSES {
                sites.push(site);
                counts.push(count);
                kept = true;
            }
        })?;
        kept.then_some(())
    }

    fn flow(&mut self, event: &Event<'_>) -> Option<()> {
        let access = access(names::name(event.site)?, event.payload?);
        let exit = event.has(flag::EXIT);
        self.inside(event.call, |stream| {
            let Some(invocation) = stream.state.observed_invocation() else {
                stream.flow = None;
                return Some(());
            };
            let other = |flow: &Flow| flow.invocation != invocation || flow.exit != exit;
            if stream.flow.as_ref().is_none_or(other) {
                let start_ns = stream.state.evidence_now();
                stream.flow = Some(Flow {
                    invocation,
                    thread: stream.state.id(),
                    start_ns,
                    end_ns: start_ns,
                    exit,
                    accesses: Vec::new(),
                });
            }
            let known = access.is_some();
            if let (Some(flow), Some(access)) = (&mut stream.flow, access) {
                flow.accesses.push(access);
            }
            if !event.has(flag::MORE) {
                if let Some(flow) = stream.flow.take() {
                    stream.state.record_flow(flow);
                }
            }
            known.then_some(())
        })?
    }
}

fn shortened(mut text: String) -> String {
    if text.len() > MAX_TEXT {
        let mut end = MAX_TEXT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push('…');
    }
    text
}

/// Hands over what was recorded about a finished call.
fn report(descriptor: &'static SpanDescriptor, data: &Data, times: (u64, u64), now: u64) {
    let span = descriptor_id(descriptor);
    if let (Some(arguments), Some(span)) = (data.arguments, span) {
        let probe = *lock(&PROBES).entry(span).or_insert_with(|| {
            let results = data.result.is_some();
            Box::leak(Box::new(MemoProbe::new(descriptor, results)))
        });
        match arguments {
            Some(arguments) => {
                if let Some(text) = &data.text {
                    probe::value(probe, arguments, || text.clone());
                }
                probe::observe(probe, times, arguments, data.result);
            }
            None => probe::unobservable(probe, times),
        }
    }
    if let (Some(span), false) = (span, data.after.is_empty()) {
        let (sites, counts) = &data.accesses;
        record_calls(span, now, sites, counts, &data.before, &data.after);
    }
}

/// Reads `(type name, address, size, value)`.
fn access(name: &'static str, payload: &[u8]) -> Option<Access> {
    let Value::List(parts) = Value::decode(payload)? else {
        return None;
    };
    let [Value::Text(type_name), address, size, value] = &parts[..] else {
        return None;
    };
    let mut region = NOWHERE;
    if let Value::Address(start) = address {
        let start = usize::try_from(*start).ok()?;
        let size = usize::try_from(size.as_integer()?).ok()?;
        region[0] = (start, start.checked_add(size)?);
    }
    let mut objects = Vec::new();
    find_objects(value, &mut objects)?;
    let tracked = matches!(value, Value::Object { key, .. } if key.as_key().is_some());
    let content = (!tracked && !value.is_unobservable()).then(|| {
        let mut meter = Meter::default();
        value.data(&mut meter);
        Content {
            // Two types with the same data are different values.
            hash: fingerprint(payload_of(payload, type_name)),
            ..meter.content()
        }
    });
    Some(Access {
        name,
        identity: Identity {
            type_name: names::keep(type_name)?,
            tracked,
            objects,
            content,
        },
        region,
    })
}

/// The value itself: what follows the count, the type name, the address and the size.
fn payload_of<'a>(payload: &'a [u8], type_name: &str) -> &'a [u8] {
    use super::wire::tag;
    let mut at = 1 + 4 + 1 + 4 + type_name.len();
    // The address, then the size, each a null or a fixed form.
    for _ in 0..2 {
        at += match payload.get(at) {
            Some(&tag::ADDRESS) => 9,
            Some(&tag::INTEGER) => {
                let length = payload.get(at + 1..at + 5);
                let length = length.and_then(|bytes| bytes.try_into().ok());
                5 + u32::from_le_bytes(length.unwrap_or_default()) as usize
            }
            _ => 1,
        };
    }
    payload.get(at..).unwrap_or_default()
}

/// Objects with an identity, outermost first.
fn find_objects(value: &Value<'_>, found: &mut Vec<Object>) -> Option<()> {
    match value {
        Value::Object {
            type_name,
            key,
            fields,
        } => {
            if let Some(key) = key.as_key() {
                let mut meter = Meter::default();
                value.data(&mut meter);
                found.push(Object {
                    type_name: names::keep(type_name)?,
                    key,
                    state: meter.content().hash,
                });
            }
            for (_, field) in fields {
                find_objects(field, found)?;
            }
        }
        Value::List(items) | Value::Tuple(items) => {
            for item in items {
                find_objects(item, found)?;
            }
        }
        Value::Map(entries) => {
            for (_, item) in entries {
                find_objects(item, found)?;
            }
        }
        _ => {}
    }
    Some(())
}
