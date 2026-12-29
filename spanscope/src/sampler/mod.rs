//! `analysis.sections["sampling"]`: where the processor time goes, including code
//! without a span, and which functions deserve one.
//!
//! Spans only show what someone chose to trace. The sampler looks at every running
//! thread a few hundred times per second and records its call stack together with
//! the open span, so that time missing from the spans has a name.

use crate::profile::{self, AnalysisStatus};
use crate::runtime::SampledStack;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod collect;

/// Platforms without the sampler record nothing.
#[cfg(not(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
mod collect {
    use super::Sampling;

    pub(crate) const SUPPORTED: bool = false;

    pub(crate) struct Pause;

    impl Pause {
        pub(crate) fn new() -> Self {
            Self
        }
    }

    pub(crate) fn set_chain(_chain: Option<u32>) {}

    #[cfg(test)]
    pub(crate) fn sampled_chain() -> Option<Option<u32>> {
        Some(None)
    }

    pub(crate) fn start(_rate: u32) -> bool {
        false
    }

    pub(crate) fn snapshot() -> Sampling {
        Sampling::default()
    }
}

#[cfg(test)]
pub(crate) use collect::sampled_chain;
pub(crate) use collect::{set_chain, snapshot, start, Pause};

/// Return addresses from the innermost frame outward, and the open chain.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub(crate) struct Stack {
    pub(crate) chain: Option<u32>,
    pub(crate) frames: Vec<usize>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Sampling {
    pub(crate) rate: u32,
    pub(crate) lost: u64,
    pub(crate) stacks: Vec<(Stack, u64)>,
}

/// Fewer samples say little about a share of a few percent.
const MIN_SAMPLES: u64 = 100;
const MIN_SHARE: f64 = 0.05;
const MAX_FUNCTIONS: usize = 50;
const MAX_SUGGESTIONS: usize = 10;
const MAX_INSIGHTS: usize = 3;
/// A function whose time is nearly all spent in one untraced callee adds nothing.
const SAME: f64 = 0.9;

/// Who can change a function.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Origin {
    Program,
    Dependency,
    Standard,
    /// The profiler itself.
    Profiler,
    /// No source file: C code, or a build without line tables.
    Unknown,
}

impl Origin {
    fn of(name: &str, file: Option<&str>) -> Self {
        let crate_name = name.trim_start_matches(['<', '&']).split("::").next();
        if ["spanscope", "backtrace"]
            .iter()
            .any(|own| crate_name == Some(own))
        {
            return Origin::Profiler;
        }
        // Inlined functions have no path in their name.
        if file.is_some_and(|file| file.starts_with(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))) {
            return Origin::Profiler;
        }
        let Some(file) = file.map(|file| file.replace('\\', "/")) else {
            return Origin::Unknown;
        };
        if file.starts_with("/rustc/") || file.contains("/lib/rustlib/src/rust/") {
            Origin::Standard
        } else if ["/registry/src/", "/git/checkouts/", "/vendor/"]
            .iter()
            .any(|part| file.contains(part))
        {
            Origin::Dependency
        } else if file.ends_with(".rs") {
            Origin::Program
        } else {
            Origin::Unknown
        }
    }

    fn name(self) -> &'static str {
        match self {
            Origin::Program => "program",
            Origin::Dependency => "dependency",
            Origin::Standard => "standard_library",
            Origin::Profiler => "profiler",
            Origin::Unknown => "unknown",
        }
    }
}

struct Function {
    name: String,
    file: Option<String>,
    /// Smallest sampled line, near the function's start.
    line: u32,
    origin: Origin,
    span: Option<u32>,
    own: u64,
    inclusive: u64,
}

/// A function as the debug information names it at one address.
struct Place {
    name: String,
    file: Option<String>,
    line: u32,
}

/// Names of the functions at each address, inlined ones first.
struct Symbols {
    functions: Vec<Function>,
    by_address: HashMap<usize, Vec<usize>>,
}

