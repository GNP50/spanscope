//! The state machine of spans: one [`ThreadState`] for each stream of calls.

mod activity;
mod cost;

use crate::evidence::Event;
use crate::growth::Sizes;
use crate::host::{host, Edge, Quiet};
use crate::stats::{Memory, Stats};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError};
use std::time::{SystemTime, UNIX_EPOCH};

const UNREGISTERED: u32 = u32::MAX;
const ROOT_EVIDENCE_LIMIT: usize = 4096;
/// Spawns, joins, attachments, and polls kept for one root.
const ROOT_EVENT_LIMIT: usize = 4 * ROOT_EVIDENCE_LIMIT;
/// Longest distinguished chain. Deeper calls are counted at this depth.
pub(crate) const MAX_CHAIN_DEPTH: u32 = 1024;
/// Distinct chains of one process. Calls on further chains are dropped.
const MAX_CHAINS: usize = 1 << 18;
/// Approximate bytes kept for completed roots, and separately for open ones.
const ROOT_BYTES_LIMIT: usize = 32 << 20;

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.try_lock() {
        Ok(guard) => return guard,
        Err(TryLockError::Poisoned(poisoned)) => return poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => {}
    }
    // Waiting for the profiler is no wait of the program.
    let _quiet = Quiet::new();
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Static identity for one instrumented call site.
pub struct SpanDescriptor {
    /// Span's display name.
    pub name: &'static str,
    /// Source file.
    pub file: &'static str,
    /// Source line.
    pub line: u32,
    /// Static tags.
    pub tags: &'static [&'static str],
    /// Name of the traced function in the source, empty for a manual span.
    function: &'static str,
    /// Compiler options of the crate it was expanded in, separated by spaces.
    options: &'static str,
    id: AtomicU32,
    symbol: Option<LazySymbol>,
}

/// Name and location of a call site known only by its code address.
#[derive(Clone, Copy, Debug)]
pub struct Symbol {
    /// Display name.
    pub name: &'static str,
    /// Source file, empty when unknown.
    pub file: &'static str,
    /// Source line, zero when unknown.
    pub line: u32,
}

struct LazySymbol {
    address: usize,
    resolve: fn(usize) -> Symbol,
    resolved: OnceLock<Symbol>,
}

impl SpanDescriptor {
    /// Creates a descriptor in static storage without allocating.
    pub const fn new(
        name: &'static str,
        file: &'static str,
        line: u32,
        tags: &'static [&'static str],
    ) -> Self {
        Self {
            name,
            file,
            line,
            tags,
            function: "",
            options: "",
            id: AtomicU32::new(UNREGISTERED),
            symbol: None,
        }
    }

    /// Remembers which function the span covers, whatever its display name.
    pub const fn of_function(mut self, function: &'static str) -> Self {
        self.function = function;
        self
    }

    /// Remembers the compiler options that decide how fast the function is.
    pub const fn compiled_with(mut self, options: &'static str) -> Self {
        self.options = options;
        self
    }

    /// A descriptor that is never registered.
    const fn with_id(id: u32) -> Self {
        let mut descriptor = Self::new("", "", 0, &[]);
        descriptor.id = AtomicU32::new(id);
        descriptor
    }

    /// Creates a descriptor for the function at `address`. `resolve` runs at the
    /// first snapshot, so reading debug information is not charged to a span.
    pub fn for_address(address: usize, resolve: fn(usize) -> Symbol) -> Self {
        Self {
            symbol: Some(LazySymbol {
                address,
                resolve,
                resolved: OnceLock::new(),
            }),
            ..Self::new("", "", 0, &[])
        }
    }

    fn symbol(&self) -> Symbol {
        match &self.symbol {
            Some(lazy) => *lazy.resolved.get_or_init(|| (lazy.resolve)(lazy.address)),
            None => Symbol {
                name: self.name,
                file: self.file,
                line: self.line,
            },
        }
    }

    fn id(&'static self, registry: &Registry) -> Option<u32> {
        let cached = self.id.load(Ordering::Acquire);
        if cached != UNREGISTERED {
            return Some(cached);
        }
        let mut descriptors = lock(&registry.descriptors);
        let cached = self.id.load(Ordering::Relaxed);
        if cached != UNREGISTERED {
            return Some(cached);
        }
        let id = u32::try_from(descriptors.len()).ok()?;
        if id == UNREGISTERED {
            return None;
        }
        descriptors.push(self);
        self.id.store(id, Ordering::Release);
        Some(id)
    }
}

#[derive(Clone, Copy, Debug)]
struct ChainNode {
    parent: Option<u32>,
    span: u32,
    depth: u32,
}

/// Every observed chain of the process, so that one ID names a path on all
/// threads and in all roots without copying it.
#[derive(Default)]
struct ChainTable {
    nodes: Vec<ChainNode>,
    intern: HashMap<(Option<u32>, u32), u32>,
}

impl ChainTable {
    fn child(&mut self, mut parent: Option<u32>, span: u32) -> Option<u32> {
        let mut depth = 1;
        if let Some(id) = parent {
            let node = self.nodes[id as usize];
            if node.depth >= MAX_CHAIN_DEPTH {
                // Unbounded recursion would need quadratic space for its paths:
                // past the limit, calls become siblings of the last level.
                parent = node.parent;
                depth = node.depth;
            } else {
                depth = node.depth + 1;
            }
        }
        if let Some(chain) = self.intern.get(&(parent, span)) {
            return Some(*chain);
        }
        if self.nodes.len() >= MAX_CHAINS {
            return None;
        }
        let chain = u32::try_from(self.nodes.len()).ok()?;
        self.nodes.push(ChainNode {
            parent,
            span,
            depth,
        });
        self.intern.insert((parent, span), chain);
        Some(chain)
    }
}

#[derive(Clone, Copy, Debug)]
struct Observation {
    chain: u32,
    duration_ns: u64,
    self_ns: u64,
    /// Estimated profiler time inside `duration_ns`.
    overhead_ns: u64,
    cancelled: bool,
    active_ns: u64,
    polls: u64,
    detached: bool,
    memory: Memory,
}

#[derive(Default)]
struct Published {
    stats: HashMap<u32, Stats>,
    /// By chain, for calls that declared the size of their input.
    sizes: HashMap<u32, Sizes>,
    #[cfg(feature = "io-tracker")]
    io: HashMap<u32, crate::io::Calls>,
    busy_ns: u64,
    exited: bool,
}

impl Published {
    fn observe(&mut self, observation: &Observation) {
        let stats = self.stats.entry(observation.chain).or_default();
        stats.observe(
            observation.duration_ns,
            observation.self_ns,
            observation.cancelled,
        );
        stats.overhead_ns = stats.overhead_ns.saturating_add(observation.overhead_ns);
        stats.active_ns = stats.active_ns.saturating_add(observation.active_ns);
        stats.polls = stats.polls.saturating_add(observation.polls);
        stats.detached |= observation.detached;
        stats.observe_memory(&observation.memory);
    }
}

struct Slot {
    id: u32,
    name: Option<String>,
    /// Whether a call is open on the thread.
    active: AtomicBool,
    /// Every completed call, added as it ends: a thread that then sleeps or never
    /// exits hides nothing. Only a snapshot ever competes for this lock.
    published: Mutex<Published>,
}

impl Slot {
    fn new(id: u32, name: Option<String>) -> Self {
        Self {
            id,
            name,
            active: AtomicBool::new(false),
            published: Mutex::new(Published::default()),
        }
    }
}

struct Registry {
    started_at: SystemTime,
    descriptors: Mutex<Vec<&'static SpanDescriptor>>,
    slots: Mutex<Vec<Arc<Slot>>>,
    chains: Mutex<ChainTable>,
    roots: Mutex<RetainedRoots>,
    open_root_bytes: AtomicUsize,
    /// Processor time while at least one root is open.
    activity: activity::Activity,
    next_root: AtomicU64,
    /// Identifies propagation handles and attachments.
    next_link: AtomicU64,
    sampled_out: AtomicU64,
    evicted_roots: AtomicU64,
    dropped: AtomicU64,
    sample_rate_bits: AtomicU64,
    max_roots: usize,
    run_id: u64,
}

static REGISTRY: OnceLock<Registry> = OnceLock::new();

fn registry() -> &'static Registry {
    if let Some(registry) = REGISTRY.get() {
        return registry;
    }
    let _initialization = crate::config::initialization_lock();
    REGISTRY.get_or_init(|| {
        let sample_rate = crate::config::configured()
            .map(|config| config.sample_rate)
            .unwrap_or_else(|| {
                std::env::var("SPANSCOPE_SAMPLE_RATE")
                    .ok()
                    .and_then(|value| value.parse::<f64>().ok())
                    .filter(|value| value.is_finite() && (0.0..=1.0).contains(value))
                    .unwrap_or(1.0)
            });
        let max_roots = crate::config::configured()
            .map(|config| config.max_roots)
            .unwrap_or_else(|| {
                std::env::var("SPANSCOPE_MAX_ROOTS")
                    .ok()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(10_000)
            });
        let run_id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0)
            ^ u64::from(std::process::id());
        // The clock of the host starts with the collection.
        (host().now)();
        Registry {
            started_at: SystemTime::now(),
            descriptors: Mutex::new(Vec::new()),
            slots: Mutex::new(Vec::new()),
            chains: Mutex::new(ChainTable::default()),
            roots: Mutex::new(RetainedRoots::default()),
            open_root_bytes: AtomicUsize::new(0),
            activity: activity::Activity::default(),
            next_root: AtomicU64::new(1),
            next_link: AtomicU64::new(1),
            sampled_out: AtomicU64::new(0),
            evicted_roots: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            sample_rate_bits: AtomicU64::new(sample_rate.to_bits()),
            max_roots,
            run_id,
        }
    })
}

pub(crate) fn is_initialized() -> bool {
    REGISTRY.get().is_some()
}

/// Snapshot-local ID of a descriptor, registering it if needed.
pub fn descriptor_id(descriptor: &'static SpanDescriptor) -> Option<u32> {
    descriptor.id(registry())
}

