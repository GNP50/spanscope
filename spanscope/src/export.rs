//! Deterministic profile export and best-effort normal-exit flushing.
#![allow(unsafe_code)]
//!
//! Explicit [`flush`] is the reliable lifecycle boundary. Automatic flushing
//! runs only after [`crate::config::ConfigBuilder::init`] and normal process exit;
//! aborts, signals, and forced termination cannot promise a report.

use crate::config::{Config, ConfigError, OutputFormat};
use crate::evidence::Causality;
use crate::profile;
use crate::runtime::{self, ChainSnapshot, Snapshot};
use crate::stats::{MemoryStats, Stats};
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::ser::{SerializeSeq, SerializeStruct};
use serde::{Serialize, Serializer};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static FLUSH_LOCK: Mutex<()> = Mutex::new(());
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
static EXIT_RUNNING: AtomicBool = AtomicBool::new(false);
/// Process that registered the exit hook.
static EXIT_PROCESS: AtomicU32 = AtomicU32::new(0);

/// Export failure with I/O or serialization context.
#[derive(Debug)]
pub enum ExportError {
    /// Profiler configuration has not been installed.
    NotInitialized,
    /// File-system operation failed.
    Io(io::Error),
    /// JSON serialization failed.
    Json(serde_json::Error),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotInitialized => write!(f, "call ConfigBuilder::init before flush"),
            Self::Io(error) => error.fmt(f),
            Self::Json(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ExportError {}

impl From<io::Error> for ExportError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for ExportError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

/// Snapshots and writes the configured destination. Repeated calls replace the
/// prior file atomically and contain all observations published so far. See
/// [`write_snapshot`] for symbolic links, devices, and pipes.
pub fn flush() -> Result<PathBuf, ExportError> {
    flush_inner(false)
}

fn flush_inner(at_exit: bool) -> Result<PathBuf, ExportError> {
    #[cfg(feature = "io-tracker")]
    let _io_pause = crate::io::Pause::new();
    #[cfg(feature = "sampler")]
    let _sampler_pause = crate::sampler::Pause::new();
    let config = crate::config::configured().ok_or(ExportError::NotInitialized)?;
    let _lock = FLUSH_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let snapshot = if at_exit {
        runtime::snapshot_at_exit()
    } else {
        runtime::snapshot()
    };
    let output = write_snapshot(&snapshot, config)?;
    if std::env::var("SPANSCOPE_OPEN").is_ok_and(|value| value == "1") {
        #[cfg(feature = "viewer")]
        match crate::host_viewer::emit_viewer(&output, config.format, config.overwrite) {
            Ok(report) => crate::host_viewer::open_browser(&report),
            Err(error) => eprintln!("spanscope: could not create viewer: {error}"),
        }
        #[cfg(not(feature = "viewer"))]
        eprintln!(
            "spanscope: SPANSCOPE_OPEN=1 requires the `viewer` feature; profile written to {}",
            output.display()
        );
    }
    Ok(output)
}

/// Writes one already-published snapshot with the supplied configuration.
///
/// The destination's previous contents survive serialization and I/O failures.
/// A symbolic link keeps pointing at its target, which receives the profile.
/// Destinations that are not regular files, such as `/dev/stdout` or a named
/// pipe, are written to directly.
pub fn write_snapshot(snapshot: &Snapshot, config: &Config) -> Result<PathBuf, ExportError> {
    #[cfg(feature = "io-tracker")]
    let _io_pause = crate::io::Pause::new();
    #[cfg(feature = "sampler")]
    let _sampler_pause = crate::sampler::Pause::new();
    let view = ExportView::new(snapshot, config);
    match destination(&config.output)? {
        Destination::File(path) => write_atomically(&path, config.overwrite, |file| {
            serialize(file, &view, config.format)
        })?,
        Destination::Stream => {
            // Appending keeps what the program already printed when its standard
            // output is redirected to a regular file.
            let stream = OpenOptions::new().append(true).open(&config.output)?;
            serialize(&stream, &view, config.format)?;
        }
    }
    Ok(config.output.clone())
}

fn serialize(file: &File, view: &ExportView<'_>, format: OutputFormat) -> Result<(), ExportError> {
    let mut writer = BufWriter::new(file);
    match format {
        OutputFormat::Json => {
            serde_json::to_writer(&mut writer, view)?;
            writer.write_all(b"\n")?;
        }
        OutputFormat::Gzip => {
            let mut encoder = BufWriter::new(GzEncoder::new(writer, Compression::default()));
            serde_json::to_writer(&mut encoder, view)?;
            encoder.write_all(b"\n")?;
            writer = encoder
                .into_inner()
                .map_err(io::IntoInnerError::into_error)?
                .finish()?;
        }
        OutputFormat::Text => write_text(&mut writer, view)?,
    }
    writer.flush()?;
    Ok(())
}

/// Where a configured output path leads.
pub(crate) enum Destination {
    /// A regular file, or a path where one can be created.
    File(PathBuf),
    /// A device, pipe, or inherited descriptor that must not be replaced.
    Stream,
}

/// Follows symbolic links, so that writing never replaces the link itself.
pub(crate) fn destination(output: &Path) -> io::Result<Destination> {
    const MAX_LINKS: usize = 40;
    let mut path = output.to_path_buf();
    for _ in 0..MAX_LINKS {
        // These name an open descriptor of this process, whatever its type.
        let descriptor = ["/proc", "/dev/fd", "/dev/stdout", "/dev/stderr"];
        if cfg!(unix) && descriptor.iter().any(|prefix| path.starts_with(prefix)) {
            return Ok(Destination::Stream);
        }
        let kind = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata.file_type(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Destination::File(path));
            }
            Err(error) => return Err(error),
        };
        if !kind.is_symlink() {
            return Ok(if kind.is_file() || kind.is_dir() {
                Destination::File(path)
            } else {
                Destination::Stream
            });
        }
        let target = fs::read_link(&path)?;
        path = path.parent().unwrap_or(Path::new("")).join(target);
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "too many symbolic links in the output path",
    ))
}

