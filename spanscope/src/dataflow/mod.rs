//! `#[trace(flow)]`: which declared data each invocation read and wrote.
//!
//! Recording happens around the function body, in windows that the evidence
//! excludes from the invocation's own time. Nothing is recorded outside a root.

mod identity;

pub use identity::{levels, Identify, Identity, Place, Region, NOWHERE};

use spanscope_core::dataflow::{Access, Record};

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
