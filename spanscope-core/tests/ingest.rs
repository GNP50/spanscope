//! Every kind of event, written by hand.
#![cfg(feature = "ingest")]

mod common;

use common::*;
use spanscope_core::ingest::{self, wire::flag, wire::kind, wire::memo, wire::tag};

fn flush(at: u64) {
    ingest::flush(None, at).unwrap();
}

#[test]
fn nested_calls_split_time() {
    let profile = isolated("nested_calls_split_time", "nested", || {
        start();
        let (run, step) = (site("run"), site("step"));
        let mut main = Writer::new("main");
        main.root(run, 1, 100);
        main.enter(step, 2, 1, 200);
        main.exit(2, 500);
        main.enter(step, 3, 1, 600);
        main.put(kind::END, flag::CANCELLED, 0, 3, 0, 700);
        main.exit(1, 1_000);
        main.send();
        flush(1_000);
    });
    let run = chain(&profile, &["run"]);
    assert_eq!(
        (&run["total_ns"], &run["self_ns"]),
        (&900.into(), &500.into())
    );
    let step = chain(&profile, &["run", "step"]);
    assert_eq!(step["count"], 2);
    assert_eq!(step["cancelled"], 1);
    assert_eq!(step["total_ns"], 400);
    assert_eq!(profile["roots"][0]["execution"]["status"], "complete");
    assert_eq!(profile["roots"][0]["completion"], "complete");
    assert_eq!(profile["threads"][0]["name"], "main");
    assert_eq!(profile["meta"]["runtime"]["language"], "test");
    assert_eq!(profile["meta"]["duration_ns"], 1_000);
    assert_eq!(dropped(&profile), 0);
}

#[test]
fn annotations_reach_the_open_run() {
    let profile = isolated("annotations_reach_the_open_run", "annotations", || {
        start();
        let (run, step) = (site("run"), site("step"));
        let rows = ingest::intern("rows").unwrap();
        let source = ingest::intern("source").unwrap();
        let mut main = Writer::new("main");
        main.root(run, 1, 1);
        main.enter(step, 2, 1, 2);
        main.put(kind::METRIC, 0, rows, 2, 2.5_f64.to_bits(), 3);
        main.payload(kind::ATTRIBUTE, 0, source, 2, 3, b"csv");
        main.payload(kind::OUTCOME, 0, 0, 1, 3, b"ok");
        main.exit(2, 4);
        main.exit(1, 5);
        main.send();
        flush(5);
    });
    let root = &profile["roots"][0];
    assert_eq!(root["metrics"]["rows"], 2.5);
    assert_eq!(root["attributes"]["source"], "csv");
    assert_eq!(root["outcome"], "ok");
    assert_eq!(dropped(&profile), 0);
}

#[test]
fn two_tasks_alternate_on_one_thread() {
    let profile = isolated("two_tasks_alternate_on_one_thread", "tasks", || {
        start();
        let (run, load, parse) = (site("run"), site("load"), site("parse"));
        let mut main = Writer::new("main");
        let root = flag::ASYNC | flag::ROOT;
        main.put(kind::START, root, run, 1, 0, 0);
        main.put(kind::RESUME, 0, 0, 1, 0, 0);
        for call in [2, 3] {
            main.put(kind::START, flag::ASYNC, load, call, 1, 100);
        }
        main.put(kind::SUSPEND, 0, 0, 1, 0, 200);
        for (call, at) in [(2, 200), (3, 300), (2, 1_000), (3, 1_200)] {
            main.put(kind::RESUME, 0, 0, call, 0, at);
            if at >= 1_000 {
                main.enter(parse, 10 + call, call, at + 10);
                main.exit(10 + call, at + 60);
            }
            main.put(kind::SUSPEND, 0, 0, call, 0, at + 100);
        }
        main.exit(2, 1_300);
        main.exit(3, 1_300);
        main.put(kind::RESUME, 0, 0, 1, 0, 1_300);
        main.put(kind::SUSPEND, 0, 0, 1, 0, 1_400);
        main.exit(1, 1_400);
        main.send();
        flush(1_400);
    });
    let load = chain(&profile, &["run", "load"]);
    assert_eq!(load["count"], 2);
    assert_eq!(load["self_time_kind"], "active");
    assert_eq!(load["poll_count"], 4);
    assert_eq!(load["active_ns"], 400);
    assert_eq!(load["self_ns"], 300);
    assert_eq!(load["total_ns"], 2_400);
    assert_eq!(chain(&profile, &["run", "load", "parse"])["count"], 2);
    assert_eq!(chain(&profile, &["run"])["self_ns"], 300);
    // No spawn says who started the tasks, and the profile does not pretend to know.
    assert_eq!(profile["roots"][0]["execution"]["status"], "partial");
    assert_eq!(dropped(&profile), 0);
}