/// Writes a neighboring temporary file, then moves it to `path` in one step.
pub(crate) fn write_atomically(
    path: &Path,
    overwrite: bool,
    write: impl FnOnce(&File) -> Result<(), ExportError>,
) -> Result<(), ExportError> {
    let (temporary, file) = temporary_file(path)?;
    let result = (|| {
        write(&file)?;
        file.sync_all()?;
        drop(file);
        if overwrite {
            fs::rename(&temporary, path)?;
        } else {
            fs::hard_link(&temporary, path)?;
            fs::remove_file(&temporary)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn temporary_file(destination: &Path) -> io::Result<(PathBuf, File)> {
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let stem = destination
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    for _ in 0..32 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let name = format!(".{stem}.spanscope-{}-{sequence}.tmp", std::process::id());
        let path = parent.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not reserve a temporary profile file",
    ))
}

type SpanKey = (String, u32, String, Vec<String>);

struct ExportView<'a> {
    snapshot: &'a Snapshot,
    config: &'a Config,
    spans: Vec<profile::Span>,
    old_to_new: Vec<u32>,
    chains: Vec<(Vec<u32>, Stats)>,
    chain_ids: BTreeMap<Vec<u32>, u32>,
    graph: profile::Graph,
    root_order: Vec<usize>,
}

impl<'a> ExportView<'a> {
    fn new(snapshot: &'a Snapshot, config: &'a Config) -> Self {
        let mut keys = BTreeMap::<SpanKey, u32>::new();
        for span in &snapshot.spans {
            let mut tags = span
                .tags
                .iter()
                .map(|tag| (*tag).to_owned())
                .collect::<Vec<_>>();
            tags.sort();
            tags.dedup();
            keys.entry((span.file.to_owned(), span.line, span.name.to_owned(), tags))
                .or_insert(0);
        }
        let mut spans = Vec::with_capacity(keys.len());
        for (id, (key, assigned)) in keys.iter_mut().enumerate() {
            *assigned = id as u32;
            spans.push(profile::Span {
                id: id as u32,
                file: key.0.clone(),
                line: key.1,
                name: key.2.clone(),
                tags: key.3.clone(),
            });
        }
        let old_to_new: Vec<u32> = snapshot
            .spans
            .iter()
            .map(|span| {
                let mut tags = span
                    .tags
                    .iter()
                    .map(|tag| (*tag).to_owned())
                    .collect::<Vec<_>>();
                tags.sort();
                tags.dedup();
                keys[&(span.file.to_owned(), span.line, span.name.to_owned(), tags)]
            })
            .collect();
        let mut merged = BTreeMap::<Vec<u32>, Stats>::new();
        for chain in &snapshot.chains {
            let path = remap(&chain.path, &old_to_new);
            merged.entry(path).or_default().merge(&stats_from(chain));
        }
        let chains = merged.into_iter().collect::<Vec<_>>();
        let chain_ids = chains
            .iter()
            .enumerate()
            .map(|(id, (path, _))| (path.clone(), id as u32))
            .collect();
        let graph = build_graph(&chains);
        let mut root_order = (0..snapshot.roots.len()).collect::<Vec<_>>();
        root_order.sort_by_key(|index| {
            (
                snapshot.roots[*index].start_ns,
                snapshot.roots[*index].uid.clone(),
            )
        });
        Self {
            snapshot,
            config,
            spans,
            old_to_new,
            chains,
            chain_ids,
            graph,
            root_order,
        }
    }

    fn meta(&self) -> profile::Metadata {
        let mut features = vec!["enabled".to_owned(), "serialization".to_owned()];
        for (name, on) in [
            ("memory", cfg!(feature = "memory")),
            ("alloc-tracker", cfg!(feature = "alloc-tracker")),
            ("ml", cfg!(feature = "ml")),
            ("viewer", cfg!(feature = "viewer")),
            ("schema", cfg!(feature = "schema")),
            ("object-tracking", cfg!(feature = "object-tracking")),
            ("memo", cfg!(feature = "memo")),
            ("dataflow", cfg!(feature = "dataflow")),
            ("io-tracker", cfg!(feature = "io-tracker")),
            ("sampler", cfg!(feature = "sampler")),
        ] {
            if on {
                features.push(name.to_owned());
            }
        }
        features.sort();
        profile::Metadata {
            program: self.config.program.clone(),
            version: self.config.version.clone(),
            git_sha: self.config.git_sha.clone(),
            host: profile::Host {
                os: std::env::consts::OS.into(),
                arch: std::env::consts::ARCH.into(),
            },
            started_at: rfc3339(self.snapshot.started_at),
            duration_ns: self.snapshot.duration_ns,
            threads: self.snapshot.threads.len() as u32,
            features,
            capture: profile::Capture {
                sample_rate: self.snapshot.sample_rate,
                sampled_out_roots: self.snapshot.sampled_out_roots,
                evicted_roots: self.snapshot.evicted_roots,
                dropped_records: self.snapshot.dropped_records,
                snapshot_complete: self.snapshot.pending_threads.is_empty(),
                pending_threads: self.snapshot.pending_threads.clone(),
                rss_supported: self.snapshot.rss_supported,
                heap_tracked: self.snapshot.heap_tracked,
                span_cost: span_cost(self.snapshot.span_cost),
            },
            build: Some(self.build()),
        }
    }

    fn build(&self) -> profile::Build {
        profile::Build {
            debug_assertions: cfg!(debug_assertions),
            target_features: target_features(),
            options: self
                .snapshot
                .options
                .iter()
                .map(|(options, functions)| profile::BuildOptions {
                    values: options
                        .split(' ')
                        .filter_map(|option| option.split_once('='))
                        .map(|(name, value)| (name.to_owned(), value.to_owned()))
                        .collect(),
                    functions: *functions,
                })
                .collect(),
        }
    }

    /// Threads that completed a span.
    fn threads_at_work(&self) -> usize {
        let threads = self.snapshot.threads.iter();
        threads.filter(|thread| thread.busy_ns > 0).count()
    }

    /// Export ID of a descriptor, matched by its stable identity.
    fn span_id(&self, descriptor: &crate::runtime::SpanDescriptor) -> Option<u32> {
        let mut tags = descriptor
            .tags
            .iter()
            .map(|tag| (*tag).to_owned())
            .collect::<Vec<_>>();
        tags.sort();
        tags.dedup();
        self.spans
            .iter()
            .find(|span| {
                span.name == descriptor.name
                    && span.file == descriptor.file
                    && span.line == descriptor.line
                    && span.tags == tags
            })
            .map(|span| span.id)
    }

    #[cfg(feature = "sampler")]
    fn sampling(&self, analysis: &mut profile::Analysis) {
        let traced = self
            .snapshot
            .spans
            .iter()
            .filter(|span| !span.function.is_empty())
            .map(|span| crate::sampler::Traced {
                span: self.old_to_new[span.id as usize],
                function: span.function,
                file: span.file,
            })
            .collect::<Vec<_>>();
        let stacks = self
            .snapshot
            .sampling
            .iter()
            .map(|(path, frames, count)| {
                let path = path.as_ref().map(|path| remap(path, &self.old_to_new));
                (path.map(Into::into), frames.clone(), *count)
            })
            .collect::<Vec<_>>();
        crate::sampler::extend(
            analysis,
            &self.spans,
            &stacks,
            self.snapshot.sampler,
            &traced,
        );
    }

    /// Durations by declared input size, under the exported span IDs.
    fn sizes(&self) -> BTreeMap<u32, crate::growth::Sizes> {
        let mut sizes = BTreeMap::<u32, crate::growth::Sizes>::new();
        for (span, observed) in &self.snapshot.sizes {
            let span = self.old_to_new[*span as usize];
            sizes.entry(span).or_default().merge(observed);
        }
        sizes
    }

    fn memo(&self) -> Option<profile::Memo> {
        #[cfg(feature = "memo")]
        let functions = crate::memo::profile_functions();
        #[cfg(not(feature = "memo"))]
        let functions = Vec::new();
        let mut probes = crate::probe::snapshot()
            .into_iter()
            .filter_map(|(descriptor, mut probe)| {
                probe.span = self.span_id(descriptor)?;
                Some(probe)
            })
            .collect::<Vec<_>>();
        probes.sort_by_key(|probe| probe.span);
        (!functions.is_empty() || !probes.is_empty()).then_some(profile::Memo { functions, probes })
    }

    fn chain(&self, id: usize) -> profile::Chain {
        let (path, stats) = &self.chains[id];
        profile::Chain {
            id: id as u32, path: path.clone(), count: stats.count, total_ns: stats.total_ns,
            min_ns: stats.min_ns, max_ns: stats.max_ns, mean_ns: stats.mean_ns,
            std_ns: stats.std_ns(), m2_ns2: stats.m2_ns2.max(0.0),
            p50_ns: stats.percentile(50, 100), p90_ns: stats.percentile(90, 100),
            p99_ns: stats.percentile(99, 100), self_ns: stats.self_ns,
            self_time_kind: if stats.polls > 0 { profile::SelfTimeKind::Active } else { profile::SelfTimeKind::Synchronous },
            overhead_ns: stats.overhead_ns, active_ns: stats.active_ns, poll_count: stats.polls, cancelled: stats.cancelled,
            alloc_bytes: stats.alloc_bytes, allocs: stats.allocs,
            histogram: profile::Histogram {
                algorithm: "log2_16".into(),
                precision: "exact through 16 ns; above 16 ns, inclusive bucket width is 1/16 of the containing power-of-two interval; quantiles are bucket upper bounds clamped to observed min/max".into(),
                buckets: stats.buckets.iter().map(|(upper_ns, count)| profile::HistogramBucket { upper_ns: *upper_ns, count: *count }).collect(),
            },
            memory: self.snapshot.heap_tracked.then(|| chain_memory(&stats.memory)),
        }
    }

    fn root(&self, index: usize) -> profile::Root {
        let root = &self.snapshot.roots[index];
        let mut local = BTreeMap::<u32, (u64, u64, u64)>::new();
        // Equal paths share one allocation, so each is resolved once per root.
        let mut resolved = HashMap::<*const u32, Option<u32>>::new();
        let mut resolve = |path: &std::sync::Arc<[u32]>| {
            *resolved
                .entry(path.as_ptr())
                .or_insert_with(|| self.chain_ids.get(&remap(path, &self.old_to_new)).copied())
        };
        for entry in &root.chains {
            if let Some(id) = resolve(&entry.path) {
                let values = local.entry(id).or_default();
                values.0 = values.0.saturating_add(entry.calls);
                values.1 = values.1.saturating_add(entry.total_ns);
                values.2 = values.2.saturating_add(entry.self_ns);
            }
        }
        let chains = local
            .iter()
            .map(|(id, (calls, total, _))| (*id, *calls, *total))
            .collect();
        let chain_self_ns = local
            .into_iter()
            .map(|(id, (_, _, self_ns))| (id, self_ns))
            .collect();
        let start = root.start_ns;
        let end = start.saturating_add(root.duration_ns);
        let mut causality = Causality::of(root);
        let chains_of = root
            .invocations
            .iter()
            .map(|invocation| resolve(&invocation.path))
            .collect::<Vec<_>>();
        if chains_of.iter().any(Option::is_none)
            && causality.status == profile::EvidenceStatus::Complete
        {
            causality.status = profile::EvidenceStatus::Partial;
        }
        let mut order = (0..root.invocations.len())
            .filter(|index| chains_of[*index].is_some())
            .collect::<Vec<_>>();
        order.sort_by_key(|&index| {
            let invocation = &root.invocations[index];
            (
                invocation.start_ns.clamp(start, end),
                invocation.end_ns.clamp(start, end),
                invocation.thread,
                chains_of[index],
                invocation.id,
            )
        });
        let mut ids = vec![None; root.invocations.len()];
        let mut by_identity = HashMap::new();
        for (id, &index) in order.iter().enumerate() {
            ids[index] = Some(id as u64);
            by_identity.insert(root.invocations[index].id, id as u64);
        }
        #[cfg(feature = "dataflow")]
        let data = crate::dataflow::Graph::of(root);
        #[cfg(feature = "dataflow")]
        let coverage = |index: usize| data.as_ref().and_then(|data| data.coverage[index]);
        #[cfg(not(feature = "dataflow"))]
        let coverage = |_: usize| None;
        let invocations = order
            .iter()
            .filter_map(|&index| {
                let invocation = &root.invocations[index];
                let begin = invocation.start_ns.clamp(start, end);
                Some(profile::Invocation {
                    id: ids[index]?,
                    parent: invocation
                        .parent
                        .and_then(|parent| by_identity.get(&parent).copied()),
                    chain: chains_of[index]?,
                    thread: invocation.thread,
                    t_start_ns: begin,
                    t_end_ns: invocation.end_ns.clamp(begin, end),
                    flow_complete: coverage(index),
                })
            })
            .collect::<Vec<_>>();
        // A segment ID is its position in time order; gaps are possible.
        let segments = causality
            .segments
            .iter()
            .enumerate()
            .filter_map(|(id, segment)| {
                let begin = segment.start_ns.clamp(start, end);
                Some(profile::ExecutionSegment {
                    id: id as u64,
                    invocation: ids[segment.invocation]?,
                    thread: segment.thread,
                    t_start_ns: begin,
                    t_end_ns: segment.end_ns.clamp(begin, end),
                })
            })
            .collect::<Vec<_>>();
        let known = |segment: usize| ids[causality.segments[segment].invocation].is_some();
        let dependencies = causality
            .dependencies
            .iter()
            .filter(|(from, to, _)| known(*from) && known(*to))
            .map(|(from, to, kind)| profile::Dependency {
                from: *from as u64,
                to: *to as u64,
                kind: *kind,
            })
            .collect();
        profile::Root {
            uid: root.uid.clone(),
            span: self.old_to_new[root.span as usize],
            thread: root.thread,
            t_start_ns: start,
            duration_ns: root.duration_ns,
            rss_entry_kb: root.rss_entry_kb,
            rss_exit_kb: root.rss_exit_kb,
            memory: self.snapshot.heap_tracked.then_some(profile::RootMemory {
                alloc_bytes: root.heap_alloc_bytes,
                freed_bytes: root.heap_freed_bytes,
                peak_bytes: root.heap_peak_bytes,
            }),
            metrics: root.metrics.clone(),
            attributes: root.attributes.clone(),
            outcome: root.outcome.clone(),
            chains,
            chain_self_ns,
            completion: if root.cancelled {
                profile::Completion::Cancelled
            } else if root.incomplete || root.evidence_truncated {
                profile::Completion::Incomplete
            } else {
                profile::Completion::Complete
            },
            execution: profile::ExecutionEvidence {
                status: causality.status,
                invocations,
                segments,
                dependencies,
                #[cfg(feature = "dataflow")]
                flow: data.map(|data| data_flow(data, &ids)),
                #[cfg(not(feature = "dataflow"))]
                flow: None,
            },
        }
    }
}

#[cfg(feature = "object-tracking")]
impl ExportView<'_> {
    /// Converts object-tracking data, or `None` when nothing was tracked.
    fn objects(&self) -> Option<profile::Objects> {
        use crate::objects::{Access, InstanceKey, ObjectRef};
        let objects = &self.snapshot.objects;
        if objects.instances.is_empty() && objects.fields.is_empty() {
            return None;
        }
        let span = |id: u32| self.old_to_new[id as usize];
        let names = objects
            .instances
            .iter()
            .map(|instance| instance.object.type_name)
            .chain(objects.fields.iter().map(|field| field.type_name))
            .chain(objects.sites.iter().map(|site| site.type_name))
            .collect::<std::collections::BTreeSet<_>>();
        let type_ids = names
            .iter()
            .enumerate()
            .map(|(id, name)| (*name, id as u32))
            .collect::<BTreeMap<_, _>>();
        let instance_ids = objects
            .instances
            .iter()
            .enumerate()
            .map(|(id, instance)| (&instance.object, id as u32))
            .collect::<BTreeMap<_, _>>();
        let generated = objects
            .instances
            .iter()
            .enumerate()
            .filter_map(|(id, instance)| match instance.object.key {
                InstanceKey::Generated(value) => Some((value, id as u32)),
                _ => None,
            })
            .collect::<BTreeMap<_, _>>();
        let lookup = |object: &Option<ObjectRef>| {
            object
                .as_ref()
                .and_then(|object| instance_ids.get(object).copied())
        };
        let access = |access: Access| match access {
            Access::Read => profile::AccessKind::Read,
            Access::Write => profile::AccessKind::Write,
            Access::Call => profile::AccessKind::Call,
        };
        Some(profile::Objects {
            capture: profile::ObjectCapture {
                max_instances: objects.max_instances as u64,
                history_limit: objects.history_limit as u64,
                dropped_instances: objects.dropped_instances,
            },
            types: type_ids
                .iter()
                .map(|(name, id)| profile::ObjectType {
                    id: *id,
                    name: (*name).to_owned(),
                })
                .collect(),
            instances: objects
                .instances
                .iter()
                .enumerate()
                .map(|(id, instance)| profile::Instance {
                    id: id as u32,
                    type_id: type_ids[instance.object.type_name],
                    key: instance.object.key.to_string(),
                    key_kind: match instance.object.key {
                        InstanceKey::Generated(_) => profile::KeyKind::Generated,
                        InstanceKey::Domain(_) => profile::KeyKind::Domain,
                        InstanceKey::Address(_) => profile::KeyKind::Address,
                    },
                    parent: lookup(&instance.parent),
                    cloned_from: instance
                        .cloned_from
                        .and_then(|value| generated.get(&value).copied()),
                    replaced_by: lookup(&instance.replaced_by),
                    versions: instance.versions,
                    calls: instance
                        .calls
                        .iter()
                        .map(|calls| profile::InstanceCalls {
                            span: span(calls.span),
                            calls: calls.calls,
                            changed_calls: calls.changed_calls,
                            touches: calls.touches,
                        })
                        .collect(),
                    field_changes: instance.field_changes.clone(),
                    history: instance
                        .history
                        .iter()
                        .map(|version| profile::Version {
                            version: version.version,
                            span: span(version.span),
                            t_ns: version.t_ns,
                            changed: version.changed.clone(),
                            lines: version.lines.clone(),
                        })
                        .collect(),
                    history_dropped: instance.history_dropped,
                })
                .collect(),
            fields: objects
                .fields
                .iter()
                .map(|field| profile::FieldStats {
                    span: span(field.span),
                    type_id: type_ids[field.type_name],
                    path: field.path.clone(),
                    reads: field.reads,
                    writes: field.writes,
                    calls: field.calls,
                    changes: field.changes,
                })
                .collect(),
            sites: objects
                .sites
                .iter()
                .map(|site| profile::AccessSite {
                    span: span(site.span),
                    type_id: type_ids[site.type_name],
                    path: site.path.to_owned(),
                    access: access(site.access),
                    line: site.line,
                    count: site.count,
                })
                .collect(),
        })
    }
}