#[derive(Clone)]
struct RootRecord {
    uid: String,
    span: u32,
    thread: u32,
    start_ns: u64,
    duration_ns: u64,
    metrics: BTreeMap<String, f64>,
    attributes: BTreeMap<String, String>,
    outcome: Option<String>,
    chains: HashMap<u32, RootChain>,
    cancelled: bool,
    incomplete: bool,
    rss_entry_kb: u64,
    rss_exit_kb: u64,
    memory: Memory,
    /// The root's own invocation.
    invocation: u64,
    invocations: Arc<Vec<Interval>>,
    events: Arc<Vec<Event>>,
    evidence_lost: bool,
    evidence_truncated: bool,
    #[cfg(feature = "dataflow")]
    flow: Arc<crate::dataflow::Log>,
}

impl RootRecord {
    fn evidence_bytes(&self) -> usize {
        #[cfg(feature = "dataflow")]
        let flow = self.flow.bytes;
        #[cfg(not(feature = "dataflow"))]
        let flow = 0;
        self.invocations.len() * size_of::<Interval>()
            + self.events.len() * size_of::<Event>()
            + flow
    }

    fn release_evidence(&mut self) {
        self.invocations = Arc::default();
        self.events = Arc::default();
        #[cfg(feature = "dataflow")]
        Arc::make_mut(&mut self.flow).release();
        self.evidence_truncated = true;
    }

    fn bytes(&self) -> usize {
        let text = |map: &BTreeMap<String, String>| {
            map.iter()
                .map(|(name, value)| name.len() + value.len() + 2 * size_of::<String>())
                .sum::<usize>()
        };
        size_of::<Self>()
            + self.evidence_bytes()
            + self.chains.len() * ROOT_CHAIN_BYTES
            + self.metrics.len() * (size_of::<String>() + size_of::<f64>())
            + text(&self.attributes)
    }
}

/// Completed roots, oldest first, within a count and a byte budget.
#[derive(Default)]
struct RetainedRoots {
    records: VecDeque<Arc<RootRecord>>,
    bytes: usize,
    /// Leading records whose evidence was already released.
    released: usize,
}

impl RetainedRoots {
    /// Adds a root and returns how many had to be evicted. Old evidence goes
    /// first, then whole old roots; both losses are visible in the profile.
    fn push(&mut self, record: RootRecord, max_roots: usize, max_bytes: usize) -> u64 {
        if max_roots == 0 {
            return 1;
        }
        let mut evicted = 0;
        while self.records.len() >= max_roots {
            self.evict();
            evicted += 1;
        }
        self.bytes += record.bytes();
        self.records.push_back(Arc::new(record));
        while self.bytes > max_bytes && self.released + 1 < self.records.len() {
            let record = &mut self.records[self.released];
            if !record.invocations.is_empty() {
                self.bytes -= record.evidence_bytes();
                Arc::make_mut(record).release_evidence();
            }
            self.released += 1;
        }
        while self.bytes > max_bytes && self.records.len() > 1 {
            self.evict();
            evicted += 1;
        }
        evicted
    }

    fn evict(&mut self) {
        if let Some(record) = self.records.pop_front() {
            self.bytes -= record.bytes();
            self.released = self.released.saturating_sub(1);
        }
    }
}

#[derive(Clone, Default)]
struct RootChain {
    calls: u64,
    total_ns: u64,
    self_ns: u64,
}

/// One invocation interval, with its path as a chain ID.
#[derive(Clone, Copy)]
struct Interval {
    id: u64,
    parent: Option<u64>,
    chain: u32,
    thread: u32,
    start_ns: u64,
    end_ns: u64,
}

const ROOT_CHAIN_BYTES: usize = size_of::<(u32, RootChain)>();

struct RootState {
    uid: String,
    span: u32,
    thread: u32,
    start_ns: u64,
    rss_entry_kb: u64,
    metrics: BTreeMap<String, f64>,
    attributes: BTreeMap<String, String>,
    outcome: Option<String>,
    chains: HashMap<u32, RootChain>,
    attachments: u64,
    handles: u64,
    closed: bool,
    invocation: u64,
    invocations: Vec<Interval>,
    events: Vec<Event>,
    /// An invocation or its nesting could not be recorded.
    evidence_lost: bool,
    evidence_truncated: bool,
    #[cfg(feature = "dataflow")]
    flow: crate::dataflow::Log,
    /// This root's share of `Registry::open_root_bytes`.
    open_bytes: usize,
}

impl RootState {
    /// Reserves space for one more entry, unless open roots are over budget.
    fn reserve(&mut self, bytes: usize) -> bool {
        let open = &registry().open_root_bytes;
        if open.load(Ordering::Relaxed).saturating_add(bytes) > ROOT_BYTES_LIMIT {
            self.evidence_truncated = true;
            return false;
        }
        open.fetch_add(bytes, Ordering::Relaxed);
        self.open_bytes += bytes;
        true
    }

    fn record(&mut self, interval: Interval, duration_ns: u64, self_ns: u64) {
        if !self.chains.contains_key(&interval.chain) && !self.reserve(ROOT_CHAIN_BYTES) {
            return;
        }
        let entry = self.chains.entry(interval.chain).or_default();
        entry.calls = entry.calls.saturating_add(1);
        entry.total_ns = entry.total_ns.saturating_add(duration_ns);
        entry.self_ns = entry.self_ns.saturating_add(self_ns);
        if self.invocations.len() >= ROOT_EVIDENCE_LIMIT {
            self.evidence_truncated = true;
        } else if self.reserve(size_of::<Interval>()) {
            self.invocations.push(interval);
        }
    }

    fn event(&mut self, event: Event) {
        if self.closed {
            return;
        }
        if self.events.len() >= ROOT_EVENT_LIMIT {
            self.evidence_truncated = true;
        } else if self.reserve(size_of::<Event>()) {
            self.events.push(event);
        }
    }
}

fn record_event<'a>(roots: impl IntoIterator<Item = &'a SharedRoot>, event: Event) {
    for root in roots {
        lock(root).event(event);
    }
}

impl Drop for RootState {
    fn drop(&mut self) {
        registry()
            .open_root_bytes
            .fetch_sub(self.open_bytes, Ordering::Relaxed);
    }
}

fn new_root(
    edge: &impl Edge,
    span: u32,
    thread: u32,
    start_ns: u64,
    invocation: u64,
) -> SharedRoot {
    let registry = registry();
    let sequence = registry.next_root.fetch_add(1, Ordering::Relaxed);
    registry.activity.open(edge);
    open_root(sequence, span, thread, start_ns, invocation)
}

fn open_root(sequence: u64, span: u32, thread: u32, start_ns: u64, invocation: u64) -> SharedRoot {
    let registry = registry();
    Arc::new(Mutex::new(RootState {
        uid: format!(
            "{:08x}-{:04x}-4000-8000-{:012x}",
            (registry.run_id >> 32) as u32,
            registry.run_id as u16,
            sequence & 0x0000_ffff_ffff_ffff
        ),
        span,
        thread,
        start_ns,
        rss_entry_kb: rss_kb(),
        metrics: BTreeMap::new(),
        attributes: BTreeMap::new(),
        outcome: None,
        chains: HashMap::new(),
        attachments: 0,
        handles: 0,
        closed: false,
        invocation,
        invocations: Vec::new(),
        events: Vec::new(),
        evidence_lost: false,
        evidence_truncated: false,
        #[cfg(feature = "dataflow")]
        flow: crate::dataflow::Log::default(),
        open_bytes: 0,
    }))
}

fn finish_root(
    edge: &impl Edge,
    shared: &SharedRoot,
    duration_ns: u64,
    cancelled: bool,
    memory: Memory,
) {
    let mut root = lock(shared);
    if root.closed {
        return;
    }
    root.closed = true;
    let mut invocations = std::mem::take(&mut root.invocations);
    invocations.shrink_to_fit();
    let mut events = std::mem::take(&mut root.events);
    events.shrink_to_fit();
    let record = RootRecord {
        uid: std::mem::take(&mut root.uid),
        span: root.span,
        thread: root.thread,
        start_ns: root.start_ns,
        duration_ns,
        metrics: std::mem::take(&mut root.metrics),
        attributes: std::mem::take(&mut root.attributes),
        outcome: root.outcome.take(),
        chains: std::mem::take(&mut root.chains),
        cancelled,
        incomplete: root.attachments != 0 || root.handles != 0,
        rss_entry_kb: root.rss_entry_kb,
        rss_exit_kb: rss_kb(),
        memory,
        invocation: root.invocation,
        invocations: Arc::new(invocations),
        events: Arc::new(events),
        evidence_lost: root.evidence_lost,
        evidence_truncated: root.evidence_truncated,
        #[cfg(feature = "dataflow")]
        flow: Arc::new(std::mem::take(&mut root.flow)),
    };
    let registry = registry();
    registry
        .open_root_bytes
        .fetch_sub(std::mem::take(&mut root.open_bytes), Ordering::Relaxed);
    drop(root);
    registry.activity.close(edge);
    let evicted = lock(&registry.roots).push(record, registry.max_roots, ROOT_BYTES_LIMIT);
    registry.evicted_roots.fetch_add(evicted, Ordering::Relaxed);
}

fn record_in_root(shared: &SharedRoot, interval: Interval, duration_ns: u64, self_ns: u64) {
    let mut root = lock(shared);
    if !root.closed {
        root.record(interval, duration_ns, self_ns);
    }
}

#[cfg(all(feature = "memory", target_os = "linux"))]
fn rss_kb() -> u64 {
    let _quiet = Quiet::new();
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                line.strip_prefix("VmRSS:")?
                    .split_whitespace()
                    .next()?
                    .parse()
                    .ok()
            })
        })
        .unwrap_or(0)
}

#[cfg(not(all(feature = "memory", target_os = "linux")))]
fn rss_kb() -> u64 {
    0
}

type SharedRoot = Arc<Mutex<RootState>>;

struct ActiveRoot {
    frame_id: u64,
    shared: SharedRoot,
}

/// The logical parent of work: its chain, its caller, and the roots that observe it.
#[derive(Clone, Default)]
pub struct LogicalContext {
    chain: Option<u32>,
    /// Innermost open invocation, the parent of work done in this context.
    invocation: Option<u64>,
    roots: Vec<SharedRoot>,
    suppressed: bool,
}

