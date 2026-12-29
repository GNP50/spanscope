//! What a language package can call. Every function forwards to `spanscope-core`.
//!
//! UniFFI catches a panic in any function here and raises it in the calling language as
//! an internal error, so no panic crosses the border.

use spanscope_core::config::ConfigBuilder;
use spanscope_core::ingest::{self, wire::CONTRACT_VERSION, Refused};
use spanscope_core::profile;
use spanscope_core::report::{command, Name};
use spanscope_core::runtime::SpanCost;

uniffi::setup_scaffolding!();

/// Why a call failed.
#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum SpanscopeError {
    /// The settings are not valid, or collection was already started.
    Config(String),
    /// Nothing is collected: `start` was not called, or not in this process.
    NotCollecting,
    /// There is no such track.
    UnknownTrack,
    /// Too many different names were registered.
    TooManyNames,
    /// The profile was not written.
    Export(String),
}

impl std::fmt::Display for SpanscopeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Config(message) | Self::Export(message) => message,
            Self::NotCollecting => "spanscope does not collect in this process",
            Self::UnknownTrack => "no such track",
            Self::TooManyNames => "too many different names",
        })
    }
}

impl std::error::Error for SpanscopeError {}

impl From<Refused> for SpanscopeError {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::NotCollecting => Self::NotCollecting,
            Refused::UnknownTrack => Self::UnknownTrack,
        }
    }
}

/// Encoding of the profile file.
#[derive(Clone, Copy, uniffi::Enum)]
pub enum OutputFormat {
    /// JSON.
    Json,
    /// JSON compressed with gzip.
    Gzip,
    /// A summary to read in a terminal.
    Text,
}

/// What the language can run at the same time in one process.
#[derive(Clone, Copy, uniffi::Enum)]
pub enum Parallelism {
    /// Threads compute at the same time.
    Threads,
    /// Threads exist, but only one of them runs code of the language at a time.
    Waits,
    /// One thread: only asynchronous waits overlap.
    Async,
}

/// Who writes the events.
#[derive(uniffi::Record)]
pub struct Runtime {
    /// Lowercase name of the language, such as `python`.
    pub language: String,
    /// Version of its runtime.
    pub version: String,
    /// Name of the spanscope package.
    pub package: String,
    /// Version of the spanscope package.
    pub package_version: String,
    /// `None` when unknown.
    pub parallelism: Option<Parallelism>,
}

/// Settings of `ConfigBuilder`. What is `None` comes from `SPANSCOPE_*`, then from the
/// defaults.
#[derive(Default, uniffi::Record)]
pub struct Config {
    /// What the clock of the events says now. They need not start at zero.
    #[uniffi(default = 0)]
    pub origin_ns: u64,
    /// Destination path.
    #[uniffi(default = None)]
    pub output: Option<String>,
    /// Encoding of the file.
    #[uniffi(default = None)]
    pub format: Option<OutputFormat>,
    /// Probability of retaining each run.
    #[uniffi(default = None)]
    pub sample_rate: Option<f64>,
    /// Number of runs kept with their details.
    #[uniffi(default = None)]
    pub max_roots: Option<u32>,
    /// Leaves the cost of tracing out of exclusive times.
    #[uniffi(default = None)]
    pub subtract_overhead: Option<bool>,
    /// Allows replacing an existing file.
    #[uniffi(default = None)]
    pub overwrite: Option<bool>,
    /// Name of the program.
    #[uniffi(default = None)]
    pub program: Option<String>,
    /// Version of the program.
    #[uniffi(default = None)]
    pub version: Option<String>,
    /// Git revision of the program.
    #[uniffi(default = None)]
    pub git_sha: Option<String>,
}

/// Version of the event format and of these functions. A package refuses a library with
/// another one.
#[uniffi::export]
pub fn contract_version() -> u32 {
    CONTRACT_VERSION
}

/// Starts the collection, once per process.
#[uniffi::export]
pub fn start(config: Config, runtime: Runtime) -> Result<(), SpanscopeError> {
    let mut builder = ConfigBuilder::new();
    if let Some(output) = config.output {
        builder = builder.output(output);
    }
    if let Some(format) = config.format {
        builder = builder.format(match format {
            OutputFormat::Json => spanscope_core::config::OutputFormat::Json,
            OutputFormat::Gzip => spanscope_core::config::OutputFormat::Gzip,
            OutputFormat::Text => spanscope_core::config::OutputFormat::Text,
        });
    }
    if let Some(rate) = config.sample_rate {
        builder = builder.sample_rate(rate);
    }
    if let Some(limit) = config.max_roots {
        builder = builder.max_roots(limit as usize);
    }
    if let Some(enabled) = config.subtract_overhead {
        builder = builder.subtract_overhead(enabled);
    }
    if let Some(enabled) = config.overwrite {
        builder = builder.overwrite(enabled);
    }
    if let Some(program) = config.program {
        builder = builder.program(program);
    }
    if let Some(version) = config.version {
        builder = builder.version(version);
    }
    if let Some(revision) = config.git_sha {
        builder = builder.git_sha(revision);
    }
    let runtime = profile::Runtime {
        language: runtime.language,
        version: runtime.version,
        package: runtime.package,
        package_version: runtime.package_version,
        parallelism: runtime.parallelism.map(|parallelism| match parallelism {
            Parallelism::Threads => profile::Parallelism::Threads,
            Parallelism::Waits => profile::Parallelism::Waits,
            Parallelism::Async => profile::Parallelism::Async,
        }),
    };
    ingest::start(builder, runtime).map_err(|error| SpanscopeError::Config(error.to_string()))?;
    ingest::set_origin(config.origin_ns);
    Ok(())
}

