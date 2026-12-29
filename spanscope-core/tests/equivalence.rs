//! Events and the guards of a Rust program drive one state machine: the same calls at
//! the same times give the same profile. Random bytes give no panic.
#![cfg(feature = "ingest")]

mod common;

use common::*;
use serde_json::Value;
use spanscope_core::config::{ConfigBuilder, Platform};
use spanscope_core::host::{install, Edge, Host};
use spanscope_core::ingest::{self, wire::flag, wire::kind, wire::RECORD_SIZE};
use spanscope_core::runtime::{Attachment, GuardKind, Handle, SpanDescriptor, Task, ThreadState};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

struct Random(u64);

impl Random {
    fn next(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % below
    }
}

/// What both sides can record. `lane` is a thread.
trait Recorder {
    fn enter(&mut self, lane: usize, at: u64, site: usize, call: u64, parent: u64, root: bool);
    fn exit(&mut self, lane: usize, at: u64, call: u64, cancelled: bool);
    fn begin(&mut self, lane: usize, at: u64, site: usize, call: u64, parent: u64, root: bool);
    fn resume(&mut self, lane: usize, at: u64, call: u64);
    fn suspend(&mut self, lane: usize, at: u64, call: u64);
    fn finish(&mut self, lane: usize, at: u64, call: u64, cancelled: bool);
    fn size(&mut self, lane: usize, at: u64, call: u64, size: u64);
    fn metric(&mut self, lane: usize, at: u64, call: u64, value: f64);
    fn spawn(&mut self, lane: usize, at: u64, spawn: u64, parent: u64);
    fn attach(&mut self, lane: usize, at: u64, attachment: u64, spawn: u64);
    fn detach(&mut self, lane: usize, at: u64, attachment: u64);
    fn join(&mut self, lane: usize, at: u64, spawn: u64, parent: u64);
}

const SITES: [&str; 5] = ["a", "b", "c", "d", "e"];
const LANES: usize = 2;

#[derive(Clone, Copy, PartialEq)]
enum Open {
    Call(u64),
    Poll(u64),
    Attached(u64, u64),
}

/// Plays a random program whose calls nest like those of a real one.
fn play(seed: u64, recorder: &mut impl Recorder) -> u64 {
    let mut random = Random(seed);
    let mut stacks: [Vec<Open>; LANES] = [Vec::new(), Vec::new()];
    let (mut at, mut last) = (1_000, 0);
    let mut idle = Vec::<u64>::new();
    let mut spawns = Vec::<(u64, u64, usize)>::new();
    let parent_of = |stack: &[Open]| match stack.last() {
        Some(Open::Call(id) | Open::Poll(id) | Open::Attached(_, id)) => *id,
        None => 0,
    };
    // A thread gets its number with its first event, a guard's when it starts.
    for lane in 0..LANES {
        last += 1;
        recorder.enter(lane, at, 0, last, 0, false);
        recorder.exit(lane, at + 1, last, false);
        at += 1;
    }
    for step in 0..6_000 {
        at += 1 + random.next(5_000);
        let lane = random.next(LANES as u64) as usize;
        let parent = parent_of(&stacks[lane]);
        let ending = step > 5_000;
        last += 1;
        let site = random.next(SITES.len() as u64) as usize;
        match random.next(12) {
            0..=3 if !ending && stacks[lane].len() < 12 => {
                let root = random.next(4) == 0;
                recorder.enter(lane, at, site, last, parent, root);
                stacks[lane].push(Open::Call(last));
            }
            4 if !ending && idle.len() < 8 => {
                recorder.begin(lane, at, site, last, parent, random.next(4) == 0);
                idle.push(last);
            }
            5 | 6 if !idle.is_empty() => {
                let task = idle.remove(random.next(idle.len() as u64) as usize);
                recorder.resume(lane, at, task);
                stacks[lane].push(Open::Poll(task));
            }
            7 => match stacks[lane].last() {
                Some(Open::Call(call)) => recorder.size(lane, at, *call, 1 + random.next(9_000)),
                Some(_) => recorder.metric(lane, at, parent, random.next(100) as f64),
                None => {}
            },
            8 if !ending && parent != 0 && spawns.len() < 4 => {
                recorder.spawn(lane, at, last, parent);
                spawns.push((last, parent, lane));
                let other = 1 - lane;
                last += 1;
                at += 5;
                recorder.attach(other, at, last, last - 1);
                stacks[other].push(Open::Attached(last, parent));
            }
            _ => match stacks[lane].pop() {
                Some(Open::Call(call)) => recorder.exit(lane, at, call, random.next(9) == 0),
                Some(Open::Poll(task)) => {
                    recorder.suspend(lane, at, task);
                    if ending || random.next(3) == 0 {
                        recorder.finish(lane, at, task, random.next(9) == 0);
                    } else {
                        idle.push(task);
                    }
                }
                Some(Open::Attached(attachment, _)) => {
                    recorder.detach(lane, at, attachment);
                    if let Some(position) = spawns.iter().position(|(_, parent, from)| {
                        *from != lane && parent_of(&stacks[*from]) == *parent
                    }) {
                        let (spawn, parent, from) = spawns.remove(position);
                        at += 5;
                        recorder.join(from, at, spawn, parent);
                    }
                }
                None => {}
            },
        }
    }
    at
}