impl LogicalContext {
    /// A parent whose work is not recorded.
    pub fn suppressed() -> Self {
        Self {
            suppressed: true,
            ..Self::default()
        }
    }
}

struct InstalledContext {
    context: LogicalContext,
    base_depth: usize,
    child_ns: u64,
    overhead_ns: u64,
    memory: Memory,
    timed: bool,
    start_tick: u64,
    scope: Scope,
}

/// What an installed context stands for in the causal evidence.
#[derive(Clone, Copy)]
pub enum Scope {
    /// One poll of a traced future.
    Poll { invocation: u64 },
    /// Work attached to a propagation handle.
    Attachment { id: u64, spawn: u64 },
    /// A parent known only for the calls inside; it leaves no evidence itself.
    Borrowed,
}

struct Frame {
    id: u64,
    chain: u32,
    start: u64,
    /// Time of completed children, with what tracing them cost this frame.
    child_ns: u64,
    /// Estimated profiler time since `start`, including inside children.
    overhead_ns: u64,
    closed_at: Option<u64>,
    closed_cancelled: bool,
    root: bool,
    /// Declared input size.
    size: Option<u64>,
    memory: Memory,
    parent: Option<u64>,
    /// Bounds on the evidence clock; zero outside any root.
    start_tick: u64,
    end_tick: u64,
}

/// Open calls and installed contexts of one stream: a thread, or a task whose events
/// arrive in order.
pub struct ThreadState<E> {
    edge: E,
    slot: Arc<Slot>,
    /// Chains already looked up in `Registry::chains`.
    intern: HashMap<(Option<u32>, u32), u32>,
    frames: Vec<Frame>,
    active_roots: Vec<ActiveRoot>,
    contexts: Vec<InstalledContext>,
    next_frame: u64,
    suppressed_depth: u32,
    random: u64,
    cost: Cost,
    /// Last evidence time handed out; see [`ThreadState::tick`].
    clock: u64,
}

impl<E: Edge> ThreadState<E> {
    /// A stream that every later snapshot includes.
    pub fn new(edge: E, name: Option<String>, cost: Cost) -> Self {
        let registry = registry();
        let mut slots = lock(&registry.slots);
        let id = u32::try_from(slots.len()).unwrap_or(UNREGISTERED);
        let slot = Arc::new(Slot::new(id, name));
        slots.push(Arc::clone(&slot));
        drop(slots);
        Self::with_slot(edge, slot, cost)
    }

    fn with_slot(edge: E, slot: Arc<Slot>, cost: Cost) -> Self {
        let id = slot.id;
        Self {
            edge,
            slot,
            intern: HashMap::new(),
            frames: Vec::new(),
            active_roots: Vec::new(),
            contexts: Vec::new(),
            // Invocation IDs are unique in the process without a shared counter.
            next_frame: u64::from(id) << 40,
            suppressed_depth: 0,
            random: registry().run_id ^ (u64::from(id) << 32) ^ 0xa076_1d64_78bd_642f,
            cost,
            clock: 0,
        }
    }

    /// Chain of the innermost open call on this thread.
    fn current_chain(&self) -> Option<u32> {
        let context = self.contexts.last();
        let base = context.map_or(0, |context| context.base_depth);
        if self.frames.len() > base {
            self.frames.last().map(|frame| frame.chain)
        } else {
            context
                .filter(|context| !context.context.suppressed)
                .and_then(|context| context.context.chain)
        }
    }

    /// Moves the I/O calls since the last change of the innermost open call to that
    /// call's chain. Calls outside any span are forgotten.
    #[cfg(feature = "io-tracker")]
    pub fn charge_io(&self) {
        let Some(calls) = self.edge.take_io() else {
            return;
        };
        if let Some(chain) = self.current_chain() {
            let mut published = lock(&self.slot.published);
            published.io.entry(chain).or_default().merge(&calls);
        }
    }

    /// Capture-relative time that never repeats on one thread, so that evidence
    /// keeps its order even where the system clock is coarse.
    fn tick(&mut self, now: u64) -> u64 {
        self.clock = now.max(self.clock + 1);
        self.clock
    }

    /// Makes later ticks follow an event of another thread that happened before.
    fn follow(&mut self, tick: u64) {
        self.clock = self.clock.max(tick);
    }

    fn next_invocation(&mut self) -> u64 {
        self.next_frame = self.next_frame.saturating_add(1);
        self.next_frame
    }

    /// Roots that observe what runs on this thread now.
    fn current_roots(&self) -> impl Iterator<Item = &SharedRoot> {
        let inherited = self
            .contexts
            .last()
            .map_or(&[][..], |context| context.context.roots.as_slice());
        let inherited = inherited.iter().filter(|root| {
            !self
                .active_roots
                .iter()
                .any(|active| Arc::ptr_eq(&active.shared, root))
        });
        self.active_roots
            .iter()
            .map(|root| &root.shared)
            .chain(inherited)
    }

    fn lose_evidence(&self) {
        for root in self.current_roots() {
            lock(root).evidence_lost = true;
        }
    }

    /// Removes the innermost context and records when it was installed.
    fn uninstall(&mut self, last: bool) -> Option<InstalledContext> {
        #[cfg(feature = "io-tracker")]
        self.charge_io();
        let installed = self.contexts.pop()?;
        self.edge.set_chain(self.current_chain());
        let unobserved =
            installed.context.roots.is_empty() && self.current_roots().next().is_none();
        if unobserved || matches!(installed.scope, Scope::Borrowed) {
            return Some(installed);
        }
        let start_ns = installed.start_tick;
        let end_ns = self.tick(self.edge.now());
        let thread = self.slot.id;
        let event = match installed.scope {
            Scope::Poll { invocation } => Event::Poll {
                invocation,
                thread,
                start_ns,
                end_ns,
            },
            Scope::Attachment { id, spawn } => Event::Attached {
                attachment: id,
                spawn,
                thread,
                start_ns,
                end_ns,
                last,
            },
            Scope::Borrowed => return Some(installed),
        };
        record_event(&installed.context.roots, event);
        // Time spent here is not the enclosing invocation's own work, even when
        // it belongs to a root that the enclosing one does not know.
        let outside = self.current_roots().filter(|root| {
            !installed
                .context
                .roots
                .iter()
                .any(|inner| Arc::ptr_eq(inner, root))
        });
        record_event(
            outside,
            Event::Foreign {
                thread,
                start_ns,
                end_ns,
            },
        );
        Some(installed)
    }

    fn select(&mut self, rate: f64) -> bool {
        if rate >= 1.0 {
            return true;
        }
        if rate <= 0.0 {
            return false;
        }
        let mut value = self.random;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.random = value;
        (value as f64 / u64::MAX as f64) < rate
    }

    fn intern_child(&mut self, parent: Option<u32>, span: u32) -> Option<u32> {
        if let Some(chain) = self.intern.get(&(parent, span)) {
            return Some(*chain);
        }
        let chain = lock(&registry().chains).child(parent, span)?;
        self.intern.insert((parent, span), chain);
        Some(chain)
    }

    fn logical_context(&self) -> LogicalContext {
        let mut context = self
            .contexts
            .last()
            .map(|installed| installed.context.clone())
            .unwrap_or_default();
        let base = self
            .contexts
            .last()
            .map_or(0, |installed| installed.base_depth);
        if self.frames.len() > base {
            context.chain = self.frames.last().map(|frame| frame.chain);
            context.invocation = self.frames.last().map(|frame| frame.id);
        }
        for root in &self.active_roots {
            if !context
                .roots
                .iter()
                .any(|other| Arc::ptr_eq(other, &root.shared))
            {
                context.roots.push(Arc::clone(&root.shared));
            }
        }
        context.suppressed |= self.suppressed_depth != 0;
        context
    }

    /// Opens a call.
    pub fn enter(&mut self, descriptor: &'static SpanDescriptor, root: bool) -> GuardKind {
        #[cfg(feature = "io-tracker")]
        self.charge_io();
        if self.suppressed_depth != 0
            || self
                .contexts
                .last()
                .is_some_and(|ctx| ctx.context.suppressed)
        {
            self.suppressed_depth = self.suppressed_depth.saturating_add(1);
            return GuardKind::Suppressed;
        }
        let registry = registry();
        if self.frames.is_empty()
            && self
                .contexts
                .last()
                .is_none_or(|context| context.context.chain.is_none())
        {
            let rate = f64::from_bits(registry.sample_rate_bits.load(Ordering::Relaxed));
            if !self.select(rate) {
                registry.sampled_out.fetch_add(1, Ordering::Relaxed);
                self.suppressed_depth = 1;
                return GuardKind::Suppressed;
            }
        }
        let Some(span_id) = descriptor.id(registry) else {
            registry.dropped.fetch_add(1, Ordering::Relaxed);
            self.lose_evidence();
            return GuardKind::Inactive;
        };
        let base = self.contexts.last().map_or(0, |ctx| ctx.base_depth);
        let (parent, invocation) = if self.frames.len() > base {
            let frame = self.frames.last();
            (frame.map(|frame| frame.chain), frame.map(|frame| frame.id))
        } else {
            let context = self.contexts.last().map(|ctx| &ctx.context);
            (
                context.and_then(|context| context.chain),
                context.and_then(|context| context.invocation),
            )
        };
        let Some(chain) = self.intern_child(parent, span_id) else {
            registry.dropped.fetch_add(1, Ordering::Relaxed);
            self.lose_evidence();
            return GuardKind::Inactive;
        };
        let frame_id = self.next_invocation();
        let start_tick = self.push_frame(frame_id, chain, invocation, root);
        if root {
            self.active_roots.push(ActiveRoot {
                frame_id,
                shared: new_root(&self.edge, span_id, self.slot.id, start_tick, frame_id),
            });
        }
        GuardKind::Active(frame_id)
    }

