//! `analysis.sections["parallelism"]`: classes, times, and candidates.
#![cfg(feature = "dataflow")]

mod common;

use serde_json::Value;
use spanscope::profile::{EvidenceStatus, Insight, Profile, Root};
use spanscope::trace;
use std::time::{Duration, Instant};

const RUNS: usize = 12;

/// Microseconds of work where a test expects a suggestion. A busy machine can stop a
/// thread for several milliseconds. After much shorter work, such a pause would make up
/// nearly all of the run, and then there is rightly nothing to gain.
const LONG: u64 = 5_000;

/// Keeps the thread busy, so that durations dominate the instrumentation.
fn work(values: &[u64], salt: u64, micros: u64) -> Vec<u64> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_micros(micros) {
        std::hint::spin_loop();
    }
    let mix = |value: &u64| value.rotate_left(9).wrapping_mul(salt | 1) ^ (salt << 32);
    values.iter().map(mix).collect()
}

fn section(profile: &Profile) -> &Value {
    &profile.analysis.sections["parallelism"].data
}

/// The name of the caller and of both functions of a pair.
fn pair<'a>(profile: &'a Profile, parent: &str, names: [&str; 2]) -> &'a Value {
    let span = |id: &Value| &profile.spans[id.as_u64().unwrap() as usize].name;
    let pairs = section(profile)["pairs"].as_array().unwrap();
    let mut found = pairs.iter().filter(|pair| {
        let chain = pair["parent_chain"].as_u64().unwrap() as u32;
        let mut both = [span(&pair["first"]), span(&pair["second"])];
        let mut wanted = names;
        both.sort_unstable();
        wanted.sort_unstable();
        common::span_name(profile, chain) == parent && both == wanted
    });
    let pair = found
        .next()
        .unwrap_or_else(|| panic!("{names:?} not observed"));
    assert!(found.next().is_none());
    pair
}

fn groups<'a>(profile: &'a Profile, parent: &'a str) -> impl Iterator<Item = &'a Value> {
    let groups = section(profile)["groups"].as_array().unwrap();
    groups.iter().filter(move |group| group["parent"] == parent)
}

fn members(group: &Value) -> Vec<&str> {
    let members = group["members"].as_array().unwrap().iter();
    let mut names = members
        .map(|member| member["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    names.sort_unstable();
    names
}

fn insights<'a>(profile: &'a Profile, parent: &'a str) -> impl Iterator<Item = &'a Insight> {
    let insights = profile.analysis.insights.iter();
    insights
        .filter(|insight| insight.kind == "parallel.candidate")
        .filter(move |insight| insight.data["parent"] == parent)
}

fn times<'a>(profile: &'a Profile, root: &Root) -> &'a Value {
    let roots = section(profile)["roots"].as_array().unwrap();
    let mut roots = roots.iter();
    roots.find(|times| times["uid"] == root.uid).unwrap()
}

/// Exclusive time of a function in one root.
fn own_time(profile: &Profile, root: &Root, name: &str) -> u64 {
    let segments = root.execution.segments.iter();
    segments
        .filter(|segment| common::owner(profile, root, segment.id) == name)
        .map(|segment| segment.t_end_ns - segment.t_start_ns)
        .sum()
}

#[trace(name = "d_a", flow)]
fn d_a(seed: u64) -> Vec<u64> {
    work(&(0..64).collect::<Vec<_>>(), seed + 3, 50)
}

#[trace(name = "d_b", flow)]
fn d_b(values: &[u64]) -> Vec<u64> {
    work(values, 5, LONG)
}

#[trace(name = "d_c", flow)]
fn d_c(values: &[u64]) -> Vec<u64> {
    work(values, 7, LONG * 3 / 2)
}

#[trace(name = "d_d", flow)]
fn d_d(left: &[u64], right: &[u64]) -> Vec<u64> {
    work(&[left, right].concat(), 11, 50)
}

#[trace(root, name = "diamond")]
fn diamond(seed: u64) {
    let values = d_a(seed);
    let left = d_b(&values);
    let right = d_c(&values);
    d_d(&left, &right);
}