#[cfg(feature = "ml")]
impl ExportView<'_> {
    /// Retained runs with leaf-span exclusive time in the profile's span namespace.
    fn run_samples(&self) -> Vec<crate::ml::RunSample> {
        self.root_order
            .iter()
            .map(|&index| {
                let root = &self.snapshot.roots[index];
                let mut self_by_span = BTreeMap::<u32, u64>::new();
                for chain in &root.chains {
                    if let Some(&leaf) = chain.path.last() {
                        let span = self.old_to_new[leaf as usize];
                        let entry = self_by_span.entry(span).or_default();
                        *entry = entry.saturating_add(chain.self_ns);
                    }
                }
                crate::ml::RunSample {
                    uid: root.uid.clone(),
                    start_ns: root.start_ns,
                    duration_ns: root.duration_ns,
                    self_by_span,
                    metrics: root.metrics.clone(),
                }
            })
            .collect()
    }
}

/// Converts data accesses, given the exported ID of each invocation.
#[cfg(feature = "dataflow")]
fn data_flow(graph: crate::dataflow::Graph, ids: &[Option<u64>]) -> profile::DataFlow {
    profile::DataFlow {
        status: graph.status,
        values: graph
            .values
            .into_iter()
            .enumerate()
            .map(|(id, value)| profile::DataValue {
                id: id as u64,
                identity: value.identity,
                label: value.label(),
                bytes: value.bytes,
                weak: value.weak,
            })
            .collect(),
        accesses: graph
            .accesses
            .iter()
            .filter_map(|access| {
                Some(profile::DataAccess {
                    invocation: ids[access.invocation]?,
                    name: access.name.to_owned(),
                    mode: access.mode,
                    value: access.value as u64,
                    version: access.version,
                    untraced: access.untraced,
                })
            })
            .collect(),
        dependencies: graph
            .edges
            .iter()
            .filter_map(|edge| {
                Some(profile::DataDependency {
                    from: ids[edge.from]?,
                    to: ids[edge.to]?,
                    kind: edge.kind,
                    value: edge.value as u64,
                    weak: edge.weak,
                    approximate: edge.approximate,
                })
            })
            .collect(),
    }
}

