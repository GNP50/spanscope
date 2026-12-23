//! A root past its access limit says so and stops recording data.
#![cfg(feature = "dataflow")]

mod common;

use spanscope::profile::EvidenceStatus;

#[spanscope::trace(name = "step", flow)]
fn step(values: &[u64]) -> Vec<u64> {
    values
        .iter()
        .map(|value| value.rotate_left(7) ^ 0x9e37)
        .collect()
}

#[spanscope::trace(root, name = "short")]
fn short() {
    step(&[1, 2, 3, 4]);
}

#[spanscope::trace(root, name = "long")]
fn long() {
    let mut values = (0..16).collect::<Vec<_>>();
    for _ in 0..50 {
        values = step(&values);
    }
}

#[spanscope::trace(name = "branch_a", flow)]
fn branch_a(values: &[u64]) {
    std::thread::sleep(std::time::Duration::from_micros(100 + values[0] % 2));
}

#[spanscope::trace(name = "branch_b", flow)]
fn branch_b(values: &[u64]) {
    std::thread::sleep(std::time::Duration::from_micros(100 + values[1] % 2));
}

#[spanscope::trace(root, name = "branches")]
fn branches(count: usize) {
    let values = (0..600).collect::<Vec<_>>();
    for _ in 0..count {
        branch_a(&values);
        branch_b(&values);
    }
}

#[test]
fn too_many_accesses_truncate_the_data_flow_only() {
    // Read once, by the first recorded access of this process.
    std::env::set_var("SPANSCOPE_FLOW_LIMIT", "20");
    std::env::set_var("SPANSCOPE_FLOW_MIN_BYTES", "4096");
    short();
    long();
    // Eleven complete runs, then one that lost part of its accesses.
    (0..11).for_each(|_| branches(1));
    let candidates = |profile: &spanscope::profile::Profile| {
        let insights = profile.analysis.insights.iter();
        let kinds = insights.map(|insight| insight.kind.as_str());
        kinds.filter(|kind| *kind == "parallel.candidate").count()
    };
    assert_eq!(candidates(&common::export()), 1);
    branches(50);
    let profile = common::export();
    assert_eq!(candidates(&profile), 0);
    let section = &profile.analysis.sections["parallelism"].data;
    assert_eq!(section["runs"]["truncated"], 2);
    let short = common::only_root(&profile, "short");
    let flow = short.execution.flow.as_ref().unwrap();
    assert_eq!(flow.status, EvidenceStatus::Complete);
    // The threshold applies: 48 bytes of varied content are weak here.
    assert!(flow.values.iter().all(|value| value.weak));

    let long = common::only_root(&profile, "long");
    let flow = long.execution.flow.as_ref().unwrap();
    assert_eq!(flow.status, EvidenceStatus::Truncated);
    assert_eq!(flow.accesses.len(), 20);
    assert_eq!(long.execution.status, EvidenceStatus::Complete);
}