#[test]
fn diamond_branches_are_independent() {
    (0..RUNS as u64).for_each(diamond);
    let profile = common::export();
    let branches = pair(&profile, "diamond", ["d_b", "d_c"]);
    assert_eq!(branches["class"], "independent_observed");
    assert_eq!(branches["cases"], RUNS);
    assert_eq!(branches["shared_data"][0]["name"], "values");
    for (from, to) in [
        ("d_a", "d_b"),
        ("d_a", "d_c"),
        ("d_b", "d_d"),
        ("d_c", "d_d"),
    ] {
        let pair = pair(&profile, "diamond", [from, to]);
        assert_eq!(pair["class"], "conflict", "{from} {to}");
        assert_eq!(pair["conflicting_cases"], RUNS);
        assert_eq!(pair["conflicts"][0]["kind"], "read_after_write");
    }

    let mut roots = profile.roots.iter();
    let root = roots
        .find(|root| profile.spans[root.span as usize].name == "diamond")
        .unwrap();
    let own = |name| own_time(&profile, root, name);
    let times = times(&profile, root);
    let time = |field: &str| times[field].as_u64().unwrap();
    let shortest = own("d_a") + own("d_b").max(own("d_c")) + own("d_d");
    let total = own("d_a") + own("d_b") + own("d_c") + own("d_d") + own("diamond");
    assert_eq!(time("t1_ns"), total);
    assert!(time("t_inf_ns") >= shortest);
    assert!(time("t_inf_ns") <= shortest + own("diamond"));
    assert_eq!(time("observed_critical_path_ns"), total);
    // Two cores are enough for two branches.
    for estimate in times["by_cores"].as_array().unwrap() {
        assert_eq!(estimate["duration_ns"], time("t_inf_ns"));
    }

    let group = groups(&profile, "diamond").next().unwrap();
    assert_eq!(members(group), ["d_b", "d_c"]);
    assert_eq!(group["conflicting_cases"], 0);
    assert_eq!(group["candidate"], true);
    assert!(group["members"][0]["file"]
        .as_str()
        .unwrap()
        .ends_with("parallelism.rs"));
    let insight = insights(&profile, "diamond").next().unwrap();
    assert_eq!(insight.data, *group);
    let text = format!("{} {}", insight.title, insight.explanation);
    assert!(text.contains("global variables") && !text.contains("paralleli"));
}

#[trace(name = "c_a", flow)]
fn c_a(seed: u64) -> Vec<u64> {
    work(&(100..164).collect::<Vec<_>>(), seed + 3, 50)
}

#[trace(name = "c_b", flow)]
fn c_b(values: &[u64]) -> Vec<u64> {
    work(values, 5, 50)
}

#[trace(name = "c_c", flow)]
fn c_c(values: &[u64]) -> Vec<u64> {
    work(values, 7, 50)
}

#[trace(root, name = "chain")]
fn chain(seed: u64) {
    let mut values = c_a(seed);
    values = c_b(&values);
    c_c(&values);
}

#[test]
fn a_chain_has_no_candidate() {
    (0..RUNS as u64).for_each(chain);
    let profile = common::export();
    let class = |names| pair(&profile, "chain", names)["class"].clone();
    assert_eq!(class(["c_a", "c_b"]), "conflict");
    assert_eq!(class(["c_b", "c_c"]), "conflict");
    // `c_a` and `c_c` share no data, but `c_b` stands between them.
    let ends = pair(&profile, "chain", ["c_a", "c_c"]);
    assert_eq!(ends["class"], "conflict");
    let between = ends["through"][0].as_u64().unwrap() as usize;
    assert_eq!(profile.spans[between].name, "c_b");
    assert_eq!(insights(&profile, "chain").count(), 0);
    assert_eq!(groups(&profile, "chain").count(), 0);
}

#[trace(name = "m_known", flow)]
fn m_known(values: &[u64]) -> Vec<u64> {
    work(values, 13, 50)
}