#[test]
fn a_detached_call_has_no_exclusive_time() {
    let profile = isolated("a_detached_call_has_no_exclusive_time", "detached", || {
        start();
        let (run, load, parse) = (site("run"), site("load"), site("parse"));
        let mut main = Writer::new("main");
        let detached = flag::ASYNC | flag::DETACHED;
        main.enter(run, 1, 0, 0);
        main.put(kind::START, detached | flag::ROOT, load, 2, 1, 100);
        main.put(kind::RESUME, 0, 0, 2, 0, 100);
        main.put(kind::SUSPEND, 0, 0, 2, 0, 300);
        main.exit(1, 1_000);
        main.enter(parse, 3, 2, 2_000);
        main.exit(3, 2_500);
        main.exit(2, 3_000);
        main.send();
        flush(3_000);
    });
    let load = chain(&profile, &["run", "load"]);
    assert_eq!(load["self_time_kind"], "unavailable");
    assert_eq!(
        (&load["self_ns"], &load["active_ns"]),
        (&0.into(), &0.into())
    );
    assert_eq!(load["total_ns"], 2_900);
    // What ran inside the caller is not the caller's own work.
    assert_eq!(chain(&profile, &["run"])["self_ns"], 800);
    assert_eq!(chain(&profile, &["run", "load", "parse"])["self_ns"], 500);
    assert_eq!(profile["roots"][0]["execution"]["status"], "complete");
    assert_eq!(dropped(&profile), 0);
}

#[test]
fn work_moves_to_another_track() {
    let profile = isolated("work_moves_to_another_track", "spawn", || {
        start();
        let (run, work) = (site("run"), site("work"));
        let (mut main, mut other) = (Writer::new("main"), Writer::new("worker"));
        main.root(run, 1, 0);
        main.put(kind::SPAWN, 0, 0, 50, 1, 100);
        main.send();
        other.put(kind::ATTACH, 0, 0, 60, 50, 200);
        other.enter(work, 1 << 40, 1, 210);
        other.exit(1 << 40, 400);
        other.put(kind::DETACH, flag::LAST, 0, 60, 0, 410);
        other.send();
        main.put(kind::JOIN, 0, 0, 50, 1, 500);
        main.put(kind::RELEASE, 0, 0, 50, 0, 500);
        main.exit(1, 600);
        main.send();
        flush(600);
    });
    let root = &profile["roots"][0];
    assert_eq!(root["completion"], "complete");
    assert_eq!(root["execution"]["status"], "complete");
    let invocations = root["execution"]["invocations"].as_array().unwrap();
    assert_eq!(invocations[1]["thread"], 1);
    assert_eq!(chain(&profile, &["run", "work"])["count"], 1);
    let kinds = root["execution"]["dependencies"].as_array().unwrap();
    for kind in ["spawn", "join"] {
        assert!(kinds.iter().any(|at| at["kind"] == kind), "{kind}");
    }
    assert_eq!(dropped(&profile), 0);
}

#[test]
fn streams_share_a_track_and_its_threads() {
    let profile = isolated("streams_share_a_track_and_its_threads", "streams", || {
        start();
        let work = site("work");
        let mut track = Writer::new("main");
        for (stream, at) in [(1_u64, 100), (2, 150), (3, 400), (4, 420), (5, 900)] {
            track.put(kind::STREAM, 0, 0, stream, 0, at);
            track.root(work, stream * 10, at);
            track.put(kind::STREAM, 0, 0, 0, 0, at);
            track.put(kind::STREAM, 0, 0, stream, 0, at);
            track.exit(stream * 10, at + 200);
            track.put(kind::STREAM, flag::LAST, 0, stream, 0, at + 200);
        }
        track.send();
        flush(1_200);
    });
    assert_eq!(chain(&profile, &["work"])["count"], 5);
    assert_eq!(chain(&profile, &["work"])["total_ns"], 1_000);
    // Two at a time at most. A track without events of its own is no thread.
    assert_eq!(profile["threads"].as_array().unwrap().len(), 2);
    assert_eq!(dropped(&profile), 0);
}

