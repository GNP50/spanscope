//! What the engine asks of a Rust program: its clocks and its observers.
#![allow(unsafe_code)]

use spanscope_core::config::{ConfigError, Platform};
use spanscope_core::host::{install, Edge, Host};
use spanscope_core::runtime::{self as engine, Cost, Reading};
#[cfg(spanscope_fake_clock)]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::OnceLock;
#[cfg(not(spanscope_fake_clock))]
use std::time::Instant;

#[cfg(not(spanscope_fake_clock))]
static START: OnceLock<Instant> = OnceLock::new();

/// Nanoseconds since the first use of the profiler.
#[cfg(not(spanscope_fake_clock))]
#[inline]
pub(crate) fn now() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

#[cfg(spanscope_fake_clock)]
pub(crate) fn now() -> u64 {
    clock::NOW.load(Ordering::Relaxed)
}

/// The clock of the programs in `conformance/`: time passes only when they say so.
#[cfg(spanscope_fake_clock)]
pub mod clock {
    use super::{AtomicU64, Ordering};

    pub(super) static NOW: AtomicU64 = AtomicU64::new(0);

    /// Lets time pass.
    pub fn advance(nanoseconds: u64) {
        NOW.fetch_add(nanoseconds, Ordering::Relaxed);
    }
}

/// The calls of one thread.
pub(crate) struct Thread;

impl Edge for Thread {
    #[inline]
    fn now(&self) -> u64 {
        now()
    }

    fn processor(&self) -> Option<Reading> {
        processor()
    }

    #[cfg(feature = "sampler")]
    #[inline]
    fn set_chain(&self, chain: Option<u32>) {
        crate::sampler::set_chain(chain);
    }

    #[cfg(feature = "io-tracker")]
    #[inline]
    fn take_io(&self) -> Option<spanscope_core::io::Calls> {
        crate::io::take()
    }
}

/// The host for Rust programs.
pub struct Rust;

impl Platform for Rust {
    fn install() {
        install(Host {
            processor,
            pause,
            resume,
            at_exit: register_exit_hook,
            span_cost: || cost().into(),
            #[cfg(feature = "alloc-tracker")]
            heap_tracked: crate::allocation::observed,
            #[cfg(feature = "memo")]
            memo_functions: crate::memo::profile_functions,
            #[cfg(feature = "viewer")]
            open_report: Some(spanscope_core::host_viewer::open_report),
            #[cfg(feature = "io-tracker")]
            io_operations: &crate::io::OPERATIONS,
            #[cfg(feature = "sampler")]
            start_sampler: crate::sampler::start,
            #[cfg(feature = "sampler")]
            sampling: crate::sampler::snapshot,
            #[cfg(feature = "sampler")]
            sources: concat!(env!("CARGO_MANIFEST_DIR"), "/src"),
            ..Host::new(now)
        });
    }
}

/// Measures the cost of a call once per process, unless the correction is off.
pub(crate) fn cost() -> Cost {
    static COST: OnceLock<Cost> = OnceLock::new();
    *COST.get_or_init(|| {
        if spanscope_core::config::subtract_overhead() {
            engine::measure(|| Thread)
        } else {
            Cost::default()
        }
    })
}

/// One bit for each observer that was already paused.
fn pause() -> u8 {
    #[allow(unused_mut)]
    let mut paused = 0;
    #[cfg(feature = "io-tracker")]
    {
        paused |= u8::from(crate::io::pause(true));
    }
    #[cfg(feature = "sampler")]
    {
        paused |= u8::from(crate::sampler::pause(true)) << 1;
    }
    #[cfg(feature = "alloc-tracker")]
    {
        paused |= u8::from(crate::allocation::pause(true)) << 2;
    }
    paused
}

fn resume(paused: u8) {
    #[cfg(feature = "io-tracker")]
    crate::io::pause(paused & 1 != 0);
    #[cfg(feature = "sampler")]
    crate::sampler::pause(paused & 2 != 0);
    #[cfg(feature = "alloc-tracker")]
    crate::allocation::pause(paused & 4 != 0);
    let _ = paused;
}

/// The clock and the processor time of all threads of the process so far.
#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(spanscope_fake_clock)
))]
fn processor() -> Option<Reading> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the pointer is valid for the duration of the call.
    let status = unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut time) };
    (status == 0).then(|| Reading {
        now_ns: now(),
        cpu_ns: time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64,
    })
}

#[cfg(any(
    not(any(target_os = "linux", target_os = "macos")),
    spanscope_fake_clock
))]
fn processor() -> Option<Reading> {
    None
}

static EXIT_RUNNING: AtomicBool = AtomicBool::new(false);
/// Process that registered the exit hook.
static EXIT_PROCESS: AtomicU32 = AtomicU32::new(0);

#[cfg(any(unix, windows))]
fn register_exit_hook() -> Result<(), ConfigError> {
    EXIT_PROCESS.store(std::process::id(), Ordering::Release);
    // SAFETY: the callback has C ABI, no captures, and contains all panics.
    if unsafe { libc::atexit(exit_flush) } == 0 {
        Ok(())
    } else {
        Err(ConfigError("could not register normal-exit flush".into()))
    }
}

#[cfg(not(any(unix, windows)))]
fn register_exit_hook() -> Result<(), ConfigError> {
    Err(ConfigError(
        "normal-exit flush is unsupported on this platform".into(),
    ))
}

#[cfg(any(unix, windows))]
extern "C" fn exit_flush() {
    // A forked child inherits this hook. It must not replace its parent's profile,
    // and a lock held by another thread during the fork would never be released.
    if EXIT_PROCESS.load(Ordering::Acquire) != std::process::id()
        || EXIT_RUNNING.swap(true, Ordering::AcqRel)
    {
        return;
    }
    let _ = std::panic::catch_unwind(|| {
        // Thread-local state of the host may already be destroyed.
        let _ = spanscope_core::export::flush(None);
    });
}

#[cfg(all(test, feature = "sampler"))]
mod tests {
    use super::*;

    #[test]
    fn samples_never_carry_the_chain_of_the_measurement() {
        Rust::install();
        engine::measure(|| Thread);
        assert_eq!(crate::sampler::sampled_chain(), Some(None));
    }
}