#[trace(name = "m_silent")]
fn m_silent(values: &[u64]) -> Vec<u64> {
    work(values, 17, 50)
}

#[trace(root, name = "mixed")]
fn mixed() {
    let values = (200..264).collect::<Vec<_>>();
    m_known(&values);
    m_silent(&values);
}

#[test]
fn a_sibling_without_a_declaration_is_unknown() {
    (0..RUNS).for_each(|_| mixed());
    let profile = common::export();
    let pair = pair(&profile, "mixed", ["m_known", "m_silent"]);
    assert_eq!(pair["class"], "unknown");
    assert_eq!(pair["incomplete_cases"], RUNS);
    assert_eq!(groups(&profile, "mixed").count(), 0);
    // Nothing moves across a call that says nothing about its data.
    let section = section(&profile)["roots"].as_array().unwrap();
    let root = profile
        .roots
        .iter()
        .find(|root| profile.spans[root.span as usize].name == "mixed")
        .unwrap();
    let times = section.iter().find(|times| times["uid"] == root.uid);
    let times = times.unwrap();
    let known = own_time(&profile, root, "m_known") + own_time(&profile, root, "m_silent");
    assert!(times["t_inf_ns"].as_u64().unwrap() >= known);
}

#[trace(name = "s_first", flow)]
fn s_first(values: &[u64]) -> u64 {
    work(values, 19, 50).len() as u64
}

#[trace(name = "s_second", flow)]
fn s_second(values: &[u64]) -> u64 {
    work(values, 23, 50).len() as u64
}

#[trace(name = "s_sink", flow)]
fn s_sink(_first: u64, _second: u64) -> u64 {
    0
}

#[trace(root, name = "small")]
fn small() {
    let values = (300..364).collect::<Vec<_>>();
    // Both return 64: the sink could have used either one.
    let (first, second) = (s_first(&values), s_second(&values));
    s_sink(first, second);
}

#[test]
fn equal_small_results_prove_nothing() {
    (0..RUNS).for_each(|_| small());
    let profile = common::export();
    let class = |names| pair(&profile, "small", names)["class"].clone();
    assert_eq!(class(["s_first", "s_second"]), "independent_observed");
    assert_eq!(class(["s_first", "s_sink"]), "unknown");
    assert_eq!(class(["s_second", "s_sink"]), "unknown");
}

#[trace(name = "l_first", flow)]
fn l_first(values: &[u64]) -> u64 {
    work(values, 31, LONG).len() as u64
}

#[trace(name = "l_second", flow)]
fn l_second(values: &[u64], hint: u64) -> Vec<u64> {
    work(values, hint, LONG)
}

#[trace(root, name = "nearly")]
fn nearly(hint: u64) {
    let values = (600..664).collect::<Vec<_>>();
    l_first(&values);
    l_second(&values, hint);
}

#[trace(root, name = "often_unclear")]
fn often_unclear(hint: u64) {
    let values = (700..764).collect::<Vec<_>>();
    l_first(&values);
    l_second(&values, hint);
}

#[test]
fn one_doubtful_case_in_many_leaves_a_probable_candidate() {
    // A hint of 64 could be the result of the first call, or a coincidence.
    (0..40).for_each(|run| nearly(if run == 7 { 64 } else { 9 }));
    (0..40).for_each(|run| often_unclear(if run % 8 == 7 { 64 } else { 9 }));
    let profile = common::export();
    let names = ["l_first", "l_second"];
    let likely = pair(&profile, "nearly", names);
    assert_eq!(likely["class"], "likely_independent");
    assert_eq!(
        (&likely["uncertain_cases"], &likely["cases"]),
        (&1.into(), &40.into())
    );
    let group = groups(&profile, "nearly").next().unwrap();
    assert_eq!(group["class"], "likely_independent");
    assert_eq!(
        (&group["doubtful_cases"], &group["doubtful_of"]),
        (&1.into(), &40.into())
    );
    let insight = insights(&profile, "nearly").next().unwrap();
    assert!(insight.title.contains("probably"), "{}", insight.title);
    assert!(insight.explanation.contains("in 1 of 40 cases"));

    assert_eq!(pair(&profile, "often_unclear", names)["class"], "unknown");
    assert_eq!(groups(&profile, "often_unclear").count(), 0);
}