struct Events {
    lanes: Vec<Writer>,
    sites: Vec<u32>,
    metric: u32,
}

impl Events {
    #[allow(clippy::too_many_arguments)]
    fn put(&mut self, lane: usize, kind: u8, flags: u8, site: u32, call: u64, value: u64, at: u64) {
        self.lanes[lane].put(kind, flags, site, call, value, at);
        // One record at a time keeps the order between the threads.
        self.lanes[lane].send();
    }
}

fn flags(asynchronous: bool, root: bool, cancelled: bool) -> u8 {
    let on = |condition: bool, flag: u8| if condition { flag } else { 0 };
    on(asynchronous, flag::ASYNC) | on(root, flag::ROOT) | on(cancelled, flag::CANCELLED)
}

impl Recorder for Events {
    fn enter(&mut self, lane: usize, at: u64, site: usize, call: u64, parent: u64, root: bool) {
        let site = self.sites[site];
        self.put(
            lane,
            kind::START,
            flags(false, root, false),
            site,
            call,
            parent,
            at,
        );
    }
    fn exit(&mut self, lane: usize, at: u64, call: u64, cancelled: bool) {
        self.put(
            lane,
            kind::END,
            flags(false, false, cancelled),
            0,
            call,
            0,
            at,
        );
    }
    fn begin(&mut self, lane: usize, at: u64, site: usize, call: u64, parent: u64, root: bool) {
        let site = self.sites[site];
        self.put(
            lane,
            kind::START,
            flags(true, root, false),
            site,
            call,
            parent,
            at,
        );
    }
    fn resume(&mut self, lane: usize, at: u64, call: u64) {
        self.put(lane, kind::RESUME, 0, 0, call, 0, at);
    }
    fn suspend(&mut self, lane: usize, at: u64, call: u64) {
        self.put(lane, kind::SUSPEND, 0, 0, call, 0, at);
    }
    fn finish(&mut self, lane: usize, at: u64, call: u64, cancelled: bool) {
        self.exit(lane, at, call, cancelled);
    }
    fn size(&mut self, lane: usize, at: u64, call: u64, size: u64) {
        self.put(lane, kind::SIZE, 0, 0, call, size, at);
    }
    fn metric(&mut self, lane: usize, at: u64, call: u64, value: f64) {
        self.put(
            lane,
            kind::METRIC,
            0,
            self.metric,
            call,
            value.to_bits(),
            at,
        );
    }
    fn spawn(&mut self, lane: usize, at: u64, spawn: u64, parent: u64) {
        self.put(lane, kind::SPAWN, 0, 0, spawn, parent, at);
    }
    fn attach(&mut self, lane: usize, at: u64, attachment: u64, spawn: u64) {
        self.put(lane, kind::ATTACH, 0, 0, attachment, spawn, at);
    }
    fn detach(&mut self, lane: usize, at: u64, attachment: u64) {
        self.put(lane, kind::DETACH, flag::LAST, 0, attachment, 0, at);
    }
    fn join(&mut self, lane: usize, at: u64, spawn: u64, parent: u64) {
        self.put(lane, kind::JOIN, 0, 0, spawn, parent, at);
        self.put(lane, kind::RELEASE, 0, 0, spawn, 0, at);
    }
}

