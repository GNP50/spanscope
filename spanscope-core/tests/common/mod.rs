//! Writes events like a language package, and records each case in its own process.
#![allow(dead_code, missing_docs)]

use serde_json::Value;
use spanscope_core::config::ConfigBuilder;
use spanscope_core::ingest::{self, wire, wire::flag, wire::kind};
use spanscope_core::profile::Runtime;
use std::path::PathBuf;
use std::process::Command;

const CASE: &str = "SPANSCOPE_TEST_CASE";

pub fn output(case: &str) -> PathBuf {
    let name = format!("spanscope-{case}-{}.json", std::process::id());
    std::env::temp_dir().join(name)
}

/// Runs `work` in a new process, because a process has one collection, and returns the
/// profile it wrote. `test` is the name of the calling test, `case` that of the run.
pub fn isolated(test: &str, case: &str, work: impl FnOnce()) -> Value {
    if let Ok(running) = std::env::var(CASE) {
        if running == case {
            work();
            std::process::exit(0);
        }
        return Value::Null;
    }
    let path = output(case);
    let run = Command::new(std::env::current_exe().unwrap())
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(CASE, case)
        .env("SPANSCOPE_OUTPUT", &path)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{case}: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    serde_json::from_str(&text).unwrap()
}

pub fn start() {
    let runtime = Runtime {
        language: "test".into(),
        version: "1".into(),
        package: "spanscope-test".into(),
        package_version: "0".into(),
        parallelism: None,
    };
    ingest::start(ConfigBuilder::new(), runtime).unwrap();
}

/// One track and the block being filled.
pub struct Writer {
    pub track: u32,
    pub block: Vec<u8>,
}

impl Writer {
    pub fn new(name: &str) -> Self {
        Self {
            track: ingest::open_track(Some(name.into())).unwrap(),
            block: Vec::new(),
        }
    }

    pub fn put(&mut self, kind: u8, flags: u8, site: u32, call: u64, value: u64, at: u64) {
        self.block.extend([kind, flags, 0, 0]);
        self.block.extend(site.to_le_bytes());
        for word in [call, value, at] {
            self.block.extend(word.to_le_bytes());
        }
    }

    pub fn payload(&mut self, kind: u8, flags: u8, site: u32, call: u64, at: u64, data: &[u8]) {
        self.put(
            kind,
            flags | flag::PAYLOAD,
            site,
            call,
            data.len() as u64,
            at,
        );
        self.block.extend(data);
        while self.block.len() % wire::RECORD_SIZE != 0 {
            self.block.push(0);
        }
    }

    pub fn enter(&mut self, site: u32, call: u64, parent: u64, at: u64) {
        self.put(kind::START, 0, site, call, parent, at);
    }

    pub fn root(&mut self, site: u32, call: u64, at: u64) {
        self.put(kind::START, flag::ROOT, site, call, 0, at);
    }

    pub fn exit(&mut self, call: u64, at: u64) {
        self.put(kind::END, 0, 0, call, 0, at);
    }

    pub fn send(&mut self) {
        ingest::submit(self.track, &self.block).unwrap();
        self.block.clear();
    }
}

pub fn site(name: &str) -> u32 {
    ingest::site(name, "case.x", 1, &[]).unwrap()
}

/// Encodes an integer.
pub fn integer(value: i64) -> Vec<u8> {
    let mut data = vec![wire::tag::INTEGER, 8, 0, 0, 0];
    data.extend(value.to_le_bytes());
    data
}

pub fn text(value: &str) -> Vec<u8> {
    let mut data = vec![wire::tag::TEXT];
    data.extend((value.len() as u32).to_le_bytes());
    data.extend(value.as_bytes());
    data
}

pub fn list(items: &[Vec<u8>]) -> Vec<u8> {
    let mut data = vec![wire::tag::LIST];
    data.extend((items.len() as u32).to_le_bytes());
    data.extend(items.concat());
    data
}

/// The calls of one name: number, inclusive and exclusive time.
pub fn chain(profile: &Value, path: &[&str]) -> Value {
    let name = |id: &Value| profile["spans"][id.as_u64().unwrap() as usize]["name"].clone();
    profile["chains"]
        .as_array()
        .unwrap()
        .iter()
        .find(|chain| {
            let names = chain["path"].as_array().unwrap().iter().map(name);
            names.eq(path.iter().copied())
        })
        .unwrap_or_else(|| panic!("no chain {path:?} in {:#}", profile["chains"]))
        .clone()
}

pub fn kinds(profile: &Value) -> Vec<String> {
    let insights = profile["analysis"]["insights"].as_array().unwrap();
    insights
        .iter()
        .map(|insight| insight["kind"].as_str().unwrap().to_owned())
        .collect()
}

pub fn dropped(profile: &Value) -> u64 {
    profile["meta"]["capture"]["dropped_records"]
        .as_u64()
        .unwrap()
}