#[trace(name = "p_part", flow)]
fn p_part(values: &[u64]) -> Vec<u64> {
    work(values, 29, LONG)
}

#[trace(root, name = "loop")]
fn repeated() {
    let values = (400..528).collect::<Vec<_>>();
    values.chunks(32).for_each(|part| drop(p_part(part)));
}

#[test]
fn repeated_calls_form_a_group_of_their_own() {
    (0..RUNS).for_each(|_| repeated());
    let profile = common::export();
    let pair = pair(&profile, "loop", ["p_part", "p_part"]);
    assert_eq!(pair["class"], "independent_observed");
    // Four calls form six pairs.
    assert_eq!(pair["cases"], 6 * RUNS);
    // The profile does not know where the parts came from, and says so.
    assert_eq!(pair["untraced_cases"], 6 * RUNS);
    let insight = insights(&profile, "loop").next().unwrap();
    assert!(insight.title.starts_with("Calls of p_part"));
    assert!(insight
        .explanation
        .contains("no recorded call had produced"));
    let saved = |index: usize| {
        let cores = &insight.data["saved_by_cores"];
        cores[index]["saved_ns"].as_u64().unwrap()
    };
    assert!(saved(0) < saved(1));
    assert_eq!(saved(1), insight.data["saved_ns"].as_u64().unwrap());
}

#[trace(name = "t_left", flow)]
fn t_left(values: &[u64]) -> Vec<u64> {
    work(values, 31, 300)
}

#[trace(name = "t_right", flow)]
fn t_right(values: &[u64]) -> Vec<u64> {
    work(values, 37, 300)
}

#[trace(name = "t_merge", flow)]
fn t_merge(left: Vec<u64>, right: Vec<u64>) -> Vec<u64> {
    work(&[left, right].concat(), 41, 50)
}

#[trace(root, name = "threads")]
fn threads() {
    let values = (600..664).collect::<Vec<_>>();
    let parent = spanscope::context::propagate();
    let (left, right) = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let _attached = parent.attach();
            t_left(&values)
        });
        let right = t_right(&values);
        (worker.join().unwrap(), right)
    });
    parent.join_point();
    t_merge(left, right);
}

#[test]
fn work_on_real_threads_keeps_its_edges() {
    threads();
    let profile = common::export();
    let root = common::only_root(&profile, "threads");
    assert_eq!(root.execution.status, EvidenceStatus::Complete);
    let flow = root.execution.flow.as_ref().unwrap();
    assert_eq!(flow.status, EvidenceStatus::Complete);
    let strong = flow.dependencies.iter().filter(|edge| !edge.weak);
    assert_eq!(strong.count(), 2);
    let times = times(&profile, root);
    let time = |field: &str| times[field].as_u64().unwrap();
    // The run already overlaps the two branches.
    let branch = own_time(&profile, root, "t_left").min(own_time(&profile, root, "t_right"));
    assert!(time("t_inf_ns") + branch <= time("t1_ns"));
    assert!(time("t_inf_ns") <= time("observed_critical_path_ns"));
    assert!(time("observed_critical_path_ns") <= time("t1_ns"));
}

#[cfg(feature = "object-tracking")]
mod objects {
    use super::*;
    use spanscope::{InstanceId, Tracked};

    #[derive(Tracked)]
    struct State {
        #[tracked(id)]
        id: InstanceId,
        total: u64,
    }

    impl State {
        fn new() -> Self {
            let id = InstanceId::new();
            Self { id, total: 1 }
        }
    }

    #[trace(name = "o_grow", flow)]
    fn o_grow(state: &mut State) {
        state.total += work(&[1], 3, 50).len() as u64;
    }