    /// Opens a call and returns its evidence time, zero outside any root.
    fn push_frame(&mut self, id: u64, chain: u32, parent: Option<u64>, root: bool) -> u64 {
        let start = self.edge.now();
        let start_tick = if root || self.current_roots().next().is_some() {
            self.tick(start)
        } else {
            0
        };
        if self.frames.is_empty() {
            self.slot.active.store(true, Ordering::Relaxed);
        }
        self.frames.push(Frame {
            id,
            chain,
            start,
            child_ns: 0,
            overhead_ns: 0,
            closed_at: None,
            closed_cancelled: false,
            root,
            size: None,
            memory: Memory::default(),
            parent,
            start_tick,
            end_tick: 0,
        });
        self.edge.set_chain(Some(chain));
        start_tick
    }

    /// Ends the call `enter` opened as `frame_id`, and calls inside it that ended before.
    pub fn finish(&mut self, frame_id: u64, cancelled: bool) {
        let now = self.edge.now();
        #[cfg(feature = "io-tracker")]
        self.charge_io();
        let mut completed_roots = Vec::new();
        let Some(position) = self.frames.iter().rposition(|frame| frame.id == frame_id) else {
            registry().dropped.fetch_add(1, Ordering::Relaxed);
            return;
        };
        if position + 1 != self.frames.len() {
            registry().dropped.fetch_add(1, Ordering::Relaxed);
            self.lose_evidence();
        }
        if self.frames[position].start_tick != 0 {
            self.frames[position].end_tick = self.tick(now);
        }
        self.frames[position].closed_at = Some(now);
        self.frames[position].closed_cancelled = cancelled;
        while self
            .frames
            .last()
            .is_some_and(|frame| frame.closed_at.is_some())
        {
            let frame = self.frames.pop().expect("checked last frame");
            self.absorb_memory(&frame.memory);
            let end = frame.closed_at.expect("checked closure");
            let elapsed_ns = end.saturating_sub(frame.start);
            let cost = self.cost.of(frame.start_tick != 0);
            let self_ns = elapsed_ns
                .saturating_sub(frame.child_ns)
                .saturating_sub(cost.inner_ns);
            let overhead_ns = frame.overhead_ns.saturating_add(cost.inner_ns);
            self.absorb_time(
                elapsed_ns.saturating_add(cost.outer_ns),
                overhead_ns.saturating_add(cost.outer_ns),
            );
            let outermost =
                self.frames.is_empty() && !self.contexts.iter().any(|context| context.timed);
            self.publish(
                &Observation {
                    chain: frame.chain,
                    duration_ns: elapsed_ns,
                    self_ns,
                    overhead_ns: overhead_ns.min(elapsed_ns),
                    cancelled: frame.closed_cancelled,
                    active_ns: elapsed_ns,
                    polls: 0,
                    detached: false,
                    memory: frame.memory,
                },
                if outermost { elapsed_ns } else { 0 },
            );
            if let Some(size) = frame.size {
                let mut published = lock(&self.slot.published);
                let sizes = published.sizes.entry(frame.chain).or_default();
                sizes.observe(size, elapsed_ns.saturating_sub(overhead_ns));
            }
            if frame.start_tick != 0 {
                let interval = Interval {
                    id: frame.id,
                    parent: frame.parent,
                    chain: frame.chain,
                    thread: self.slot.id,
                    start_ns: frame.start_tick,
                    end_ns: frame.end_tick,
                };
                for root in self.current_roots() {
                    record_in_root(root, interval, elapsed_ns, self_ns);
                }
            }
            if frame.root {
                let Some(index) = self
                    .active_roots
                    .iter()
                    .rposition(|root| root.frame_id == frame.id)
                else {
                    registry().dropped.fetch_add(1, Ordering::Relaxed);
                    continue;
                };
                let root = self.active_roots.remove(index);
                completed_roots.push((
                    root.shared,
                    elapsed_ns,
                    frame.closed_cancelled,
                    frame.memory,
                ));
            }
        }
        if self.frames.is_empty() {
            self.slot.active.store(false, Ordering::Relaxed);
        }
        self.edge.set_chain(self.current_chain());
        // After the aggregates above, so that a retained root always resolves.
        for (root, elapsed_ns, cancelled, memory) in completed_roots {
            finish_root(&self.edge, &root, elapsed_ns, cancelled, memory);
        }
    }

    /// Adds a finished child's inclusive time to whatever encloses it: the
    /// innermost frame opened inside the installed context, else that context.
    /// `overhead_ns` of that time is the estimated work of the profiler.
    pub fn absorb_time(&mut self, elapsed_ns: u64, overhead_ns: u64) {
        let base = self.contexts.last().map_or(0, |context| context.base_depth);
        let enclosing = if self.frames.len() > base {
            let frame = self.frames.last_mut();
            frame.map(|frame| (&mut frame.child_ns, &mut frame.overhead_ns))
        } else {
            let context = self.contexts.last_mut();
            context.map(|context| (&mut context.child_ns, &mut context.overhead_ns))
        };
        if let Some((child, overhead)) = enclosing {
            *child = child.saturating_add(elapsed_ns);
            *overhead = overhead.saturating_add(overhead_ns);
        }
    }

    /// Adds a finished child's inclusive heap balance to whatever encloses it.
    fn absorb_memory(&mut self, child: &Memory) {
        let base = self.contexts.last().map_or(0, |context| context.base_depth);
        if self.frames.len() > base {
            if let Some(parent) = self.frames.last_mut() {
                parent.memory.absorb_child(child);
            }
        } else if let Some(context) = self.contexts.last_mut() {
            context.memory.absorb_child(child);
        }
    }

    /// Makes one completed call visible to snapshots. `busy_ns` is its share of
    /// the thread's outermost active time.
    fn publish(&self, observation: &Observation, busy_ns: u64) {
        let mut published = lock(&self.slot.published);
        published.observe(observation);
        published.busy_ns = published.busy_ns.saturating_add(busy_ns);
    }

