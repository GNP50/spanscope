//! `#[trace(flow)]`: which declared data each invocation read and wrote.
//!
//! Recording happens around the function body, in windows that the evidence
//! excludes from the invocation's own time. Nothing is recorded outside a root.

mod graph;
mod identity;

pub(crate) use graph::{depths, Graph};
pub use identity::{Content, Identity, Meter, Object, Region, MIN_VARIETY, NOWHERE};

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
pub struct Access {
    pub name: &'static str,
    pub identity: Identity,
    pub region: Region,
}

/// Accesses of one invocation on entry, or on exit.
#[derive(Debug)]
pub struct Record {
    pub invocation: u64,
    pub thread: u32,
    /// Bounds of the recording itself, on the evidence clock.
    pub start_ns: u64,
    pub end_ns: u64,
    /// Whether these are the writes on exit rather than the reads on entry.
    pub exit: bool,
    pub accesses: Vec<Access>,
}

impl Record {
    fn len(&self) -> usize {
        self.accesses
            .iter()
            .map(|access| access.identity.objects.len().max(1))
            .sum()
    }

    pub fn bytes(&self) -> usize {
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
pub struct Log {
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