    #[trace(name = "o_shrink", flow)]
    fn o_shrink(state: &mut State) {
        state.total -= work(&[1], 3, 50).len() as u64;
    }

    #[trace(name = "o_view", flow)]
    fn o_view(state: &State) -> u64 {
        state.total + work(&[1], 3, LONG).len() as u64
    }

    #[trace(name = "o_print", flow)]
    fn o_print(state: &State) -> u64 {
        state.total * work(&[1], 3, LONG).len() as u64
    }

    #[trace(root, name = "writers")]
    fn writers() {
        let mut state = State::new();
        o_grow(&mut state);
        o_shrink(&mut state);
    }

    #[trace(root, name = "readers")]
    fn readers() {
        let state = State::new();
        o_view(&state);
        o_print(&state);
    }

    #[test]
    fn writing_one_object_conflicts() {
        (0..RUNS).for_each(|_| writers());
        let profile = common::export();
        let pair = pair(&profile, "writers", ["o_grow", "o_shrink"]);
        assert_eq!(pair["class"], "conflict");
        assert_eq!(pair["conflicting_cases"], RUNS);
        let conflicts = pair["conflicts"].as_array().unwrap();
        let kinds = conflicts.iter().map(|entry| entry["kind"].as_str());
        assert!(kinds
            .into_iter()
            .any(|kind| kind == Some("write_after_write")));
        let example = conflicts[0]["example"].as_str().unwrap();
        assert!(example.contains("State #"), "{example}");
        assert_eq!(groups(&profile, "writers").count(), 0);
    }

    #[test]
    fn reading_one_object_does_not() {
        (0..RUNS).for_each(|_| readers());
        let profile = common::export();
        let pair = pair(&profile, "readers", ["o_view", "o_print"]);
        assert_eq!(pair["class"], "independent_observed");
        assert_eq!(pair["shared_data"][0]["cases"], RUNS);
        assert_eq!(insights(&profile, "readers").count(), 1);
    }
}

mod asynchronous {
    use super::*;

    async fn wait(millis: u64) {
        tokio::time::sleep(Duration::from_millis(millis)).await;
    }

    #[trace(flow)]
    async fn w_left(values: &[u64]) -> Vec<u64> {
        wait(4).await;
        work(values, 1, 0)
    }

    #[trace(flow)]
    async fn w_right(values: &[u64]) -> Vec<u64> {
        wait(3).await;
        work(values, 2, 0)
    }

    #[trace(root)]
    async fn waiting(seed: u64) {
        let values = work(&[seed; 8], seed, 0);
        w_left(&values).await;
        w_right(&values).await;
    }

    #[trace(root)]
    async fn joined(seed: u64) {
        let values = work(&[seed; 8], seed, 0);
        tokio::join!(w_left(&values), w_right(&values));
    }

    fn block_on(future: impl std::future::Future) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build();
        runtime.unwrap().block_on(future);
    }

    /// The calls compute almost nothing: all that can be saved is waiting.
    #[test]
    fn waits_in_a_row_are_a_candidate() {
        block_on(async {
            for seed in 0..RUNS as u64 {
                waiting(seed).await;
            }
        });
        let profile = common::export();
        let found = insights(&profile, "parallelism::asynchronous::waiting").collect::<Vec<_>>();
        assert_eq!(found.len(), 1);
        let saved = found[0].data["saved_ns"].as_u64().unwrap();
        assert!(saved >= RUNS as u64 * 3_000_000, "{saved}");
        assert!(found[0].data["root_share"].as_f64().unwrap() < 0.6);
        assert_eq!(found[0].data["saved_by_cores"][0]["saved_ns"], saved);
        assert!(found[0].explanation.contains("of the time of these runs"));
    }

    #[test]
    fn waits_that_overlap_are_not() {
        block_on(async {
            for seed in 0..RUNS as u64 {
                joined(seed).await;
            }
        });
        let profile = common::export();
        assert_eq!(
            insights(&profile, "parallelism::asynchronous::joined").count(),
            0
        );
    }
}