    /// Annotates the open roots of this stream.
    pub fn metric(&mut self, name: &str, value: f64) {
        if !value.is_finite() {
            registry().dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let context_roots = self
            .contexts
            .last()
            .map(|context| context.context.roots.as_slice())
            .unwrap_or(&[]);
        for root in self
            .active_roots
            .iter()
            .map(|root| &root.shared)
            .chain(context_roots.iter())
        {
            let mut root = lock(root);
            if !root.closed {
                root.metrics.insert(name.to_owned(), value);
            }
        }
    }

    /// Annotates the open roots of this stream.
    pub fn attribute(&mut self, name: &str, value: String) {
        const MAX_ATTRIBUTES: usize = 64;
        let context_roots = self
            .contexts
            .last()
            .map(|context| context.context.roots.as_slice())
            .unwrap_or(&[]);
        for root in self
            .active_roots
            .iter()
            .map(|root| &root.shared)
            .chain(context_roots.iter())
        {
            let mut root = lock(root);
            if root.closed {
                continue;
            }
            if !root.attributes.contains_key(name) && root.attributes.len() >= MAX_ATTRIBUTES {
                registry().dropped.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            root.attributes
                .insert(name.to_owned(), truncate_utf8(value.clone(), 1_024));
        }
    }

    /// Annotates the open roots of this stream.
    pub fn outcome(&mut self, value: String) {
        let context_roots = self
            .contexts
            .last()
            .map(|context| context.context.roots.as_slice())
            .unwrap_or(&[]);
        for root in self
            .active_roots
            .iter()
            .map(|root| &root.shared)
            .chain(context_roots.iter())
        {
            let mut root = lock(root);
            if !root.closed {
                root.outcome = Some(truncate_utf8(value.clone(), 128));
            }
        }
    }
}

/// How a call was opened.
pub enum GuardKind {
    /// Recorded under this identifier.
    Active(u64),
    /// Inside a subtree that is not recorded.
    Suppressed,
    /// Lost.
    Inactive,
}

impl<E: Edge> ThreadState<E> {
    /// The edge this stream observes through.
    pub fn edge(&self) -> &E {
        &self.edge
    }

    /// Identifier of this stream among the threads of the profile.
    pub fn id(&self) -> u32 {
        self.slot.id
    }

    /// Ends what [`ThreadState::enter`] opened.
    pub fn exit(&mut self, kind: &GuardKind, cancelled: bool) {
        match kind {
            GuardKind::Active(id) => self.finish(*id, cancelled),
            GuardKind::Suppressed => {
                self.suppressed_depth = self.suppressed_depth.saturating_sub(1);
            }
            GuardKind::Inactive => {}
        }
    }

    /// The stream ends; its calls stay in later snapshots.
    pub fn close(&mut self) {
        self.slot.active.store(false, Ordering::Relaxed);
        lock(&self.slot.published).exited = true;
    }

    /// Inclusive and exclusive nanoseconds of a call still open. Its callees must
    /// have ended.
    pub fn elapsed(&self, frame_id: u64) -> Option<(u64, u64)> {
        let frame = self
            .frames
            .iter()
            .rev()
            .find(|frame| frame.id == frame_id)?;
        let total = self.edge.now().saturating_sub(frame.start);
        let cost = self.cost.of(frame.start_tick != 0);
        let own = total.saturating_sub(frame.child_ns);
        Some((total, own.saturating_sub(cost.inner_ns)))
    }

    /// Declares the input size of the innermost open synchronous call.
    pub fn size(&mut self, value: u64) {
        let base = self.contexts.last().map_or(0, |ctx| ctx.base_depth);
        if self.suppressed_depth == 0 && self.frames.len() > base {
            if let Some(frame) = self.frames.last_mut() {
                frame.size = Some(value);
            }
        }
    }

    /// Whether heap operations of this stream belong to a call.
    pub fn tracking_active(&self) -> bool {
        !self.frames.is_empty()
            || self
                .contexts
                .last()
                .is_some_and(|context| !context.context.suppressed)
    }

    fn open_memory(&mut self) -> Option<&mut Memory> {
        let base = self.contexts.last().map_or(0, |context| context.base_depth);
        if self.frames.len() > base {
            self.frames.last_mut().map(|frame| &mut frame.memory)
        } else {
            self.contexts.last_mut().map(|context| &mut context.memory)
        }
    }

    /// Charges allocated bytes to the innermost open call.
    pub fn charge_allocation(&mut self, bytes: u64) {
        if let Some(memory) = self.open_memory() {
            memory.alloc(bytes);
        }
    }

    /// Charges bytes that a runtime counted to the innermost open call, or says that
    /// it could not count them.
    #[cfg(feature = "ingest")]
    pub(crate) fn count_allocated(&mut self, bytes: Option<u64>) {
        if let Some(memory) = self.open_memory() {
            match bytes {
                Some(bytes) => memory.count_bytes(bytes),
                None => memory.unknown = true,
            }
        }
    }

    /// Charges freed bytes to the innermost open call.
    pub fn charge_deallocation(&mut self, bytes: u64) {
        if let Some(memory) = self.open_memory() {
            memory.free(bytes);
        }
    }

    /// Innermost invocation of this stream, if a root observes it.
    pub fn observed_invocation(&self) -> Option<u64> {
        let context = self.contexts.last();
        if self.suppressed_depth != 0 || context.is_some_and(|ctx| ctx.context.suppressed) {
            return None;
        }
        self.current_roots().next()?;
        let base = context.map_or(0, |ctx| ctx.base_depth);
        if self.frames.len() > base {
            self.frames.last().map(|frame| frame.id)
        } else {
            context.and_then(|ctx| ctx.context.invocation)
        }
    }

    /// Evidence time of a recording that starts now.
    pub fn evidence_now(&mut self) -> u64 {
        self.tick(self.edge.now())
    }

    /// Ends a recording and hands it to every root that observes this stream.
    #[cfg(feature = "dataflow")]
    pub fn record_flow(&mut self, mut record: crate::dataflow::Record) {
        record.accesses.shrink_to_fit();
        let bytes = record.bytes();
        record.end_ns = self.tick(self.edge.now());
        // Recording is not work of the traced function.
        let spent_ns = record.end_ns - record.start_ns;
        self.absorb_time(spent_ns, spent_ns);
        let record = Arc::new(record);
        for root in self.current_roots() {
            let mut root = lock(root);
            if !root.closed && root.flow.admits(&record) && root.reserve(bytes) {
                root.flow.push(&record);
            }
        }
    }

    /// Captures the current chain and roots for work started elsewhere.
    pub fn propagate(&mut self) -> Handle {
        let handle = Handle::of(self.logical_context());
        if handle.context.roots.is_empty() {
            return handle;
        }
        let at = self.tick(self.edge.now());
        let event = Event::Spawn {
            spawn: handle.link.spawn,
            thread: self.slot.id,
            at_ns: at,
        };
        handle.link.at.store(at, Ordering::Relaxed);
        record_event(&handle.context.roots, event);
        handle
    }

    /// Records that this stream has waited for all work attached through `handle`.
    pub fn join(&mut self, handle: &Handle) {
        if handle.context.roots.is_empty() {
            return;
        }
        self.follow(handle.link.end.load(Ordering::Acquire));
        let event = Event::Join {
            spawn: handle.link.spawn,
            thread: self.slot.id,
            at_ns: self.tick(self.edge.now()),
        };
        record_event(&handle.context.roots, event);
    }

    /// Makes `context` the parent of what follows, not before evidence time `after`.
    fn install(&mut self, context: LogicalContext, scope: Scope, timed: bool, after: u64) {
        let base_depth = self.frames.len();
        self.follow(after);
        let start_tick = self.tick(self.edge.now());
        #[cfg(feature = "io-tracker")]
        self.charge_io();
        self.contexts.push(InstalledContext {
            context,
            base_depth,
            child_ns: 0,
            overhead_ns: 0,
            memory: Memory::default(),
            timed,
            start_tick,
            scope,
        });
        self.edge.set_chain(self.current_chain());
    }

    /// Makes an attachment the parent of what follows, until [`ThreadState::detach`].
    pub fn attach(&mut self, attachment: &Attachment) {
        let at = attachment.link.at.load(Ordering::Relaxed);
        self.install(attachment.context.clone(), attachment.scope, false, at);
    }

    /// Removes the innermost context, installed by [`ThreadState::attach`].
    pub fn detach(&mut self, attachment: &Attachment) {
        if let Some(context) = self.uninstall(true) {
            attachment.link.end.fetch_max(self.clock, Ordering::AcqRel);
            self.absorb_time(context.child_ns, context.overhead_ns);
        }
    }

    /// Uses `context` as the parent of what follows, until [`ThreadState::give_back`].
    pub fn borrow(&mut self, context: LogicalContext) {
        self.contexts.push(InstalledContext {
            context,
            base_depth: self.frames.len(),
            child_ns: 0,
            overhead_ns: 0,
            memory: Memory::default(),
            timed: false,
            start_tick: 0,
            scope: Scope::Borrowed,
        });
    }

    /// Removes the innermost borrowed parent. What ran inside took `elapsed_ns`, or if
    /// that is unknown as long as its calls, which is no work of the enclosing call.
    pub fn give_back(&mut self, elapsed_ns: Option<u64>) {
        if let Some(context) = self.uninstall(false) {
            let elapsed_ns = elapsed_ns.unwrap_or(context.child_ns);
            self.absorb_time(elapsed_ns, context.overhead_ns.min(elapsed_ns));
        }
    }

    /// The parent that work started inside call `frame_id` would have, if it is open.
    pub fn context_of(&self, frame_id: u64) -> Option<LogicalContext> {
        let position = self.frames.iter().rposition(|frame| frame.id == frame_id)?;
        let mut context = self.logical_context();
        for later in &self.frames[position + 1..] {
            let inner = self
                .active_roots
                .iter()
                .find(|root| root.frame_id == later.id);
            if let Some(inner) = inner {
                context
                    .roots
                    .retain(|root| !Arc::ptr_eq(root, &inner.shared));
            }
        }
        context.chain = Some(self.frames[position].chain);
        context.invocation = Some(frame_id);
        Some(context)
    }

    /// Gives the next call this identifier, which must be unique in the process.
    pub fn name_next(&mut self, id: u64) {
        self.next_frame = id.saturating_sub(1);
    }

    /// Whether no call is open and no context installed.
    pub fn is_idle(&self) -> bool {
        self.frames.is_empty() && self.contexts.is_empty()
    }

    /// The latest evidence time of this stream.
    pub fn latest(&self) -> u64 {
        self.clock
    }

    /// Starts one poll of attached asynchronous work.
    pub fn begin_attached(&mut self, attachment: &Attachment) {
        // Polls of one attachment are ordered, also after migration.
        let link = &attachment.link;
        let after = link.at.load(Ordering::Relaxed);
        let after = after.max(link.end.load(Ordering::Acquire));
        self.install(attachment.context.clone(), attachment.scope, true, after);
    }

    /// Starts one poll of a traced asynchronous call.
    pub fn begin_poll(&mut self, task: &Task) {
        let scope = Scope::Poll {
            invocation: task.invocation,
        };
        self.install(task.context.clone(), scope, true, task.last_tick);
    }

    /// Ends the innermost poll, which took `elapsed_ns`. `last` closes an attachment.
    pub fn end_poll(&mut self, elapsed_ns: u64, last: bool) -> Polled {
        let popped = self.uninstall(last);
        let (child, overhead_ns, memory) = popped.map_or((0, 0, Memory::default()), |context| {
            (context.child_ns, context.overhead_ns, context.memory)
        });
        self.absorb_memory(&memory);
        self.absorb_time(elapsed_ns, overhead_ns);
        if self.frames.is_empty() && !self.contexts.iter().any(|context| context.timed) {
            let mut published = lock(&self.slot.published);
            published.busy_ns = published.busy_ns.saturating_add(elapsed_ns);
        }
        Polled {
            active_ns: elapsed_ns,
            self_ns: elapsed_ns.saturating_sub(child),
            overhead_ns,
            memory,
            end_tick: self.clock,
        }
    }

    /// Opens an asynchronous call. Its work happens in polls, on any stream.
    pub fn start_task(&mut self, descriptor: &'static SpanDescriptor, is_root: bool) -> Task {
        let registry = registry();
        let mut context = self.logical_context();
        let started = self.edge.now();
        if context.chain.is_none() && !context.suppressed {
            let rate = f64::from_bits(registry.sample_rate_bits.load(Ordering::Relaxed));
            if !self.select(rate) {
                registry.sampled_out.fetch_add(1, Ordering::Relaxed);
                context.suppressed = true;
            }
        }
        let mut root = None;
        let parent = context.invocation;
        let invocation = self.next_invocation();
        let start_tick = self.tick(started);
        if !context.suppressed {
            let span = descriptor.id(registry);
            let chain = span.and_then(|id| self.intern_child(context.chain, id));
            if let (Some(id), Some(_)) = (span, chain) {
                context.chain = chain;
                context.invocation = Some(invocation);
                if is_root {
                    let shared = new_root(&self.edge, id, self.slot.id, start_tick, invocation);
                    context.roots.push(Arc::clone(&shared));
                    root = Some(shared);
                }
            } else {
                registry.dropped.fetch_add(1, Ordering::Relaxed);
                for root in &context.roots {
                    lock(root).evidence_lost = true;
                }
                context.suppressed = true;
            }
        }
        Task {
            context,
            root,
            started,
            active_ns: 0,
            self_ns: 0,
            overhead_ns: 0,
            polls: 0,
            detached: false,
            memory: Memory::default(),
            origin_thread: self.slot.id,
            invocation,
            parent,
            start_tick,
            last_tick: start_tick,
        }
    }

    /// Records an asynchronous call that completed or was dropped.
    pub fn finish_task(&mut self, task: Task, cancelled: bool) {
        let (Some(chain), false) = (task.context.chain, task.context.suppressed) else {
            return;
        };
        let duration = self.edge.now().saturating_sub(task.started);
        let observation = Observation {
            chain,
            duration_ns: duration,
            self_ns: task.self_ns,
            overhead_ns: task.overhead_ns.min(task.active_ns),
            cancelled,
            active_ns: task.active_ns,
            polls: task.polls,
            detached: task.detached,
            memory: task.memory,
        };
        self.publish(&observation, 0);
        self.follow(task.last_tick);
        let end_ns = self.tick(self.edge.now());
        let interval = Interval {
            id: task.invocation,
            parent: task.parent,
            chain,
            thread: task.origin_thread,
            start_ns: task.start_tick,
            end_ns,
        };
        for root in &task.context.roots {
            record_in_root(root, interval, duration, task.self_ns);
        }
        if let Some(root) = task.root {
            finish_root(&self.edge, &root, duration, cancelled, task.memory);
        }
    }
}

/// Counts one lost observation or malformed lifecycle event.
pub fn drop_record() {
    drop_records(1);
}

/// Counts lost observations, unless nothing was ever collected.
pub fn drop_records(count: u64) {
    if let Some(registry) = REGISTRY.get() {
        registry.dropped.fetch_add(count, Ordering::Relaxed);
    }
}

fn attach_roots(context: &LogicalContext) {
    for root in &context.roots {
        let mut root = lock(root);
        if !root.closed {
            root.attachments = root.attachments.saturating_add(1);
        }
    }
}

fn detach_roots(context: &LogicalContext) {
    for root in &context.roots {
        let mut root = lock(root);
        root.attachments = root.attachments.saturating_sub(1);
    }
}

/// A logical parent that any stream can attach.
pub struct Handle {
    context: LogicalContext,
    link: Arc<Link>,
}

/// One propagation, shared by the clones of its handle.
struct Link {
    spawn: u64,
    /// Evidence time of the propagation.
    at: AtomicU64,
    /// Latest end of an attachment, so that a join is always recorded after it.
    end: AtomicU64,
}

impl Handle {
    fn of(context: LogicalContext) -> Self {
        let spawn = if context.roots.is_empty() {
            0
        } else {
            registry().next_link.fetch_add(1, Ordering::Relaxed)
        };
        let handle = Self {
            context,
            link: Arc::new(Link {
                spawn,
                at: AtomicU64::new(0),
                end: AtomicU64::new(0),
            }),
        };
        handle.hold();
        handle
    }

    /// A parent that observes nothing, for a thread without state.
    pub fn detached() -> Self {
        Self::of(LogicalContext::default())
    }

    fn hold(&self) {
        for root in &self.context.roots {
            let mut root = lock(root);
            if !root.closed {
                root.handles = root.handles.saturating_add(1);
            }
        }
    }

    /// Work that will run under this parent. Its roots stay incomplete until the
    /// attachment is dropped.
    pub fn attachment(&self) -> Attachment {
        attach_roots(&self.context);
        Attachment {
            context: self.context.clone(),
            link: Arc::clone(&self.link),
            scope: Scope::Attachment {
                id: registry().next_link.fetch_add(1, Ordering::Relaxed),
                spawn: self.link.spawn,
            },
        }
    }
}

impl Clone for Handle {
    fn clone(&self) -> Self {
        self.hold();
        Self {
            context: self.context.clone(),
            link: Arc::clone(&self.link),
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        for root in &self.context.roots {
            let mut root = lock(root);
            root.handles = root.handles.saturating_sub(1);
        }
    }
}

/// Work attached to a [`Handle`].
pub struct Attachment {
    context: LogicalContext,
    link: Arc<Link>,
    scope: Scope,
}

impl Attachment {
    /// The parent of the attached work.
    pub fn context(&self) -> LogicalContext {
        self.context.clone()
    }

    /// Makes a later join follow this poll.
    pub fn polled(&self, polled: &Polled) {
        self.link.end.fetch_max(polled.end_tick, Ordering::AcqRel);
    }
}

impl Drop for Attachment {
    fn drop(&mut self) {
        detach_roots(&self.context);
    }
}

/// Measurements of one finished poll.
pub struct Polled {
    active_ns: u64,
    self_ns: u64,
    overhead_ns: u64,
    memory: Memory,
    /// Evidence time after the poll.
    end_tick: u64,
}

impl Polled {
    /// A poll that no stream could observe.
    pub fn unobserved(elapsed_ns: u64) -> Self {
        Self {
            active_ns: elapsed_ns,
            self_ns: elapsed_ns,
            overhead_ns: 0,
            memory: Memory::default(),
            end_tick: 0,
        }
    }
}

/// An open asynchronous call.
pub struct Task {
    context: LogicalContext,
    root: Option<SharedRoot>,
    started: u64,
    active_ns: u64,
    self_ns: u64,
    overhead_ns: u64,
    polls: u64,
    detached: bool,
    memory: Memory,
    origin_thread: u32,
    invocation: u64,
    parent: Option<u64>,
    start_tick: u64,
    /// Evidence time after the latest poll.
    last_tick: u64,
}

impl Task {
    /// A call that no stream could observe. It counts as sampled out.
    pub fn unobserved() -> Self {
        registry().sampled_out.fetch_add(1, Ordering::Relaxed);
        Self {
            context: LogicalContext {
                suppressed: true,
                ..LogicalContext::default()
            },
            root: None,
            started: 0,
            active_ns: 0,
            self_ns: 0,
            overhead_ns: 0,
            polls: 0,
            detached: false,
            memory: Memory::default(),
            origin_thread: UNREGISTERED,
            invocation: 0,
            parent: None,
            start_tick: 0,
            last_tick: 0,
        }
    }

    /// Marks a call of which only the start and the end are known.
    pub fn detach(&mut self) {
        self.detached = true;
    }

    /// Whether only the start and the end of the call are known.
    pub fn is_detached(&self) -> bool {
        self.detached
    }

    /// The parent of work done inside this call.
    pub fn context(&self) -> LogicalContext {
        self.context.clone()
    }

    /// Whether the call is recorded.
    pub fn is_observed(&self) -> bool {
        !self.context.suppressed
    }

    /// Inclusive and exclusive nanoseconds at time `now`.
    pub fn elapsed(&self, now: u64) -> (u64, u64) {
        (now.saturating_sub(self.started), self.self_ns)
    }

    /// Counts a poll that is about to start.
    pub fn count_poll(&mut self) {
        self.polls = self.polls.saturating_add(1);
    }

    /// Adds a finished poll.
    pub fn polled(&mut self, polled: &Polled) {
        self.active_ns = self.active_ns.saturating_add(polled.active_ns);
        self.self_ns = self.self_ns.saturating_add(polled.self_ns);
        self.overhead_ns = self.overhead_ns.saturating_add(polled.overhead_ns);
        self.memory.append(&polled.memory);
        self.last_tick = self.last_tick.max(polled.end_tick);
    }

    /// Gives the call up, because no stream can record its end.
    pub fn lose(self) {
        if self.context.suppressed || self.context.chain.is_none() {
            return;
        }
        drop_record();
        if let Some(root) = self.root {
            lock(&root).closed = true;
        }
    }
}

fn truncate_utf8(mut value: String, limit: usize) -> String {
    if value.len() <= limit {
        return value;
    }
    let mut end = limit;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value.truncate(end);
    value
}

/// A completed chain aggregate from all threads.
#[derive(Clone, Debug)]
pub struct ChainSnapshot {
    /// Span IDs from root to leaf, in this snapshot's descriptor namespace.
    pub path: Vec<u32>,
    /// Number of observed calls.
    pub count: u64,
    /// Sum of inclusive wall durations.
    pub total_ns: u64,
    /// Sum of exclusive synchronous wall or async active durations, without the
    /// estimated cost of tracing.
    pub self_ns: u64,
    /// Estimated cost of tracing inside `total_ns`, from this call and its callees.
    pub overhead_ns: u64,
    /// Minimum observed inclusive duration.
    pub min_ns: u64,
    /// Maximum observed inclusive duration.
    pub max_ns: u64,
    /// Mean observed inclusive duration.
    pub mean_ns: f64,
    /// Population standard deviation of observed inclusive duration.
    pub std_ns: f64,
    /// Welford centered sum of squares for mergeable variance.
    pub m2_ns2: f64,
    /// Increasing inclusive histogram upper bounds and observed counts.
    pub histogram: Vec<(u64, u64)>,
    /// Approximate 50th percentile.
    pub p50_ns: u64,
    /// Approximate 90th percentile.
    pub p90_ns: u64,
    /// Approximate 99th percentile.
    pub p99_ns: u64,
    /// Number of calls unwound before return.
    pub cancelled: u64,
    /// Inclusive active execution time, excluding suspension.
    pub active_ns: u64,
    /// Number of polls for async invocations.
    pub poll_count: u64,
    pub(crate) detached: bool,
    #[cfg(feature = "ingest")]
    pub(crate) alloc_unknown: bool,
    /// Gross directly attributed allocation bytes.
    pub alloc_bytes: u64,
    /// Successful directly attributed allocations.
    pub allocs: u64,
    /// Bytes freed while this chain was the innermost active span.
    pub freed_bytes: u64,
    /// Deallocations (including the old block of a reallocation) attributed directly.
    pub frees: u64,
    /// Allocation bytes including completed child spans.
    pub incl_alloc_bytes: u64,
    /// Freed bytes including completed child spans.
    pub incl_freed_bytes: u64,
    /// Largest inclusive heap high-water mark of one invocation, relative to entry.
    pub peak_bytes_max: u64,
    /// Sum of per-invocation inclusive high-water marks; divide by `count` for the mean.
    pub peak_bytes_sum: u64,
    /// Smallest inclusive net heap change of one invocation.
    pub net_bytes_min: i64,
    /// Largest inclusive net heap change of one invocation.
    pub net_bytes_max: i64,
    /// Invocations that returned with more heap than at entry.
    pub retaining_calls: u64,
    /// Per-invocation peak histogram: increasing inclusive byte upper bounds and counts.
    pub peak_histogram: Vec<(u64, u64)>,
}

/// Descriptor metadata referenced by chain path IDs.
#[derive(Clone, Debug)]
pub struct SpanSnapshot {
    /// Snapshot-local descriptor ID.
    pub id: u32,
    /// Display name.
    pub name: &'static str,
    /// Source file.
    pub file: &'static str,
    /// Source line.
    pub line: u32,
    /// User-defined labels.
    pub tags: &'static [&'static str],
    #[cfg_attr(not(feature = "sampler"), allow(dead_code))]
    pub(crate) function: &'static str,
}

/// One root-local chain's observed values.
#[derive(Clone, Debug)]
pub struct RootChainSnapshot {
    /// Descriptor IDs from root to leaf, shared between equal paths.
    pub path: Arc<[u32]>,
    /// Observed calls within the root.
    pub calls: u64,
    /// Inclusive wall duration within the root.
    pub total_ns: u64,
    /// Exclusive duration within the root.
    pub self_ns: u64,
}

/// One retained root invocation.
#[derive(Clone, Debug)]
pub struct RootSnapshot {
    /// Invocation UUID.
    pub uid: String,
    /// Root descriptor ID.
    pub span: u32,
    /// Origin thread ID.
    pub thread: u32,
    /// Monotonic start offset from profiler initialization.
    pub start_ns: u64,
    /// Inclusive wall duration.
    pub duration_ns: u64,
    /// Last finite value for each recorded metric key.
    pub metrics: BTreeMap<String, f64>,
    /// Bounded application-defined string attributes.
    pub attributes: BTreeMap<String, String>,
    /// Optional application-defined result.
    pub outcome: Option<String>,
    /// Per-chain observations within this root.
    pub chains: Vec<RootChainSnapshot>,
    /// Whether the invocation unwound.
    pub cancelled: bool,
    /// Whether attached work was still running when the root closed.
    pub incomplete: bool,
    /// Resident set size at entry in KiB, zero when unsupported.
    pub rss_entry_kb: u64,
    /// Resident set size at exit in KiB, zero when unsupported.
    pub rss_exit_kb: u64,
    /// Inclusive allocation bytes of the root invocation (needs `alloc-tracker`).
    pub heap_alloc_bytes: u64,
    /// Inclusive freed bytes of the root invocation.
    pub heap_freed_bytes: u64,
    /// Inclusive heap high-water mark of the root invocation, relative to entry.
    pub heap_peak_bytes: u64,
    /// Bounded observed invocation intervals.
    pub invocations: Vec<InvocationSnapshot>,
    /// Whether the invocation interval limit was reached.
    pub evidence_truncated: bool,
    /// The root's own invocation.
    pub(crate) invocation: u64,
    pub(crate) events: Arc<Vec<Event>>,
    pub(crate) evidence_lost: bool,
    #[cfg(feature = "dataflow")]
    pub(crate) flow: Arc<crate::dataflow::Log>,
}

/// One observed invocation interval within a retained root.
#[derive(Clone, Debug)]
pub struct InvocationSnapshot {
    /// Process-unique identity of the invocation.
    pub id: u64,
    /// Invocation that called or spawned this one, if any.
    pub parent: Option<u64>,
    /// Logical chain path, shared between equal paths.
    pub path: Arc<[u32]>,
    /// Thread where the invocation began.
    pub thread: u32,
    /// Capture-relative start in nanoseconds.
    pub start_ns: u64,
    /// Capture-relative end in nanoseconds.
    pub end_ns: u64,
}

/// One participating thread.
#[derive(Clone, Debug)]
pub struct ThreadSnapshot {
    /// Registry thread ID.
    pub id: u32,
    /// Application thread name, if any.
    pub name: Option<String>,
    /// Sum of completed top-level active intervals on this thread.
    pub busy_ns: u64,
    /// Whether the thread has completed TLS teardown.
    pub exited: bool,
}

/// Open path, return addresses, and number of samples.
#[cfg(feature = "sampler")]
pub(crate) type SampledStack = (Option<Arc<[u32]>>, Vec<usize>, u64);

/// Best-effort view of published synchronous and async observations.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// UTC wall-clock time when collection was initialized.
    pub started_at: SystemTime,
    /// Monotonic duration since collection initialization.
    pub duration_ns: u64,
    /// Descriptors referenced by the chain paths.
    pub spans: Vec<SpanSnapshot>,
    /// Aggregated chains across participating threads.
    pub chains: Vec<ChainSnapshot>,
    /// Retained root invocations.
    pub roots: Vec<RootSnapshot>,
    /// Participating threads.
    pub threads: Vec<ThreadSnapshot>,
    /// Other threads inside a call that had not ended, so that it is missing here.
    pub pending_threads: Vec<u32>,
    /// Thread IDs with an open span, including the thread that took the snapshot.
    pub active_threads: Vec<u32>,
    /// Independent top-level sampling decisions that rejected a subtree.
    pub sampled_out_roots: u64,
    /// Root snapshots evicted from bounded retention.
    pub evicted_roots: u64,
    /// Diagnosed lost observations and malformed lifecycle events.
    pub dropped_records: u64,
    /// Current configured probability of retaining a top-level subtree.
    pub sample_rate: f64,
    /// Whether this build can sample Linux resident set size.
    pub rss_supported: bool,
    /// Whether an installed `TrackingAllocator` attributed heap operations.
    pub heap_tracked: bool,
    /// Whether the runtime of the language counted allocated bytes, and nothing else.
    pub alloc_bytes_tracked: bool,
    /// Durations by declared input size, for each descriptor ID.
    pub(crate) sizes: BTreeMap<u32, Sizes>,
    /// Sampled call stacks, with the descriptor path open at the time.
    #[cfg(feature = "sampler")]
    pub(crate) sampling: Vec<SampledStack>,
    /// Samples per second, and samples that could not be kept.
    #[cfg(feature = "sampler")]
    pub(crate) sampler: Option<(u32, u64)>,
    /// I/O calls by descriptor path.
    #[cfg(feature = "io-tracker")]
    pub(crate) io: Vec<(Arc<[u32]>, crate::io::Calls)>,
    /// Processor time of the process while roots were open, where it can be read.
    pub(crate) activity: Option<Busy>,
    /// Distinct compiler options of the traced crates, and descriptors with each.
    pub(crate) options: BTreeMap<&'static str, u64>,
    /// Cost of tracing one call that was subtracted from exclusive times.
    pub span_cost: SpanCost,
    /// Object-tracking counters, instances, and version history.
    #[cfg(feature = "object-tracking")]
    pub objects: crate::objects::ObjectSnapshot,
}

/// Makes sure that following parents ends. Calls that come as events carry names given
/// by another program, and one that gives a name twice can make a call its own
/// ancestor. Returns whether there was nothing to correct.
fn keep_tree(invocations: &mut Vec<InvocationSnapshot>) -> bool {
    let count = invocations.len();
    let mut index = HashMap::with_capacity(count);
    invocations.retain(|invocation| {
        let next = index.len();
        let is_new = !index.contains_key(&invocation.id);
        if is_new {
            index.insert(invocation.id, next);
        }
        is_new
    });
    let mut is_tree = invocations.len() == count;
    // The walk that reached each call first. Meeting one's own walk again is a cycle.
    let mut walks = vec![usize::MAX; invocations.len()];
    for walk in 0..invocations.len() {
        let mut at = walk;
        while walks[at] == usize::MAX {
            walks[at] = walk;
            let parent = invocations[at].parent;
            let Some(&next) = parent.and_then(|parent| index.get(&parent)) else {
                break;
            };
            if walks[next] == walk {
                invocations[at].parent = None;
                is_tree = false;
                break;
            }
            at = next;
        }
    }
    is_tree
}

/// Captures every call that has ended on any thread, without waiting for others.
/// `current` is the stream that asks, whose open calls are not reported as pending.
pub fn snapshot(current: Option<u32>) -> Snapshot {
    let _quiet = Quiet::new();
    let registry = registry();
    // Completed roots are published after their owning thread's aggregate.
    // Copy roots first so every retained root can resolve against the later slot copy.
    let roots = lock(&registry.roots)
        .records
        .iter()
        .cloned()
        .collect::<Vec<_>>();
    let slots = lock(&registry.slots).clone();
    #[cfg(feature = "io-tracker")]
    let mut io: HashMap<u32, crate::io::Calls> = HashMap::new();
    let mut merged: HashMap<u32, Stats> = HashMap::new();
    let mut sizes_by_chain: HashMap<u32, Sizes> = HashMap::new();
    let mut threads = Vec::new();
    let mut pending_threads = Vec::new();
    let mut active_threads = Vec::new();
    for slot in &slots {
        let published = lock(&slot.published);
        threads.push(ThreadSnapshot {
            id: slot.id,
            name: slot.name.clone(),
            busy_ns: published.busy_ns,
            exited: published.exited,
        });
        if slot.active.load(Ordering::Relaxed) {
            active_threads.push(slot.id);
            if current != Some(slot.id) {
                pending_threads.push(slot.id);
            }
        }
        for (chain, stats) in &published.stats {
            merged.entry(*chain).or_default().merge(stats);
        }
        #[cfg(feature = "io-tracker")]
        for (chain, calls) in &published.io {
            io.entry(*chain).or_default().merge(calls);
        }
        for (chain, sizes) in &published.sizes {
            sizes_by_chain.entry(*chain).or_default().merge(sizes);
        }
    }
    #[cfg(feature = "sampler")]
    let sampling = (host().sampling)();
    #[cfg(feature = "sampler")]
    let sampler_supported = sampling.is_some();
    #[cfg(feature = "sampler")]
    let sampling = sampling.unwrap_or_default();
    // Copied after every observation above, so each chain ID resolves.
    let mut paths = ChainPaths::new(lock(&registry.chains).nodes.clone());
    let mut sizes = BTreeMap::<u32, Sizes>::new();
    for (chain, of_chain) in &sizes_by_chain {
        let span = paths.nodes[*chain as usize].span;
        sizes.entry(span).or_default().merge(of_chain);
    }
    let mut chains = merged
        .into_iter()
        .map(|(chain, stats)| (paths.get(chain), stats))
        .collect::<Vec<_>>();
    chains.sort_by(|left, right| left.0.cmp(&right.0));
    let chains = chains
        .into_iter()
        .map(|(path, stats)| ChainSnapshot {
            path: path.to_vec(),
            count: stats.count,
            total_ns: stats.total_ns,
            self_ns: stats.self_ns,
            overhead_ns: stats.overhead_ns,
            min_ns: stats.min_ns,
            max_ns: stats.max_ns,
            mean_ns: stats.mean_ns,
            std_ns: stats.std_ns(),
            m2_ns2: stats.m2_ns2,
            histogram: stats
                .buckets
                .iter()
                .map(|(upper, count)| (*upper, *count))
                .collect(),
            p50_ns: stats.percentile(50, 100),
            p90_ns: stats.percentile(90, 100),
            p99_ns: stats.percentile(99, 100),
            cancelled: stats.cancelled,
            active_ns: stats.active_ns,
            poll_count: stats.polls,
            detached: stats.detached,
            #[cfg(feature = "ingest")]
            alloc_unknown: stats.memory.unknown,
            alloc_bytes: stats.alloc_bytes,
            allocs: stats.allocs,
            freed_bytes: stats.memory.freed_bytes,
            frees: stats.memory.frees,
            incl_alloc_bytes: stats.memory.incl_alloc_bytes,
            incl_freed_bytes: stats.memory.incl_freed_bytes,
            peak_bytes_max: stats.memory.peak_max,
            peak_bytes_sum: stats.memory.peak_sum,
            net_bytes_min: stats.memory.net_min,
            net_bytes_max: stats.memory.net_max,
            retaining_calls: stats.memory.retaining_calls,
            peak_histogram: stats
                .memory
                .peak_buckets
                .iter()
                .map(|(upper, count)| (*upper, *count))
                .collect(),
        })
        .collect();
    let roots = roots
        .into_iter()
        .map(|root| {
            let mut chains = root
                .chains
                .iter()
                .map(|(chain, values)| RootChainSnapshot {
                    path: paths.get(*chain),
                    calls: values.calls,
                    total_ns: values.total_ns,
                    self_ns: values.self_ns,
                })
                .collect::<Vec<_>>();
            chains.sort_by(|left, right| left.path.cmp(&right.path));
            let mut invocations = root
                .invocations
                .iter()
                .map(|interval| InvocationSnapshot {
                    id: interval.id,
                    parent: interval.parent,
                    path: paths.get(interval.chain),
                    thread: interval.thread,
                    start_ns: interval.start_ns,
                    end_ns: interval.end_ns,
                })
                .collect();
            let is_tree = keep_tree(&mut invocations);
            RootSnapshot {
                uid: root.uid.clone(),
                span: root.span,
                thread: root.thread,
                start_ns: root.start_ns,
                duration_ns: root.duration_ns,
                metrics: root.metrics.clone(),
                attributes: root.attributes.clone(),
                outcome: root.outcome.clone(),
                chains,
                cancelled: root.cancelled,
                incomplete: root.incomplete,
                rss_entry_kb: root.rss_entry_kb,
                rss_exit_kb: root.rss_exit_kb,
                heap_alloc_bytes: root.memory.incl_alloc_bytes,
                heap_freed_bytes: root.memory.incl_freed_bytes,
                heap_peak_bytes: root.memory.peak,
                invocations,
                evidence_truncated: root.evidence_truncated,
                invocation: root.invocation,
                events: Arc::clone(&root.events),
                evidence_lost: root.evidence_lost || !is_tree,
                #[cfg(feature = "dataflow")]
                flow: Arc::clone(&root.flow),
            }
        })
        .collect();
    // Object tracking registers descriptors on entry; copy it before descriptors.
    #[cfg(feature = "object-tracking")]
    let objects = crate::objects::snapshot();
    // A thread can register a descriptor and publish its first observation
    // while we copy slots. Read descriptors afterward so every copied path
    // resolves to metadata in this snapshot.
    let descriptors = lock(&registry.descriptors).clone();
    let mut options = BTreeMap::new();
    for descriptor in descriptors.iter().filter(|at| !at.options.is_empty()) {
        *options.entry(descriptor.options).or_default() += 1;
    }
    Snapshot {
        started_at: registry.started_at,
        duration_ns: (host().now)(),
        spans: descriptors
            .into_iter()
            .enumerate()
            .map(|(id, descriptor)| {
                let symbol = descriptor.symbol();
                SpanSnapshot {
                    id: id as u32,
                    name: symbol.name,
                    file: symbol.file,
                    line: symbol.line,
                    tags: descriptor.tags,
                    function: descriptor.function,
                }
            })
            .collect(),
        chains,
        roots,
        threads,
        pending_threads,
        active_threads,
        sampled_out_roots: registry.sampled_out.load(Ordering::Relaxed),
        evicted_roots: registry.evicted_roots.load(Ordering::Relaxed),
        dropped_records: registry.dropped.load(Ordering::Relaxed),
        sample_rate: f64::from_bits(registry.sample_rate_bits.load(Ordering::Relaxed)),
        rss_supported: cfg!(all(feature = "memory", target_os = "linux")),
        heap_tracked: (host().heap_tracked)(),
        #[cfg(feature = "ingest")]
        alloc_bytes_tracked: crate::ingest::counts_allocations(),
        #[cfg(not(feature = "ingest"))]
        alloc_bytes_tracked: false,
        sizes,
        #[cfg(feature = "sampler")]
        sampler: sampler_supported.then_some((sampling.rate, sampling.lost)),
        #[cfg(feature = "sampler")]
        sampling: sampling
            .stacks
            .into_iter()
            .map(|(stack, count)| {
                let path = stack.chain.map(|chain| paths.get(chain));
                (path, stack.frames, count)
            })
            .collect(),
        #[cfg(feature = "io-tracker")]
        io: io
            .into_iter()
            .map(|(chain, calls)| (paths.get(chain), calls))
            .collect(),
        activity: registry.activity.total(host().processor),
        options,
        span_cost: (host().span_cost)(),
        #[cfg(feature = "object-tracking")]
        objects,
    }
}

/// Resolves chain IDs to paths, building each path once.
struct ChainPaths {
    nodes: Vec<ChainNode>,
    paths: HashMap<u32, Arc<[u32]>>,
}

impl ChainPaths {
    fn new(nodes: Vec<ChainNode>) -> Self {
        Self {
            nodes,
            paths: HashMap::new(),
        }
    }