fn stats_from(chain: &ChainSnapshot) -> Stats {
    Stats {
        count: chain.count,
        total_ns: chain.total_ns,
        min_ns: chain.min_ns,
        max_ns: chain.max_ns,
        mean_ns: chain.mean_ns,
        m2_ns2: chain.m2_ns2,
        self_ns: chain.self_ns,
        overhead_ns: chain.overhead_ns,
        cancelled: chain.cancelled,
        active_ns: chain.active_ns,
        polls: chain.poll_count,
        alloc_bytes: chain.alloc_bytes,
        allocs: chain.allocs,
        buckets: chain.histogram.iter().copied().collect(),
        memory: MemoryStats {
            freed_bytes: chain.freed_bytes,
            frees: chain.frees,
            incl_alloc_bytes: chain.incl_alloc_bytes,
            incl_freed_bytes: chain.incl_freed_bytes,
            peak_max: chain.peak_bytes_max,
            peak_sum: chain.peak_bytes_sum,
            net_min: chain.net_bytes_min,
            net_max: chain.net_bytes_max,
            retaining_calls: chain.retaining_calls,
            peak_buckets: chain.peak_histogram.iter().copied().collect(),
        },
    }
}

/// Those that change how the compiler vectorizes, not all it knows.
fn target_features() -> Vec<String> {
    macro_rules! enabled {
        ($($name:literal),*) => { [$(($name, cfg!(target_feature = $name))),*] };
    }
    let known = enabled!(
        "aes", "avx", "avx2", "avx512bw", "avx512f", "avx512vl", "bmi1", "bmi2", "dotprod", "fma",
        "lzcnt", "popcnt", "sha3", "sse3", "sse4.1", "sse4.2", "ssse3", "sve", "sve2"
    );
    let enabled = known.into_iter().filter(|(_, enabled)| *enabled);
    enabled.map(|(name, _)| name.to_owned()).collect()
}