static NOW: AtomicU64 = AtomicU64::new(0);

struct Fake;

impl Edge for Fake {
    fn now(&self) -> u64 {
        NOW.load(Ordering::Relaxed)
    }
}

impl Platform for Fake {
    fn install() {
        install(Host::new(|| NOW.load(Ordering::Relaxed)));
    }
}

/// The calls that guards and futures of the `spanscope` crate make.
struct Guards {
    lanes: Vec<ThreadState<Fake>>,
    sites: Vec<&'static SpanDescriptor>,
    calls: HashMap<u64, GuardKind>,
    tasks: HashMap<u64, (Task, u64)>,
    spawns: HashMap<u64, Handle>,
    attachments: HashMap<u64, Attachment>,
}

fn set(at: u64) {
    NOW.store(at, Ordering::Relaxed);
}

impl Recorder for Guards {
    fn enter(&mut self, lane: usize, at: u64, site: usize, call: u64, _: u64, root: bool) {
        set(at);
        let guard = self.lanes[lane].enter(self.sites[site], root);
        self.calls.insert(call, guard);
    }
    fn exit(&mut self, lane: usize, at: u64, call: u64, cancelled: bool) {
        set(at);
        self.lanes[lane].exit(&self.calls.remove(&call).unwrap(), cancelled);
    }
    fn begin(&mut self, lane: usize, at: u64, site: usize, call: u64, _: u64, root: bool) {
        set(at);
        let task = self.lanes[lane].start_task(self.sites[site], root);
        self.tasks.insert(call, (task, 0));
    }
    fn resume(&mut self, lane: usize, at: u64, call: u64) {
        set(at);
        let (task, since) = self.tasks.get_mut(&call).unwrap();
        *since = at;
        task.count_poll();
        self.lanes[lane].begin_poll(task);
    }
    fn suspend(&mut self, lane: usize, at: u64, call: u64) {
        set(at);
        let (task, since) = self.tasks.get_mut(&call).unwrap();
        task.polled(&self.lanes[lane].end_poll(at - *since, false));
    }
    fn finish(&mut self, lane: usize, at: u64, call: u64, cancelled: bool) {
        set(at);
        let (task, _) = self.tasks.remove(&call).unwrap();
        self.lanes[lane].finish_task(task, cancelled);
    }
    fn size(&mut self, lane: usize, _: u64, _: u64, size: u64) {
        self.lanes[lane].size(size);
    }
    fn metric(&mut self, lane: usize, _: u64, _: u64, value: f64) {
        self.lanes[lane].metric("metric", value);
    }
    fn spawn(&mut self, lane: usize, at: u64, spawn: u64, _: u64) {
        set(at);
        let handle = self.lanes[lane].propagate();
        self.spawns.insert(spawn, handle);
    }
    fn attach(&mut self, lane: usize, at: u64, attachment: u64, spawn: u64) {
        set(at);
        let attached = self.spawns[&spawn].attachment();
        self.lanes[lane].attach(&attached);
        self.attachments.insert(attachment, attached);
    }
    fn detach(&mut self, lane: usize, at: u64, attachment: u64) {
        set(at);
        let attached = self.attachments.remove(&attachment).unwrap();
        self.lanes[lane].detach(&attached);
    }
    fn join(&mut self, lane: usize, at: u64, spawn: u64, _: u64) {
        set(at);
        let handle = self.spawns.remove(&spawn).unwrap();
        self.lanes[lane].join(&handle);
    }
}

