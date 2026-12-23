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

#[test]
fn too_many_accesses_truncate_the_data_flow_only() {
    // Read once, by the first recorded access of this process.
    std::env::set_var("SPANSCOPE_FLOW_LIMIT", "20");
    std::env::set_var("SPANSCOPE_FLOW_MIN_BYTES", "4096");
    short();
    long();
    let profile = common::export();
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
