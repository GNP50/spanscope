//! How each language writes the annotations, so that advice can be followed as it is.
//!
//! `languages.json` is the only place for these texts: the viewer imports the same file.

use crate::profile::{Parallelism, Runtime};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Debug, Deserialize)]
pub(crate) struct Language {
    #[cfg_attr(not(feature = "report"), allow(dead_code))]
    pub(crate) name: String,
    #[cfg_attr(not(feature = "sampler"), allow(dead_code))]
    pub(crate) trace: String,
    pub(crate) memo_probe_result: String,
    #[cfg_attr(not(feature = "dataflow"), allow(dead_code))]
    pub(crate) flow: String,
    /// How to find out whether a function may be cached.
    pub(crate) purity: String,
    /// State that no declaration shows.
    #[cfg_attr(not(feature = "dataflow"), allow(dead_code))]
    pub(crate) hidden: Vec<String>,
    /// What an estimated gain leaves out.
    #[cfg_attr(not(feature = "dataflow"), allow(dead_code))]
    pub(crate) contention: String,
    /// How to run calls at the same time. Absent for Rust, where threads just work.
    #[serde(default)]
    #[cfg_attr(not(feature = "dataflow"), allow(dead_code))]
    overlap: Option<Overlap>,
}

#[derive(Debug, Deserialize)]
#[cfg_attr(not(feature = "dataflow"), allow(dead_code))]
struct Overlap {
    /// For calls that are all asynchronous.
    wait: String,
    /// For other calls, by what the process can run at the same time.
    #[serde(default)]
    threads: Option<String>,
    #[serde(default)]
    waits: Option<String>,
    #[serde(default, rename = "async")]
    asynchronous: Option<String>,
}

impl Language {
    /// Advice for calls without a data conflict.
    #[cfg(feature = "dataflow")]
    pub(crate) fn overlap(&self, asynchronous: bool, runtime: Option<&Runtime>) -> Option<&str> {
        let overlap = self.overlap.as_ref()?;
        if asynchronous {
            return Some(&overlap.wait);
        }
        match runtime?.parallelism? {
            Parallelism::Threads => overlap.threads.as_deref(),
            Parallelism::Waits => overlap.waits.as_deref(),
            Parallelism::Async => overlap.asynchronous.as_deref(),
        }
    }
}

/// The language of a profile; without a runtime it is Rust.
pub(crate) fn of(runtime: Option<&Runtime>) -> &'static Language {
    static LANGUAGES: OnceLock<HashMap<String, Language>> = OnceLock::new();
    let languages = LANGUAGES.get_or_init(|| {
        serde_json::from_str(include_str!("languages.json")).expect("the file is part of the crate")
    });
    let name = runtime.map_or("rust", |runtime| runtime.language.as_str());
    languages.get(name).unwrap_or(&languages["other"])
}

#[cfg(feature = "enabled")]
static DECLARED: OnceLock<Runtime> = OnceLock::new();

/// For a language that records through the Rust runtime instead of sending events.
/// The first declaration counts.
#[cfg(feature = "enabled")]
pub fn declare_runtime(runtime: Runtime) {
    let _ = DECLARED.set(runtime);
}

/// The runtime of this process; `None` for Rust.
#[cfg(feature = "enabled")]
pub(crate) fn runtime() -> Option<&'static Runtime> {
    #[cfg(feature = "ingest")]
    let sent = crate::ingest::runtime();
    #[cfg(not(feature = "ingest"))]
    let sent = None;
    sent.or_else(|| DECLARED.get())
}

/// The language of this process.
#[cfg(feature = "enabled")]
pub(crate) fn current() -> &'static Language {
    of(runtime())
}

#[cfg(all(test, feature = "dataflow"))]
mod tests {
    use super::*;

    fn runtime(language: &str, parallelism: Option<Parallelism>) -> Runtime {
        Runtime {
            language: language.into(),
            version: String::new(),
            package: String::new(),
            package_version: String::new(),
            parallelism,
        }
    }

    #[test]
    fn advice_fits_what_the_process_can_do() {
        let advice = |parallelism, asynchronous| {
            let runtime = runtime("python", parallelism);
            of(Some(&runtime)).overlap(asynchronous, Some(&runtime))
        };
        assert!(advice(None, true).unwrap().contains("gather"));
        assert!(advice(Some(Parallelism::Waits), false)
            .unwrap()
            .contains("ProcessPoolExecutor"));
        assert!(!advice(Some(Parallelism::Threads), false)
            .unwrap()
            .contains("ProcessPoolExecutor"));
        assert_eq!(advice(None, false), None);
        assert_eq!(of(None).overlap(false, None), None);
        assert_eq!(of(Some(&runtime("cobol", None))).name, "this language");
    }
}