fn by_events(seed: u64) {
    start();
    let mut events = Events {
        lanes: vec![Writer::new("0"), Writer::new("1")],
        sites: SITES.map(site).to_vec(),
        metric: ingest::intern("metric").unwrap(),
    };
    let end = play(seed, &mut events);
    ingest::flush(None, end).unwrap();
}

fn by_guards(seed: u64) {
    ConfigBuilder::<Fake>::new()
        .auto_flush(false)
        .init()
        .unwrap();
    let lane = |name: &str| ThreadState::new(Fake, Some(name.into()), Default::default());
    let descriptor = |name: &'static str| -> &'static SpanDescriptor {
        Box::leak(Box::new(SpanDescriptor::new(name, "case.x", 1, &[])))
    };
    let mut guards = Guards {
        lanes: vec![lane("0"), lane("1")],
        sites: SITES.map(descriptor).to_vec(),
        calls: HashMap::new(),
        tasks: HashMap::new(),
        spawns: HashMap::new(),
        attachments: HashMap::new(),
    };
    set(play(seed, &mut guards));
    spanscope_core::export::flush(None).unwrap();
}

/// Leaves out what names the run, its language, or its observer.
fn comparable(mut profile: Value) -> Value {
    for key in ["started_at", "program", "runtime", "build", "features"] {
        profile["meta"].as_object_mut().unwrap().remove(key);
    }
    for root in profile["roots"].as_array_mut().unwrap() {
        // Memory is that of the real process.
        for key in ["uid", "rss_entry_kb", "rss_exit_kb"] {
            root.as_object_mut().unwrap().remove(key);
        }
    }
    profile.as_object_mut().unwrap().remove("analysis");
    profile
}

#[test]
fn events_and_guards_give_the_same_profile() {
    for seed in [1, 7, 42, 1_234_567, 99_999_999_999] {
        let test = "events_and_guards_give_the_same_profile";
        let events = isolated(test, &format!("events-{seed}"), || by_events(seed));
        let guards = isolated(test, &format!("guards-{seed}"), || by_guards(seed));
        if events.is_null() {
            continue;
        }
        assert!(events["roots"].as_array().unwrap().len() > 50);
        assert!(events["chains"].as_array().unwrap().len() > 100);
        assert_eq!(dropped(&events), 0, "seed {seed}");
        let (events, guards) = (comparable(events), comparable(guards));
        for key in ["meta", "spans", "chains", "threads", "roots", "graph"] {
            assert!(events[key] == guards[key], "seed {seed}: {key} differs");
        }
        assert!(events == guards, "seed {seed}");
    }
}

#[test]
fn random_blocks_never_panic() {
    let profile = isolated("random_blocks_never_panic", "fuzz", || {
        start();
        let sites = SITES.map(site);
        let writer = Writer::new("main");
        let mut random = Random(0x5eed);
        for _ in 0..30_000 {
            let length = random.next(12 * RECORD_SIZE as u64) as usize;
            let mut block = (0..length)
                .map(|_| random.next(256) as u8)
                .collect::<Vec<_>>();
            // Mostly plausible records, so that the damage reaches further.
            for record in block
                .chunks_mut(RECORD_SIZE)
                .filter(|r| r.len() == RECORD_SIZE)
            {
                if random.next(8) == 0 {
                    continue;
                }
                record[0] = 1 + random.next(23) as u8;
                record[4..8].copy_from_slice(&sites[random.next(5) as usize].to_le_bytes());
                record[8..16].copy_from_slice(&random.next(20).to_le_bytes());
                record[16..24].copy_from_slice(&random.next(70).to_le_bytes());
                record[24..32].copy_from_slice(&random.next(1 << 40).to_le_bytes());
            }
            ingest::submit(writer.track, &block).unwrap();
        }
        ingest::flush(None, 1 << 40).unwrap();
    });
    if !profile.is_null() {
        assert!(dropped(&profile) > 1_000);
    }
}
