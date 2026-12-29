//! Spans that arrive as events from a program in another language.
//!
//! A package writes records into a buffer and hands it over when it is full. Every
//! track is one ordered stream of events with its own thread state, so events drive
//! the same state machine as the guards of a Rust program. Nothing here trusts its
//! input: a malformed record is dropped and counted.

mod names;
mod stream;
mod value;
pub mod wire;

pub use names::{intern, keep, name, site};
pub use value::{fingerprint, Value};

use crate::config::{ConfigBuilder, ConfigError, Platform};
use crate::host::{install, Host};
use crate::profile::{MemoFunction, Runtime};
use crate::runtime::{drop_records, lock, SpanCost};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

/// Latest time of any event, which is the only clock there is.
static LATEST: AtomicU64 = AtomicU64::new(0);
/// What the clock of the events said when the collection started.
static ORIGIN: AtomicU64 = AtomicU64::new(0);
/// Process that started the collection. A forked child must not go on with it.
static PROCESS: AtomicU32 = AtomicU32::new(0);
/// Set by the first `ALLOCATED` record, so that the profile says whether bytes were counted.
static COUNTED: AtomicBool = AtomicBool::new(false);
static COST: Mutex<Option<SpanCost>> = Mutex::new(None);
static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static CACHES: Mutex<BTreeMap<u32, MemoFunction>> = Mutex::new(BTreeMap::new());

type Track = Arc<Mutex<stream::Track>>;
static TRACKS: RwLock<Vec<Option<Track>>> = RwLock::new(Vec::new());

/// Why a call into the engine did nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refused {
    /// `start` was not called, or this process was forked after it.
    NotCollecting,
    /// No such track.
    UnknownTrack,
}

/// The host of a program whose events carry their own time.
pub struct Events;

impl Platform for Events {
    fn install() {
        install(Host {
            span_cost: cost,
            memo_functions: || lock(&CACHES).values().cloned().collect(),
            #[cfg(feature = "viewer")]
            open_report: Some(crate::host_viewer::open_report),
            ..Host::new(|| LATEST.load(Ordering::Relaxed))
        });
    }
}

fn cost() -> SpanCost {
    if crate::config::subtract_overhead() {
        lock(&COST).unwrap_or_default()
    } else {
        SpanCost::default()
    }
}

/// The language of the program; `None` for Rust.
pub(crate) fn runtime() -> Option<&'static Runtime> {
    RUNTIME.get()
}

pub(crate) fn counts_allocations() -> bool {
    COUNTED.load(Ordering::Relaxed)
}

/// Starts the collection.
pub fn start(config: ConfigBuilder<Events>, runtime: Runtime) -> Result<(), ConfigError> {
    // The package flushes at the end of the program, while its runtime still works.
    config.init()?;
    let _ = RUNTIME.set(runtime);
    PROCESS.store(std::process::id(), Ordering::Release);
    Ok(())
}

/// Tells what the clock of the events says now, if it does not start at zero.
/// Subtracting it here is cheaper than once per event in the package.
pub fn set_origin(now_ns: u64) {
    ORIGIN.store(now_ns, Ordering::Relaxed);
}

/// Whether this process collects.
pub fn is_collecting() -> bool {
    PROCESS.load(Ordering::Acquire) == std::process::id()
}

/// Sets what tracing a call costs, for the tracks opened from now on.
pub fn calibrate(cost: SpanCost) {
    *lock(&COST) = Some(cost);
}

/// Opens an ordered stream of events, named like the thread that writes it.
pub fn open_track(name: Option<String>) -> Result<u32, Refused> {
    if !is_collecting() {
        return Err(Refused::NotCollecting);
    }
    let track = Arc::new(Mutex::new(stream::Track::new(name)));
    let mut tracks = TRACKS.write().unwrap_or_else(PoisonError::into_inner);
    let id = u32::try_from(tracks.len()).map_err(|_| Refused::UnknownTrack)?;
    tracks.push(Some(track));
    Ok(id)
}

fn track(id: u32) -> Result<Track, Refused> {
    if !is_collecting() {
        return Err(Refused::NotCollecting);
    }
    let tracks = TRACKS.read().unwrap_or_else(PoisonError::into_inner);
    let track = tracks.get(id as usize).cloned().flatten();
    track.ok_or(Refused::UnknownTrack)
}

/// Ends a track. Calls still open count as cancelled and lost.
pub fn close_track(id: u32) -> Result<(), Refused> {
    let stream = track(id)?;
    {
        let mut tracks = TRACKS.write().unwrap_or_else(PoisonError::into_inner);
        tracks[id as usize] = None;
    }
    lock(&stream).close();
    Ok(())
}

/// Reads the records of one block, in order.
pub fn submit(id: u32, block: &[u8]) -> Result<(), Refused> {
    let track = track(id)?;
    let latest = stream::read(&mut lock(&track), block, ORIGIN.load(Ordering::Relaxed));
    LATEST.fetch_max(latest, Ordering::Relaxed);
    Ok(())
}

/// Counts events that the package had to throw away.
pub fn lose(records: u64) {
    if is_collecting() {
        drop_records(records);
    }
}

fn count_cache(name: u32, operation: u64, value: u64) -> Option<()> {
    let mut caches = lock(&CACHES);
    let label = names::name(name)?;
    let cache = caches.entry(name).or_insert_with(|| MemoFunction {
        name: label.to_owned(),
        hits: 0,
        misses: 0,
        inserts: 0,
        evictions: 0,
        bypasses: 0,
        verify_failures: 0,
        entries: 0,
        bytes: 0,
    });
    let counter = match operation {
        wire::memo::HIT => &mut cache.hits,
        wire::memo::MISS => &mut cache.misses,
        wire::memo::INSERT => &mut cache.inserts,
        wire::memo::EVICTION => &mut cache.evictions,
        wire::memo::BYPASS => &mut cache.bypasses,
        wire::memo::VERIFY_FAILURE => &mut cache.verify_failures,
        wire::memo::ENTRIES => {
            cache.entries = value;
            return Some(());
        }
        wire::memo::BYTES => {
            cache.bytes = value;
            return Some(());
        }
        _ => return None,
    };
    *counter = counter.saturating_add(value);
    Some(())
}

/// Writes the profile at time `now_ns`. Calls still open on `current` are not reported
/// as pending, because the caller knows about them.
pub fn flush(current: Option<u32>, now_ns: u64) -> Result<PathBuf, crate::export::ExportError> {
    if !is_collecting() {
        return Err(crate::export::ExportError::NotInitialized);
    }
    let now_ns = now_ns.saturating_sub(ORIGIN.load(Ordering::Relaxed));
    LATEST.fetch_max(now_ns, Ordering::Relaxed);
    let current = current
        .and_then(|id| track(id).ok())
        .and_then(|track| lock(&track).id());
    crate::export::flush(current)
}