fn span_cost(cost: crate::runtime::SpanCost) -> Option<profile::SpanCost> {
    (cost != crate::runtime::SpanCost::default()).then_some(profile::SpanCost {
        inner_ns: cost.inner_ns,
        outer_ns: cost.outer_ns,
        root_inner_ns: cost.root_inner_ns,
        root_outer_ns: cost.root_outer_ns,
    })
}

fn chain_memory(memory: &MemoryStats) -> profile::ChainMemory {
    profile::ChainMemory {
        freed_bytes: memory.freed_bytes,
        frees: memory.frees,
        incl_alloc_bytes: memory.incl_alloc_bytes,
        incl_freed_bytes: memory.incl_freed_bytes,
        peak_bytes_max: memory.peak_max,
        peak_bytes_sum: memory.peak_sum,
        peak_p50_bytes: memory.peak_percentile(50, 100),
        peak_p90_bytes: memory.peak_percentile(90, 100),
        peak_p99_bytes: memory.peak_percentile(99, 100),
        net_bytes_min: memory.net_min,
        net_bytes_max: memory.net_max,
        retaining_calls: memory.retaining_calls,
        peak_histogram: memory
            .peak_buckets
            .iter()
            .map(|(upper_bytes, count)| profile::MemoryBucket {
                upper_bytes: *upper_bytes,
                count: *count,
            })
            .collect(),
    }
}