    fn get(&mut self, chain: u32) -> Arc<[u32]> {
        let nodes = &self.nodes;
        let path = self.paths.entry(chain).or_insert_with(|| {
            let mut path = Vec::with_capacity(nodes[chain as usize].depth as usize);
            let mut index = Some(chain);
            while let Some(id) = index {
                let node = nodes[id as usize];
                path.push(node.span);
                index = node.parent;
            }
            path.reverse();
            path.into()
        });
        Arc::clone(path)
    }
}

pub(crate) use activity::Busy;
pub use activity::Reading;
pub use cost::{measure, Cost, SpanCost};

/// Changes the top-level subtree sampling probability for future entries.
///
/// Existing active subtrees keep their prior decision. Use
/// `ConfigBuilder` for startup configuration and file output.
pub fn set_sample_rate(rate: f64) -> Result<(), &'static str> {
    if !rate.is_finite() || !(0.0..=1.0).contains(&rate) {
        return Err("sample rate must be finite and between 0 and 1");
    }
    registry()
        .sample_rate_bits
        .store(rate.to_bits(), Ordering::Relaxed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Still;

    impl Edge for Still {
        fn now(&self) -> u64 {
            1
        }
    }

    #[test]
    fn chain_trie_reuses_one_path_for_recursive_calls() {
        let mut state = ThreadState::new(Still, None, Cost::default());
        static A: SpanDescriptor = SpanDescriptor::new("a", "test.rs", 1, &[]);
        let first = state.enter(&A, false);
        let second = state.enter(&A, false);
        let third = state.enter(&A, false);
        assert_eq!(state.intern.len(), 3);
        let deepest = state.frames.last().unwrap().chain;
        let mut paths = ChainPaths::new(lock(&registry().chains).nodes.clone());
        assert_eq!(paths.get(deepest).len(), 3);
        for kind in [third, second, first] {
            if let GuardKind::Active(id) = kind {
                state.finish(id, false);
            }
        }
        let again = state.enter(&A, false);
        assert_eq!(state.intern.len(), 3);
        if let GuardKind::Active(id) = again {
            state.finish(id, false);
        }
    }

    #[test]
    fn sampling_rate_extremes_keep_or_drop_whole_subtrees() {
        let mut state = ThreadState::new(Still, None, Cost::default());
        static A: SpanDescriptor = SpanDescriptor::new("a", "test.rs", 2, &[]);
        assert!(!state.select(0.0));
        assert!(state.select(1.0));
        // Explicit suppression is inherited by nested entries.
        state.suppressed_depth = 1;
        assert!(matches!(state.enter(&A, false), GuardKind::Suppressed));
        assert_eq!(state.suppressed_depth, 2);
    }

    fn record(intervals: usize) -> RootRecord {
        let interval = Interval {
            id: 1,
            parent: None,
            chain: 0,
            thread: 0,
            start_ns: 0,
            end_ns: 1,
        };
        RootRecord {
            uid: String::new(),
            span: 0,
            thread: 0,
            start_ns: 0,
            duration_ns: 1,
            metrics: BTreeMap::new(),
            attributes: BTreeMap::new(),
            outcome: None,
            chains: HashMap::from([(0, RootChain::default())]),
            cancelled: false,
            incomplete: false,
            rss_entry_kb: 0,
            rss_exit_kb: 0,
            memory: Memory::default(),
            invocation: 1,
            invocations: Arc::new(vec![interval; intervals]),
            events: Arc::default(),
            evidence_lost: false,
            evidence_truncated: false,
            #[cfg(feature = "dataflow")]
            flow: Arc::default(),
        }
    }

    #[test]
    fn root_retention_releases_old_intervals_then_evicts_old_roots() {
        let bare = record(0).bytes();
        let full = record(100).bytes();
        let budget = full * 2 + bare * 4;
        let mut roots = RetainedRoots::default();
        let mut evicted = 0;
        for _ in 0..50 {
            evicted += roots.push(record(100), 1_000, budget);
            assert!(roots.bytes <= budget);
            let actual = roots.records.iter().map(|root| root.bytes()).sum::<usize>();
            assert_eq!(roots.bytes, actual);
        }
        assert_eq!(roots.records.len() as u64 + evicted, 50);
        assert!(evicted > 0);
        // The newest root is intact, and every loss is flagged.
        assert_eq!(roots.records.back().unwrap().invocations.len(), 100);
        assert!(roots
            .records
            .iter()
            .all(|root| root.evidence_truncated == root.invocations.is_empty()));

        let mut roots = RetainedRoots::default();
        let evicted = (0..5)
            .map(|_| roots.push(record(1), 2, budget))
            .sum::<u64>();
        assert_eq!((roots.records.len(), evicted), (2, 3));
        assert_eq!(roots.push(record(1), 0, budget), 1);
    }
}