#[test]
fn repeated_arguments_suggest_a_cache() {
    let profile = isolated("repeated_arguments_suggest_a_cache", "probe", || {
        start();
        let (price, hidden) = (site("price"), site("hidden"));
        let mut main = Writer::new("main");
        for call in 1..=20 {
            let at = call * 1_000;
            main.enter(price, call, 0, at);
            let arguments = list(&[integer((call % 2) as i64)]);
            main.payload(kind::PROBE_ARGUMENTS, 0, 0, call, at, &arguments);
            main.payload(kind::PROBE_TEXT, 0, 0, call, at, b"(rate)");
            main.payload(kind::PROBE_RESULT, 0, 0, call, at, &integer(7));
            main.exit(call, at + 500);
        }
        main.enter(hidden, 30, 0, 30_000);
        main.put(kind::PROBE_ARGUMENTS, 0, 0, 30, 0, 30_000);
        main.exit(30, 30_100);
        main.send();
        flush(31_000);
    });
    assert!(kinds(&profile).contains(&"memo.candidate".into()));
    let probes = profile["memo"]["probes"].as_array().unwrap();
    let price = probes.iter().find(|probe| probe["calls"] == 20).unwrap();
    assert_eq!(price["repeated_calls"], 18);
    assert_eq!(price["results_checked"], true);
    assert_eq!(price["top_args"][0]["value"], "(rate)");
    let hidden = probes.iter().find(|probe| probe["calls"] == 1).unwrap();
    assert_eq!(hidden["untracked_calls"], 1);
}

#[test]
fn caches_are_counted() {
    let profile = isolated("caches_are_counted", "memo", || {
        start();
        let eta = ingest::intern("eta").unwrap();
        let mut main = Writer::new("main");
        for (operation, value) in [(memo::HIT, 2), (memo::MISS, 1), (memo::HIT, 3)] {
            main.put(kind::MEMO, 0, eta, operation, value, 1);
        }
        main.put(kind::MEMO, 0, eta, memo::ENTRIES, 9, 1);
        main.send();
        flush(1);
    });
    let eta = &profile["memo"]["functions"][0];
    assert_eq!((&eta["hits"], &eta["misses"]), (&5.into(), &1.into()));
    assert_eq!(eta["entries"], 9);
}

#[test]
fn declared_data_shows_independent_calls() {
    let profile = isolated("declared_data_shows_independent_calls", "flow", || {
        start();
        let (run, load) = (site("run"), [site("stock"), site("rates")]);
        let name = ingest::intern("result").unwrap();
        let mut main = Writer::new("main");
        for round in 0..12_u64 {
            let (base, at) = (round * 10, round * 100_000_000);
            main.root(run, base + 1, at);
            for (index, load) in load.into_iter().enumerate() {
                let (call, at) = (base + 2 + index as u64, at + 1 + index as u64 * 40_000_000);
                main.enter(load, call, base + 1, at);
                main.put(kind::FLOW, 0, name, call, 0, at);
                let data = list(&[
                    text("list"),
                    vec![tag::NULL],
                    vec![tag::NULL],
                    text(&format!("result of call {call}")),
                ]);
                main.payload(kind::FLOW, flag::EXIT, name, call, at + 39_000_000, &data);
                main.exit(call, at + 39_000_010);
            }
            main.exit(base + 1, at + 90_000_000);
        }
        main.send();
        flush(1_200_000_000);
    });
    // The first record of each call has no data and is dropped.
    assert_eq!(dropped(&profile), 24);
    let flow = &profile["roots"][0]["execution"]["flow"];
    assert_eq!(flow["accesses"].as_array().unwrap().len(), 2);
}

#[test]
fn a_changed_object_keeps_its_history() {
    let profile = isolated("a_changed_object_keeps_its_history", "track", || {
        start();
        let add = site("add");
        let object = |total: i64| {
            let mut data = vec![tag::OBJECT];
            data.extend(&text("Cart")[1..]);
            data.extend(integer(7));
            data.extend(1_u32.to_le_bytes());
            data.extend(&text("total")[1..]);
            data.extend(integer(total));
            data
        };
        let mut main = Writer::new("main");
        for call in 1..=3 {
            main.enter(add, call, 0, call * 10);
            main.payload(kind::TRACK, 0, 0, call, call * 10, &object(call as i64));
            main.payload(
                kind::TRACK,
                flag::EXIT,
                0,
                call,
                call * 10,
                &object(call as i64 + 1),
            );
            main.exit(call, call * 10 + 5);
        }
        main.send();
        flush(40);
    });
    let cart = &profile["objects"]["instances"][0];
    assert_eq!((&cart["key"], &cart["versions"]), (&"7".into(), &3.into()));
    assert_eq!(cart["field_changes"]["total"], 3);
}

#[test]
fn processor_time_comes_from_the_events() {
    let profile = isolated("processor_time_comes_from_the_events", "processor", || {
        start();
        let run = site("run");
        let mut main = Writer::new("main");
        main.put(kind::PROCESSOR, 0, 0, 0, 1_000_000, 0);
        main.root(run, 1, 0);
        main.put(kind::PROCESSOR, 0, 0, 0, 31_000_000, 20_000_000);
        main.exit(1, 20_000_000);
        main.send();
        flush(20_000_000);
    });
    let cores = &profile["analysis"]["sections"]["cores"]["data"];
    assert_eq!(cores["average_cores"], 1.5);
}