fn remap(path: &[u32], ids: &[u32]) -> Vec<u32> {
    path.iter().map(|id| ids[*id as usize]).collect()
}

fn build_graph(chains: &[(Vec<u32>, Stats)]) -> profile::Graph {
    let mut nodes = BTreeMap::<u32, (u64, u64, u64)>::new();
    let mut edges = BTreeMap::<(u32, u32), (u64, u64)>::new();
    for (path, stats) in chains {
        let Some(&leaf) = path.last() else { continue };
        let node = nodes.entry(leaf).or_default();
        node.0 = node.0.saturating_add(stats.total_ns);
        node.1 = node.1.saturating_add(stats.self_ns);
        node.2 = node.2.saturating_add(stats.count);
        if path.len() > 1 {
            let edge = edges.entry((path[path.len() - 2], leaf)).or_default();
            edge.0 = edge.0.saturating_add(stats.count);
            edge.1 = edge.1.saturating_add(stats.total_ns);
        }
    }
    profile::Graph {
        nodes: nodes
            .into_iter()
            .map(|(span, (total_ns, self_ns, calls))| profile::GraphNode {
                span,
                total_ns,
                self_ns,
                calls,
            })
            .collect(),
        edges: edges
            .into_iter()
            .map(|((from, to), (calls, total_ns))| profile::GraphEdge {
                from,
                to,
                calls,
                total_ns,
            })
            .collect(),
    }
}

