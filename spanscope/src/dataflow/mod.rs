//! `#[trace(flow)]`: which declared data each invocation read and wrote.
//!
//! Recording happens around the function body, in windows that the evidence
//! excludes from the invocation's own time. Nothing is recorded outside a root.

mod graph;
mod identity;

pub(crate) use graph::{depths, Graph};
pub use identity::{levels, Identify, Identity, Place, Region, NOWHERE};

use std::sync::{Arc, OnceLock};

/// Limits read once from the environment.
struct Limits {
    accesses: usize,
    min_bytes: u64,
}

fn limits() -> &'static Limits {
    static LIMITS: OnceLock<Limits> = OnceLock::new();
    LIMITS.get_or_init(|| {
        let number = |name: &str, default: usize| {
            std::env::var(name)
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(default)
        };
        Limits {
            accesses: number("SPANSCOPE_FLOW_LIMIT", 16_384),
            min_bytes: number("SPANSCOPE_FLOW_MIN_BYTES", 16) as u64,
        }
    })
}

/// One declared argument or result, as it was at that moment.
#[derive(Debug)]
pub(crate) struct Access {
    pub(crate) name: &'static str,
    pub(crate) identity: Identity,
    pub(crate) region: Region,
}

/// Accesses of one invocation on entry, or on exit.
#[derive(Debug)]
pub(crate) struct Record {
    pub(crate) invocation: u64,
    pub(crate) thread: u32,
    /// Bounds of the recording itself, on the evidence clock.
    pub(crate) start_ns: u64,
    pub(crate) end_ns: u64,
    /// Whether these are the writes on exit rather than the reads on entry.
    pub(crate) exit: bool,
    pub(crate) accesses: Vec<Access>,
}

impl Record {
    fn len(&self) -> usize {
        self.accesses
            .iter()
            .map(|access| access.identity.objects.len().max(1))
            .sum()
    }

    pub(crate) fn bytes(&self) -> usize {
        let objects = |access: &Access| {
            access
                .identity
                .objects
                .iter()
                .map(|object| size_of::<identity::Object>() + object.key.len())
                .sum::<usize>()
        };
        size_of::<Self>()
            + self
                .accesses
                .iter()
                .map(|access| size_of::<Access>() + objects(access))
                .sum::<usize>()
    }
}

/// Bounded records of one root.
#[derive(Clone, Debug, Default)]
pub(crate) struct Log {
    pub(crate) records: Vec<Arc<Record>>,
    pub(crate) bytes: usize,
    pub(crate) truncated: bool,
    accesses: usize,
}

impl Log {
    /// Whether the record fits; the caller reserves its bytes before `push`.
    pub(crate) fn admits(&mut self, record: &Record) -> bool {
        // Whatever follows a gap could depend on it, so recording stops there.
        self.truncated |= self.accesses + record.len() > limits().accesses;
        !self.truncated
    }

    pub(crate) fn push(&mut self, record: &Arc<Record>) {
        self.accesses += record.len();
        self.bytes += record.bytes();
        self.records.push(Arc::clone(record));
    }

    pub(crate) fn release(&mut self) {
        *self = Self {
            truncated: self.truncated || !self.records.is_empty(),
            ..Self::default()
        };
    }
}

/// State of one instrumented call between its entry and its exit.
pub struct FlowCall {
    invocation: Option<u64>,
}

impl FlowCall {
    /// Finds the invocation being recorded, if any root observes it.
    pub fn enter() -> Self {
        Self {
            invocation: crate::runtime::observed_invocation(),
        }
    }

    /// Starts recording accesses, or returns `None` when nobody observes them.
    pub fn phase(&self, exit: bool) -> Option<Phase> {
        let invocation = self.invocation?;
        #[cfg(feature = "alloc-tracker")]
        let pause = crate::allocation::Pause::new();
        let (thread, start_ns) = crate::runtime::evidence_now()?;
        Some(Phase {
            record: Some(Record {
                invocation,
                thread,
                start_ns,
                end_ns: start_ns,
                exit,
                accesses: Vec::new(),
            }),
            #[cfg(feature = "alloc-tracker")]
            _pause: pause,
        })
    }
}

/// Collects the accesses of one entry or exit and records them when dropped.
pub struct Phase {
    record: Option<Record>,
    #[cfg(feature = "alloc-tracker")]
    _pause: crate::allocation::Pause,
}

impl Phase {
    fn access(&mut self, name: &'static str, identity: Identity, region: Region) {
        if let Some(record) = &mut self.record {
            record.accesses.push(Access {
                name,
                identity,
                region,
            });
        }
    }

    /// Records a value read by the function.
    pub fn read(&mut self, name: &'static str, identity: Identity, region: Region) {
        self.access(name, identity, region);
    }

    /// Records a value left behind by the function.
    pub fn write(&mut self, name: &'static str, identity: Identity, region: Region) {
        self.access(name, identity, region);
    }
}

impl Drop for Phase {
    fn drop(&mut self) {
        // A panic while hashing leaves the call without this record: partial.
        if let (Some(record), false) = (self.record.take(), std::thread::panicking()) {
            crate::runtime::record_flow(record);
        }
    }
}
