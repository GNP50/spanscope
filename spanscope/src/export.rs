//! Deterministic profile export and best-effort normal-exit flushing.
//!
//! Explicit [`flush`] is the reliable lifecycle boundary. Automatic flushing
//! runs only after [`crate::config::ConfigBuilder::init`] and normal process exit;
//! aborts, signals, and forced termination cannot promise a report.

use crate::collection::Snapshot;
use crate::config::Config;
use crate::edge::Rust;
use spanscope_core::config::Platform;
pub use spanscope_core::export::ExportError;
use std::path::PathBuf;

/// Snapshots and writes the configured destination. Repeated calls replace the
/// prior file atomically and contain all observations published so far. See
/// [`write_snapshot`] for symbolic links, devices, and pipes.
pub fn flush() -> Result<PathBuf, ExportError> {
    spanscope_core::export::flush(crate::runtime::current())
}

/// Writes one already-published snapshot with the supplied configuration.
///
/// The destination's previous contents survive serialization and I/O failures.
/// A symbolic link keeps pointing at its target, which receives the profile.
/// Destinations that are not regular files, such as `/dev/stdout` or a named
/// pipe, are written to directly.
pub fn write_snapshot(snapshot: &Snapshot, config: &Config) -> Result<PathBuf, ExportError> {
    Rust::install();
    spanscope_core::export::write_snapshot(snapshot, config)
}