struct SpanList<'a>(&'a ExportView<'a>);
struct ChainList<'a>(&'a ExportView<'a>);
struct RootList<'a>(&'a ExportView<'a>);

impl Serialize for ExportView<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[cfg(feature = "object-tracking")]
        let objects = self.objects();
        #[cfg(not(feature = "object-tracking"))]
        let objects: Option<profile::Objects> = None;
        let memo = self.memo();
        let mut output = serializer.serialize_struct(
            "Profile",
            8 + usize::from(objects.is_some()) + usize::from(memo.is_some()),
        )?;
        output.serialize_field("schema_version", &crate::SCHEMA_VERSION)?;
        output.serialize_field("meta", &self.meta())?;
        output.serialize_field("spans", &SpanList(self))?;
        output.serialize_field("chains", &ChainList(self))?;
        output.serialize_field("graph", &self.graph)?;
        output.serialize_field("roots", &RootList(self))?;
        let mut threads = self
            .snapshot
            .threads
            .iter()
            .map(|thread| profile::Thread {
                id: thread.id,
                name: thread.name.clone(),
                busy_ns: thread.busy_ns,
                exited: thread.exited,
            })
            .collect::<Vec<_>>();
        threads.sort_by_key(|thread| thread.id);
        output.serialize_field("threads", &threads)?;
        let mut analysis = crate::analysis::analyze(&self.spans, &self.chains, &self.graph);
        let cost = self.snapshot.span_cost;
        let span_cost_ns = if self.snapshot.roots.is_empty() {
            cost.inner_ns + cost.outer_ns
        } else {
            cost.root_inner_ns + cost.root_outer_ns
        };
        crate::analysis::tracing_cost(&mut analysis, &self.spans, &self.chains, span_cost_ns);
        crate::analysis::unoptimized(&mut analysis, &self.build());
        crate::cores::extend(
            &mut analysis,
            self.snapshot.activity,
            self.threads_at_work(),
            self.snapshot.duration_ns,
        );
        let sizes = self.sizes();
        crate::growth::extend(&mut analysis, &self.spans, &sizes);
        #[cfg(feature = "io-tracker")]
        {
            let mut calls = BTreeMap::<Vec<u32>, crate::io::Calls>::new();
            for (path, observed) in &self.snapshot.io {
                let path = remap(path, &self.old_to_new);
                calls.entry(path).or_default().merge(observed);
            }
            crate::io::extend(&mut analysis, &self.spans, &self.chains, &calls);
        }
        #[cfg(feature = "sampler")]
        self.sampling(&mut analysis);
        #[cfg(feature = "ml")]
        crate::ml::extend(
            &mut analysis,
            &self.spans,
            &self.run_samples(),
            objects.as_ref(),
        );
        if let Some(memo) = &memo {
            analysis.insights.extend(crate::probe::insights(
                &memo.probes,
                &self.spans,
                &self.chains,
                self.snapshot.duration_ns,
            ));
        }
        #[cfg(feature = "dataflow")]
        crate::parallelism::extend(
            &mut analysis,
            &self.spans,
            &self.chains,
            self.root_order
                .iter()
                .map(|&root| &self.snapshot.roots[root]),
            |path| self.chain_ids.get(&remap(path, &self.old_to_new)).copied(),
        );
        output.serialize_field("analysis", &analysis)?;
        if let Some(objects) = &objects {
            output.serialize_field("objects", objects)?;
        }
        if let Some(memo) = &memo {
            output.serialize_field("memo", memo)?;
        }
        output.end()
    }
}