#[test]
fn malformed_events_are_dropped_and_counted() {
    let profile = isolated(
        "malformed_events_are_dropped_and_counted",
        "malformed",
        || {
            start();
            let run = site("run");
            let mut main = Writer::new("main");
            main.enter(run, 1, 0, 0);
            main.put(99, 0, 0, 1, 0, 1); // unknown kind
            main.put(kind::START, 0, 12_345, 2, 1, 2); // unknown site
            main.put(kind::SUSPEND, 0, 0, 77, 0, 3); // never started
            main.enter(run, 3, 4_444, 4); // unknown parent, still kept
            main.exit(3, 5);
            main.exit(1, 10);
            main.exit(1, 11); // twice
            main.put(kind::OUTCOME, flag::PAYLOAD, 0, 0, u64::MAX, 12); // longer than the block
            main.block.extend([1, 2, 3]);
            main.send();
            flush(12);
            assert!(ingest::submit(4_000, &[]).is_err());
        },
    );
    assert_eq!(dropped(&profile), 6);
    assert_eq!(chain(&profile, &["run"])["count"], 2);
}

#[test]
fn a_closed_track_ends_what_was_open() {
    let profile = isolated("a_closed_track_ends_what_was_open", "closed", || {
        start();
        let run = site("run");
        let mut main = Writer::new("main");
        main.root(run, 1, 0);
        main.enter(run, 2, 1, 5);
        main.send();
        ingest::close_track(main.track).unwrap();
        flush(12);
    });
    assert_eq!(dropped(&profile), 2);
    assert_eq!(profile["roots"][0]["completion"], "cancelled");
    assert_eq!(profile["meta"]["capture"]["snapshot_complete"], true);
}

#[test]
fn threads_deliver_while_another_one_flushes() {
    let profile = isolated(
        "threads_deliver_while_another_one_flushes",
        "parallel",
        || {
            start();
            let run = site("run");
            std::thread::scope(|scope| {
                for thread in 0..4_u64 {
                    scope.spawn(move || {
                        let mut writer = Writer::new("worker");
                        for call in 1..=20_000 {
                            writer.root(run, (thread << 40) + call, call * 10);
                            writer.exit((thread << 40) + call, call * 10 + 5);
                            if call % 500 == 0 {
                                writer.send();
                            }
                        }
                    });
                }
                for _ in 0..5 {
                    flush(0);
                }
            });
            flush(0);
        },
    );
    assert_eq!(chain(&profile, &["run"])["count"], 80_000);
    assert_eq!(chain(&profile, &["run"])["total_ns"], 400_000);
    assert_eq!(dropped(&profile), 0);
}

#[test]
fn nothing_is_accepted_before_the_start() {
    assert!(!ingest::is_collecting());
    assert!(ingest::open_track(None).is_err());
    assert!(ingest::submit(0, &[]).is_err());
    assert!(ingest::flush(None, 0).is_err());
}

#[test]
fn counted_bytes_stay_with_their_call() {
    let profile = isolated("counted_bytes_stay_with_their_call", "allocated", || {
        start();
        let (run, step, away) = (site("run"), site("step"), site("away"));
        let mut main = Writer::new("main");
        main.root(run, 1, 1);
        main.put(kind::ALLOCATED, 0, 0, 0, 100, 0);
        main.enter(step, 2, 1, 2);
        main.put(kind::ALLOCATED, 0, 0, 0, 4_000, 0);
        main.exit(2, 3);
        main.put(kind::ALLOCATED, 0, 0, 0, 20, 0);
        main.enter(away, 3, 1, 4);
        main.put(kind::ALLOCATED, flag::DETACHED, 0, 0, 0, 0);
        main.exit(3, 5);
        main.exit(1, 6);
        main.send();
        flush(6);
    });
    let capture = &profile["meta"]["capture"];
    assert_eq!(capture["alloc_bytes_tracked"], true);
    assert!(capture["heap_tracked"].is_null());
    let run = chain(&profile, &["run"]);
    assert_eq!(run["alloc_bytes"], 120);
    assert!(run["memory"].is_null() && run["alloc_unknown"].is_null());
    assert_eq!(chain(&profile, &["run", "step"])["alloc_bytes"], 4_000);
    let away = chain(&profile, &["run", "away"]);
    assert_eq!(
        (&away["alloc_unknown"], &away["alloc_bytes"]),
        (&true.into(), &0.into())
    );
    // A share of a total with holes would be a guess.
    assert!(!profile["analysis"]["insights"]
        .to_string()
        .contains("allocation."));
    assert_eq!(dropped(&profile), 0);
}