/// Whether a part of a path is a closure or an async block, and not a function with a
/// name: `{closure#0}`, or `{async_fn#0}` and `{async_block#0}` in debug information.
fn is_body(part: &str) -> bool {
    let kind = part
        .strip_prefix('{')
        .and_then(|part| part.strip_suffix('}'))
        .and_then(|part| part.split_once('#'))
        .map(|(kind, _)| kind);
    part == "{{closure}}"
        || kind.is_some_and(|kind| {
            kind == "closure"
                || ["_fn", "_block", "_closure"]
                    .iter()
                    .any(|end| kind.ends_with(end))
        })
}

/// A closure's time is that of the function that contains it.
fn without_closures(mut name: &str) -> &str {
    while let Some((outer, _)) = name.rsplit_once("::").filter(|(_, last)| is_body(last)) {
        name = outer;
    }
    name
}

/// The generic arguments at the end of a name.
fn arguments(name: &str) -> Vec<&str> {
    let list = name[last_part(name).1..].trim_start_matches("::");
    let Some(list) = list.strip_prefix('<').and_then(|l| l.strip_suffix('>')) else {
        return Vec::new();
    };
    let bytes = list.as_bytes();
    let (mut arguments, mut start, mut depth) = (Vec::new(), 0, 0_usize);
    for (at, &byte) in bytes.iter().enumerate() {
        match byte {
            b'<' | b'(' | b'[' | b'{' => depth += 1,
            b'>' if at > 0 && bytes[at - 1] == b'-' => {}
            b'>' | b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                arguments.push(list[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    arguments.push(list[start..].trim());
    arguments
}

/// The function that contains `body`, a closure or async block without a path. The
/// generic function that runs it has the path among its arguments: for
/// `{async_block#0}`, that is `poll<app::load::{async_fn#0}::{async_block_env#0}>`.
fn container<'a>(body: &str, caller: &'a str) -> Option<&'a str> {
    let environment = format!("::{}", body.replacen('#', "_env#", 1));
    let mut names = arguments(caller)
        .into_iter()
        .map(without_arguments)
        .filter_map(|path| path.strip_suffix(&environment))
        .map(|path| without_closures(path.rsplit(['&', ' ']).next().unwrap_or(path)));
    let name = names.next()?;
    // Two closures of different functions: nothing tells which one it is.
    if names.any(|other| other != name) {
        return None;
    }
    // `app::{impl#0}::load`: the number says nothing to a reader.
    Some(if name.contains("{impl#") {
        simple_name(name)
    } else {
        name
    })
}

/// Where the last part of a path starts and where its generic arguments do: `load` in
/// `app::load::<a::B>`, in `load<a::B, fn(c::D)>`, as debug information writes it, and in
/// `<a::B as c::D>::load`.
fn last_part(name: &str) -> (usize, usize) {
    let bytes = name.as_bytes();
    let (mut start, mut end) = (0, bytes.len());
    let mut depth = 0_usize;
    for (at, &byte) in bytes.iter().enumerate() {
        match byte {
            b'<' | b'(' | b'[' | b'{' => {
                // A type in front of the path, as in the last example, is no argument.
                if byte == b'<' && depth == 0 && at > 0 && end == bytes.len() {
                    end = at;
                }
                depth += 1;
            }
            // The arrow in `fn(A) -> B` closes nothing.
            b'>' if at > 0 && bytes[at - 1] == b'-' => {}
            b'>' | b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b':' if depth == 0 && at > 0 && bytes[at - 1] == b':' => {
                // `::<` still belongs to the part before it.
                if bytes.get(at + 1) != Some(&b'<') {
                    (start, end) = (at + 1, bytes.len());
                }
            }
            _ => {}
        }
    }
    (start, end)
}

/// One `#[trace]` covers every instance of a generic function, so they are one here.
fn without_arguments(name: &str) -> &str {
    let name = &name[..last_part(name).1];
    name.strip_suffix("::").unwrap_or(name)
}

fn simple_name(name: &str) -> &str {
    let name = without_arguments(name);
    &name[last_part(name).0..]
}

fn has_path(name: &str) -> bool {
    last_part(name).0 > 0
}

/// What a descriptor says about its function.
pub(crate) struct Traced<'a> {
    pub(crate) span: u32,
    pub(crate) function: &'a str,
    pub(crate) file: &'a str,
}

/// The functions at an address as the debug information names them.
fn places(address: usize) -> Vec<Place> {
    let mut places = Vec::<Place>::new();
    backtrace::resolve(address as *mut std::ffi::c_void, |symbol| {
        let Some(name) = symbol.name() else { return };
        let file = symbol.filename().and_then(|file| file.to_str());
        places.push(Place {
            name: format!("{name:#}"),
            file: file.map(str::to_owned),
            line: symbol.lineno().unwrap_or(0),
        });
    });
    places
}

/// Replaces closures and async blocks with the functions that contain them. `callers`
/// are the innermost functions at the addresses that call this one.
fn named(places: &[Place], callers: &[&Place]) -> Vec<Place> {
    let mut named = Vec::<Place>::new();
    for (at, place) in places.iter().enumerate() {
        let mut name = without_arguments(without_closures(without_arguments(&place.name)));
        if is_body(name) {
            let found = match places.get(at + 1) {
                Some(caller) => container(name, &caller.name),
                None => callers
                    .iter()
                    .find_map(|caller| container(name, &caller.name)),
            };
            // Without a name, its time goes to the next function, which contains it or
            // awaits it.
            let Some(found) = found else { continue };
            name = found;
        }
        named.push(Place {
            name: name.to_owned(),
            file: place.file.clone(),
            line: place.line,
        });
    }
    if named.is_empty() && !places.is_empty() {
        named.push(Place {
            name: "{closure}".into(),
            file: None,
            line: 0,
        });
    }
    named
}

impl Symbols {
    fn resolve(sampling: &[SampledStack], traced: &[Traced<'_>]) -> Self {
        let mut raw = BTreeMap::<usize, Vec<Place>>::new();
        let mut callers = HashMap::<usize, BTreeSet<usize>>::new();
        for (_, frames, _) in sampling {
            let mut callee = None;
            for address in frames.iter().enumerate().map(code_address) {
                raw.entry(address).or_insert_with(|| places(address));
                if let Some(callee) = callee.replace(address) {
                    callers.entry(callee).or_default().insert(address);
                }
            }
        }
        let at = raw
            .iter()
            .map(|(&address, places)| {
                let callers = callers.get(&address).into_iter().flatten();
                let callers = callers.filter_map(|caller| raw[caller].first());
                (address, named(places, &callers.collect::<Vec<_>>()))
            })
            .collect::<BTreeMap<_, _>>();
        // Where it was inlined, a function appears without its path. Use the full
        // name when the same file has exactly one such function.
        let mut full_names = HashMap::<(&str, &str), Option<&str>>::new();
        for place in at.values().flatten() {
            let Some(file) = place.file.as_deref() else {
                continue;
            };
            if has_path(&place.name) {
                let name = place.name.as_str();
                full_names
                    .entry((file, simple_name(name)))
                    .and_modify(|known| *known = known.filter(|known| *known == name))
                    .or_insert(Some(name));
            }
        }
        let mut symbols = Self {
            functions: Vec::new(),
            by_address: HashMap::new(),
        };
        let mut by_name = HashMap::<(&str, Option<&str>), usize>::new();
        for (&address, places) in &at {
            let mut functions = Vec::with_capacity(places.len());
            for place in places {
                let file = place.file.as_deref();
                let full = file.and_then(|file| full_names.get(&(file, place.name.as_str())));
                let name = full.copied().flatten().unwrap_or(&place.name);
                let function = *by_name.entry((name, file)).or_insert_with(|| {
                    symbols.functions.push(Function::new(name, file, traced));
                    symbols.functions.len() - 1
                });
                if place.line > 0 {
                    let line = &mut symbols.functions[function].line;
                    *line = if *line == 0 {
                        place.line
                    } else {
                        place.line.min(*line)
                    };
                }
                if functions.last() != Some(&function) {
                    functions.push(function);
                }
            }
            symbols.by_address.insert(address, functions);
        }
        symbols
    }
}

impl Symbols {
    /// Paths relative to the working directory, like those of traced functions in a
    /// program started by cargo. Line tables have absolute ones.
    fn shorten_paths(&mut self) {
        let Ok(current) = std::env::current_dir() else {
            return;
        };
        for file in self.functions.iter_mut().filter_map(|at| at.file.as_mut()) {
            if let Ok(relative) = std::path::Path::new(file).strip_prefix(&current) {
                *file = relative.to_string_lossy().into_owned();
            }
        }
    }
}

impl Function {
    fn new(name: &str, file: Option<&str>, traced: &[Traced<'_>]) -> Self {
        let span = traced
            .iter()
            .find(|traced| {
                traced.function == simple_name(name)
                    && file.is_some_and(|file| file.ends_with(traced.file))
            })
            .map(|traced| traced.span);
        Self {
            name: name.to_owned(),
            file: file.map(str::to_owned),
            line: 0,
            origin: Origin::of(name, file),
            span,
            own: 0,
            inclusive: 0,
        }
    }
}

/// Address inside the call: a return address may already belong to the next line.
fn code_address((depth, &address): (usize, &usize)) -> usize {
    address - usize::from(depth > 0)
}

/// Time of an untraced function below the innermost open span.
#[derive(Default)]
struct Hidden {
    samples: u64,
    /// Samples that also contain a given untraced callee.
    callees: HashMap<usize, u64>,
    /// By innermost open span.
    under: BTreeMap<Option<u32>, u64>,
}

/// Adds the section and its insights. `leaf` gives the span of a chain.
pub(crate) fn extend(
    analysis: &mut profile::Analysis,
    spans: &[profile::Span],
    sampling: &[SampledStack],
    (rate, lost): (u32, u64),
    traced: &[Traced<'_>],
) {
    let samples = sampling.iter().map(|(.., count)| count).sum::<u64>();
    let mut insert = |status, explanation: String, data| {
        analysis.sections.insert(
            "sampling".into(),
            profile::AnalysisSection {
                status,
                explanation,
                data,
            },
        );
    };
    if !collect::SUPPORTED || rate == 0 {
        let explanation = if collect::SUPPORTED {
            "The sampler did not run. It starts with ConfigBuilder::init unless its rate is 0 or \
             the program already handles SIGPROF."
        } else {
            "The sampler needs Linux with the GNU C library on x86-64 or AArch64."
        };
        insert(
            AnalysisStatus::Skipped,
            explanation.into(),
            json!({ "algorithm": "sigprof-frame-pointers-v1" }),
        );
        return;
    }
    let mut symbols = Symbols::resolve(sampling, traced);
    symbols.shorten_paths();
    let mut hidden = BTreeMap::<usize, Hidden>::new();
    let mut outside = 0;
    let mut incomplete = 0;
    for (path, frames, count) in sampling {
        let span = path.as_ref().and_then(|path| path.last().copied());
        outside += if span.is_none() { *count } else { 0 };
        let mut functions = Vec::<usize>::new();
        for frame in frames.iter().enumerate() {
            for &function in &symbols.by_address[&code_address(frame)] {
                if !functions.contains(&function) {
                    functions.push(function);
                }
            }
        }
        // Without frame pointers the walk ends early, or continues in a caller far
        // out that has them. Either way the function of the open span is missing.
        let traced_function = traced.iter().any(|traced| Some(traced.span) == span);
        let found = |span| {
            functions
                .iter()
                .any(|&at| symbols.functions[at].span == span)
        };
        if frames.len() < 3 || (traced_function && !found(span)) {
            incomplete += count;
        }
        if let Some(&leaf) = functions.first() {
            symbols.functions[leaf].own += count;
        }
        for &function in &functions {
            symbols.functions[function].inclusive += count;
        }
        let candidates = functions
            .iter()
            .copied()
            .take_while(|&function| symbols.functions[function].span.is_none())
            .filter(|&function| symbols.functions[function].origin == Origin::Program)
            .collect::<Vec<_>>();
        for (position, &function) in candidates.iter().enumerate() {
            let hidden = hidden.entry(function).or_default();
            hidden.samples += count;
            *hidden.under.entry(span).or_default() += count;
            for &callee in &candidates[..position] {
                *hidden.callees.entry(callee).or_default() += count;
            }
        }
    }
    let share = |count: u64| count as f64 / samples.max(1) as f64;
    let mut suggestions = hidden
        .iter()
        .filter(|(function, hidden)| {
            let same = |count: &u64| *count as f64 >= hidden.samples as f64 * SAME;
            share(hidden.samples) >= MIN_SHARE
                && simple_name(&symbols.functions[**function].name) != "main"
                && !hidden.callees.values().any(same)
        })
        .collect::<Vec<_>>();
    suggestions.sort_by_key(|(function, hidden)| (std::cmp::Reverse(hidden.samples), **function));
    suggestions.truncate(MAX_SUGGESTIONS);
    let enough = samples >= MIN_SAMPLES;
    let span_name =
        |span: Option<u32>| span.map_or("no span", |span| spans[span as usize].name.as_str());
    let suggestion = |function: usize, hidden: &Hidden| {
        let at = &symbols.functions[function];
        json!({
            "name": at.name,
            "file": at.file,
            "line": at.line,
            "samples": hidden.samples,
            "share": share(hidden.samples),
            "own_samples": at.own,
            "under": hidden
                .under
                .iter()
                .map(|(span, count)| json!({ "span": span, "samples": count }))
                .collect::<Vec<_>>(),
        })
    };
    if enough {
        for (&function, hidden) in suggestions.iter().take(MAX_INSIGHTS) {
            let at = &symbols.functions[function];
            let mut under = hidden.under.iter().collect::<Vec<_>>();
            under.sort_by_key(|(span, count)| (std::cmp::Reverse(**count), **span));
            let main_span = *under[0].0;
            analysis.insights.push(profile::Insight {
                kind: "sampling.untraced".into(),
                severity: if share(hidden.samples) >= 0.25 {
                    profile::Severity::Warning
                } else {
                    profile::Severity::Info
                },
                title: format!(
                    "{} is not traced and takes {:.0}% of the processor time",
                    at.name,
                    share(hidden.samples) * 100.0
                ),
                explanation: format!(
                    "{} of {samples} samples were in it or its untraced callees, mostly under {}. \
                     Add #[trace] near {}:{} to split that time. If it is called very often, the \
                     capture.overhead insight will tell whether tracing it is worth the cost.",
                    hidden.samples,
                    span_name(main_span),
                    at.file.as_deref().unwrap_or("?"),
                    at.line,
                ),
                evidence: profile::Evidence {
                    chains: Vec::new(),
                    roots: Vec::new(),
                    spans: main_span.into_iter().collect(),
                },
                data: suggestion(function, hidden),
            });
        }
    }
    let mut hottest = symbols.functions.iter().collect::<Vec<_>>();
    hottest.sort_by(|a, b| {
        let key = |function: &Function| std::cmp::Reverse((function.own, function.inclusive));
        key(a).cmp(&key(b)).then_with(|| a.name.cmp(&b.name))
    });
    let data = json!({
        "algorithm": "sigprof-frame-pointers-v1",
        "rate_hz": rate,
        "samples": samples,
        "lost_samples": lost,
        "outside_spans": outside,
        "incomplete_stacks": incomplete,
        "suggestions": suggestions
            .iter()
            .map(|(function, hidden)| suggestion(**function, hidden))
            .collect::<Vec<_>>(),
        "functions": hottest
            .iter()
            .take(MAX_FUNCTIONS)
            .map(|function| json!({
                "name": function.name,
                "file": function.file,
                "line": function.line,
                "origin": function.origin.name(),
                "span": function.span,
                "own_samples": function.own,
                "inclusive_samples": function.inclusive,
            }))
            .collect::<Vec<_>>(),
        "functions_omitted": hottest.len().saturating_sub(MAX_FUNCTIONS),
    });
    let program = |function: &Function| function.origin == Origin::Program;
    let advice = if !symbols.functions.iter().any(program) {
        " No source lines were found: build with debug = \"line-tables-only\" to tell the \
         program from its dependencies."
    } else if incomplete * 4 > samples {
        " Many stacks here lack their callers: build with \
         RUSTFLAGS=\"-C force-frame-pointers=yes\" to see them."
    } else {
        ""
    };
    insert(
        if enough {
            AnalysisStatus::Complete
        } else {
            AnalysisStatus::InsufficientData
        },
        format!(
            "Call stacks of the threads that worked, about {rate} for each second of processor time \
             that a thread used. Waiting threads are not sampled. Suggestions are untraced \
             functions of the program below the innermost traced one, with at least {:.0}% of \
             {MIN_SAMPLES} or more samples; a function is left out when one untraced callee has \
             nearly all of its time.{advice}",
            MIN_SHARE * 100.0
        ),
        data,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lose_closures_and_generics() {
        assert_eq!(
            without_closures("app::run::{{closure}}::{{closure}}"),
            "app::run"
        );
        assert_eq!(without_closures("app::run::{closure#0}"), "app::run");
        let argument = "std::call::<app::run::{closure#0}>";
        assert_eq!(without_closures(argument), argument);
        assert_eq!(simple_name("<app::Row as app::Print>::print"), "print");
        assert_eq!(simple_name("app::parse::<u8>"), "parse");
        assert_eq!(simple_name("load<a::B, fn(c::D)>"), "load");
        assert_eq!(simple_name("app::load::<a::B, fn(c::D) -> e::F>"), "load");
        assert_eq!(
            simple_name("<a::B<c::D> as e::F<g::H>>::load::<u8>"),
            "load"
        );
        assert_eq!(simple_name("<app::Row<a::B>>::load"), "load");
        assert_eq!(simple_name("app::Row<a::B>::load"), "load");
        assert_eq!(simple_name("memcpy"), "memcpy");
        for (name, whole) in [
            ("app::load::<a::B>", "app::load"),
            ("load<a::B, [c::D; 2]>", "load"),
            ("{closure#0}<a::B, fn(c::D)>", "{closure#0}"),
            ("<a::B as e::F<g::H>>::load", "<a::B as e::F<g::H>>::load"),
            ("app::Row<a::B>::load", "app::Row<a::B>::load"),
        ] {
            assert_eq!(without_arguments(name), whole);
        }
        assert!(has_path("app::load") && has_path("<a::B as e::F>::load"));
        assert!(!has_path("load<a::B>") && !has_path("load::<a::B>"));
    }

    #[test]
    fn closures_get_the_name_of_their_function() {
        assert_eq!(
            without_closures("app::load::{async_fn#0}::{async_block#1}"),
            "app::load"
        );
        assert_eq!(without_closures("app::{impl#0}"), "app::{impl#0}");
        assert_eq!(
            arguments("poll<fn(a::B, c::D) -> e::F<g>, [u8; 2]>"),
            ["fn(a::B, c::D) -> e::F<g>", "[u8; 2]"]
        );
        assert!(arguments("<app::Row<u8> as app::Print>::print").is_empty());
        for (body, caller, name) in [
            (
                "{async_block#0}",
                "poll<app::load::{async_fn#0}::{async_block_env#0}<other::f::{async_block_env#0}>>",
                Some("app::load"),
            ),
            (
                "{async_fn#0}",
                "poll<&mut app::{impl#3}::load::{async_fn_env#0}, u8>",
                Some("load"),
            ),
            (
                "{closure#1}",
                "fold<u8, app::load::{closure_env#1}>",
                Some("app::load"),
            ),
            // An async function that awaits another one does not name it.
            ("{async_fn#0}", "{async_fn#0}", None),
            ("{async_fn#0}", "poll<app::load::{async_fn_env#1}>", None),
            (
                "{closure#0}",
                "fold<app::load::{closure_env#0}, app::store::{closure_env#0}>",
                None,
            ),
        ] {
            assert_eq!(container(body, caller), name, "{body} in {caller}");
        }
    }

    #[test]
    fn origins_follow_the_source_file() {
        let of = |file| Origin::of("app::run", Some(file));
        assert_eq!(of("/work/app/src/main.rs"), Origin::Program);
        assert_eq!(
            of("/home/u/.cargo/registry/src/index/a-1.0.0/src/lib.rs"),
            Origin::Dependency
        );
        assert_eq!(
            of("/rustc/abc/library/core/src/num/mod.rs"),
            Origin::Standard
        );
        assert_eq!(of("/build/zlib/deflate.c"), Origin::Unknown);
        assert_eq!(Origin::of("memcpy", None), Origin::Unknown);
        let own_source = concat!(env!("CARGO_MANIFEST_DIR"), "/src/io/hooks.rs");
        assert_eq!(Origin::of("measure", Some(own_source)), Origin::Profiler);
        assert_eq!(
            Origin::of("spanscope::runtime::enter", Some("/x/a.rs")),
            Origin::Profiler
        );
    }
}