impl Serialize for SpanList<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut list = serializer.serialize_seq(Some(self.0.spans.len()))?;
        for span in &self.0.spans {
            list.serialize_element(span)?;
        }
        list.end()
    }
}

impl Serialize for ChainList<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut list = serializer.serialize_seq(Some(self.0.chains.len()))?;
        for index in 0..self.0.chains.len() {
            list.serialize_element(&self.0.chain(index))?;
        }
        list.end()
    }
}

impl Serialize for RootList<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut list = serializer.serialize_seq(Some(self.0.root_order.len()))?;
        for &index in &self.0.root_order {
            list.serialize_element(&self.0.root(index))?;
        }
        list.end()
    }
}

fn write_text(writer: &mut impl Write, view: &ExportView<'_>) -> io::Result<()> {
    let meta = view.meta();
    writeln!(
        writer,
        "spanscope v{} — {}",
        crate::SCHEMA_VERSION,
        meta.program
    )?;
    writeln!(
        writer,
        "Started: {}  Duration: {} ns",
        meta.started_at, meta.duration_ns
    )?;
    writeln!(
        writer,
        "Threads: {}  Roots: {}  Sample rate: {}",
        meta.threads,
        view.snapshot.roots.len(),
        meta.capture.sample_rate
    )?;
    writeln!(
        writer,
        "Snapshot complete: {}  Pending: {:?}  Dropped: {}  Evicted roots: {}",
        meta.capture.snapshot_complete,
        meta.capture.pending_threads,
        meta.capture.dropped_records,
        meta.capture.evicted_roots
    )?;
    writeln!(
        writer,
        "Calls  Total(ns)  Self(ns)  P50(ns)  P99(ns)  Chain"
    )?;
    for index in 0..view.chains.len() {
        let chain = view.chain(index);
        let names = chain
            .path
            .iter()
            .map(|id| view.spans[*id as usize].name.as_str())
            .collect::<Vec<_>>()
            .join(" → ");
        writeln!(
            writer,
            "{}  {}  {}  {}  {}  {}",
            chain.count, chain.total_ns, chain.self_ns, chain.p50_ns, chain.p99_ns, names
        )?;
    }
    if view.snapshot.heap_tracked {
        writeln!(writer)?;
        writeln!(
            writer,
            "Heap  Alloc(B)  Freed(B)  InclAlloc(B)  Net(B)  PeakMax(B)  PeakP99(B)  Chain"
        )?;
        for index in 0..view.chains.len() {
            let chain = view.chain(index);
            let Some(memory) = &chain.memory else {
                continue;
            };
            let names = chain
                .path
                .iter()
                .map(|id| view.spans[*id as usize].name.as_str())
                .collect::<Vec<_>>()
                .join(" → ");
            let net = i128::from(memory.incl_alloc_bytes) - i128::from(memory.incl_freed_bytes);
            writeln!(
                writer,
                "{}  {}  {}  {}  {}  {}  {}  {}",
                chain.count,
                chain.alloc_bytes,
                memory.freed_bytes,
                memory.incl_alloc_bytes,
                net,
                memory.peak_bytes_max,
                memory.peak_p99_bytes,
                names
            )?;
        }
    }
    Ok(())
}

fn rfc3339(time: SystemTime) -> String {
    let duration = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = duration.as_secs();
    let days = seconds / 86_400;
    let (year, month, day) = civil_from_days(days as i64);
    let clock = seconds % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        clock / 3600,
        (clock / 60) % 60,
        clock % 60
    )
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

#[cfg(any(unix, windows))]
pub(crate) fn register_exit_hook() -> Result<(), ConfigError> {
    EXIT_PROCESS.store(std::process::id(), Ordering::Release);
    // SAFETY: the callback has C ABI, no captures, and contains all panics.
    if unsafe { libc::atexit(exit_flush) } == 0 {
        Ok(())
    } else {
        Err(ConfigError("could not register normal-exit flush".into()))
    }
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn register_exit_hook() -> Result<(), ConfigError> {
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
        let _ = flush_inner(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_timestamp_boundaries() {
        assert_eq!(rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        assert_eq!(
            rfc3339(UNIX_EPOCH + std::time::Duration::from_secs(951_782_400)),
            "2000-02-29T00:00:00Z"
        );
    }
}