/// Registers a place in the code, once.
#[uniffi::export]
pub fn site(
    name: String,
    file: String,
    line: u32,
    tags: Vec<String>,
) -> Result<u32, SpanscopeError> {
    ingest::site(&name, &file, line, &tags).ok_or(SpanscopeError::TooManyNames)
}

/// Registers the name of a metric, an attribute, a datum, or a cache.
#[uniffi::export]
pub fn intern(text: String) -> Result<u32, SpanscopeError> {
    ingest::intern(&text).ok_or(SpanscopeError::TooManyNames)
}

/// Opens an ordered stream of events, named like the thread that writes it.
#[uniffi::export]
pub fn track_open(name: Option<String>) -> Result<u32, SpanscopeError> {
    Ok(ingest::open_track(name)?)
}

/// Ends a track. Calls that are still open count as cancelled.
#[uniffi::export]
pub fn track_close(track: u32) -> Result<(), SpanscopeError> {
    Ok(ingest::close_track(track)?)
}

/// Reads a block of events from memory of the caller, without a copy.
///
/// The caller guarantees that `len` bytes at `address` are readable and that nobody
/// writes them until this returns. UniFFI has no way to express that, so the function
/// looks safe to the generated code; the packages call it only with their own buffers.
#[uniffi::export]
pub fn submit_at(track: u32, address: u64, len: u64) -> Result<(), SpanscopeError> {
    let (address, len) = (address as usize as *const u8, len as usize);
    if address.is_null() || len > isize::MAX as usize {
        return Ok(ingest::submit(track, &[])?);
    }
    // SAFETY: not null, not longer than an allocation can be, and readable and unchanged
    // for the duration of this call by the contract above.
    let block = unsafe { std::slice::from_raw_parts(address, len) };
    Ok(ingest::submit(track, block)?)
}

/// Reads a block of events, for languages that cannot give an address.
#[uniffi::export]
pub fn submit_bytes(track: u32, block: Vec<u8>) -> Result<(), SpanscopeError> {
    Ok(ingest::submit(track, &block)?)
}

/// Counts events that the package could not keep.
#[uniffi::export]
pub fn lose(events: u64) {
    ingest::lose(events);
}

/// Tells what tracing one call costs, as measured by the package: inside the time that
/// the call reports, and in all. The engine takes it out of the exclusive times.
#[uniffi::export]
pub fn calibrate(inner_ns: u64, outer_ns: u64, root_inner_ns: u64, root_outer_ns: u64) {
    ingest::calibrate(SpanCost {
        inner_ns,
        outer_ns,
        root_inner_ns,
        root_outer_ns,
    });
}

/// What the report command did. The package prints the texts, because the output of its
/// language is not always the one of the process.
#[derive(uniffi::Record)]
pub struct ReportOutcome {
    /// Whether the exit code is zero.
    pub success: bool,
    /// Text for the standard output: the path of the report, or the help.
    pub output: String,
    /// Text for the standard error.
    pub errors: String,
}

/// Runs `spanscope report` with these arguments, the ones of `cargo spanscope`.
#[uniffi::export]
pub fn report(arguments: Vec<String>) -> ReportOutcome {
    let name = Name {
        command: "spanscope report",
        program: "spanscope",
        version: env!("CARGO_PKG_VERSION"),
    };
    let arguments = arguments.into_iter().map(Into::into).collect::<Vec<_>>();
    let outcome = command(name, &arguments);
    ReportOutcome {
        success: outcome.success,
        output: outcome.output,
        errors: outcome.errors,
    }
}

/// Writes the profile of everything handed over until now and returns its path. Calls
/// that are open on track `current` are the caller's own and are not reported as pending.
#[uniffi::export]
pub fn flush(current: Option<u32>, now_ns: u64) -> Result<String, SpanscopeError> {
    ingest::flush(current, now_ns)
        .map(|path| path.to_string_lossy().into_owned())
        .map_err(|error| SpanscopeError::Export(error.to_string()))
}
