//! `#[trace(flow)]`: which edges the declared accesses give, and which not.
#![cfg(feature = "dataflow")]

mod common;

use spanscope::profile::{
    DataDependencyKind, DataFlow, EvidenceStatus, Profile, Root, ValueIdentity,
};
use spanscope::trace;

fn flow(root: &Root) -> &DataFlow {
    root.execution
        .flow
        .as_ref()
        .expect("the root recorded data")
}

fn function<'a>(profile: &'a Profile, root: &Root, invocation: u64) -> &'a str {
    let invocations = &root.execution.invocations;
    let invocation = invocations.iter().find(|item| item.id == invocation);
    common::span_name(profile, invocation.unwrap().chain)
}

type Edge<'a> = (&'a str, &'a str, DataDependencyKind);

/// Edges that prove a dependency, by function name.
fn strong<'a>(profile: &'a Profile, root: &Root) -> Vec<Edge<'a>> {
    edges(profile, root, |weak, approximate| !weak && !approximate)
}

fn edges<'a>(
    profile: &'a Profile,
    root: &Root,
    keep: impl Fn(bool, bool) -> bool,
) -> Vec<Edge<'a>> {
    let mut edges = flow(root)
        .dependencies
        .iter()
        .filter(|edge| keep(edge.weak, edge.approximate))
        .map(|edge| {
            (
                function(profile, root, edge.from),
                function(profile, root, edge.to),
                edge.kind,
            )
        })
        .collect::<Vec<_>>();
    edges.sort_unstable();
    edges.dedup();
    edges
}

use DataDependencyKind::{ReadAfterWrite, WriteAfterRead, WriteAfterWrite};

#[trace(name = "source", flow)]
fn source(seed: u64) -> Vec<u64> {
    (0..64).map(|value| value * seed + 1).collect()
}

#[trace(name = "double", flow)]
fn double(values: &[u64]) -> Vec<u64> {
    values.iter().map(|value| value * 2).collect()
}

#[trace(name = "square", flow)]
fn square(values: &[u64]) -> Vec<u64> {
    values.iter().map(|value| value * value).collect()
}

#[trace(name = "sum", flow)]
fn sum(left: &[u64], right: Vec<u64>) -> u64 {
    left.iter().zip(right).map(|(a, b)| a ^ b).sum()
}

#[trace(root, name = "diamond")]
fn diamond() -> u64 {
    let values = source(3);
    let (left, right) = (double(&values), square(&values));
    sum(&left, right)
}

#[test]
fn values_link_their_producer_to_their_readers() {
    diamond();
    let profile = common::export();
    let root = common::only_root(&profile, "diamond");
    let expected = [
        ("double", "sum", ReadAfterWrite),
        ("source", "double", ReadAfterWrite),
        ("source", "square", ReadAfterWrite),
        ("square", "sum", ReadAfterWrite),
    ];
    assert_eq!(strong(&profile, root), expected);
    assert_eq!(edges(&profile, root, |_, _| true).len(), 4);
    assert_eq!(flow(root).status, EvidenceStatus::Complete);
    assert_eq!(root.execution.status, EvidenceStatus::Complete);
    for invocation in &root.execution.invocations {
        let declared = common::span_name(&profile, invocation.chain) != "diamond";
        assert_eq!(invocation.flow_complete, declared.then_some(true));
    }
    // The recording is not part of any segment, so self time stays consistent.
    let values = &flow(root).values;
    assert!(values
        .iter()
        .all(|value| value.identity == ValueIdentity::Fingerprint));
    assert!(profile.meta.features.contains(&"dataflow".to_owned()));
}

#[trace(name = "zero_a", flow)]
fn zero_a() -> u64 {
    0
}

#[trace(name = "empty_b", flow)]
fn empty_b() -> Vec<u64> {
    vec![0; 1_000]
}

#[trace(name = "use_small", flow)]
fn use_small(count: u64, zeros: &[u64], flag: bool) -> bool {
    flag && count == 0 && zeros.is_empty()
}

#[trace(root, name = "small_values")]
fn small_values() -> bool {
    let (count, zeros) = (zero_a(), empty_b());
    use_small(count, &zeros, true)
}

#[test]
fn small_or_uniform_values_give_no_strong_edge() {
    small_values();
    let profile = common::export();
    let root = common::only_root(&profile, "small_values");
    assert_eq!(strong(&profile, root), []);
    assert_eq!(edges(&profile, root, |weak, _| weak).len(), 2);
    assert!(flow(root).values.iter().all(|value| value.weak));
}

#[trace(name = "fill", flow)]
fn fill(buffer: &mut Vec<u64>, seed: u64) {
    buffer.clear();
    buffer.extend((0..64).map(|value| value * seed + 7));
}

#[trace(name = "inspect", flow)]
fn inspect(buffer: &[u64]) -> u64 {
    buffer.iter().sum()
}

#[trace(root, name = "in_place")]
fn in_place() {
    let mut buffer = Vec::with_capacity(64);
    fill(&mut buffer, 3);
    inspect(&buffer);
    fill(&mut buffer, 5);
}

#[test]
fn writing_in_place_conflicts_with_earlier_reads() {
    in_place();
    let profile = common::export();
    let root = common::only_root(&profile, "in_place");
    let expected = [
        ("fill", "fill", ReadAfterWrite),
        ("fill", "fill", WriteAfterWrite),
        ("fill", "inspect", ReadAfterWrite),
        ("inspect", "fill", WriteAfterRead),
    ];
    assert_eq!(strong(&profile, root), expected);
}

#[trace(name = "halves", flow)]
fn halves(part: &mut [u64]) {
    part.iter_mut().for_each(|value| *value = *value * 31 + 9);
}

#[trace(root, name = "disjoint")]
fn disjoint() {
    let mut buffer = (0..64).collect::<Vec<u64>>();
    let (left, right) = buffer.split_at_mut(32);
    halves(left);
    halves(right);
}

#[test]
fn disjoint_parts_do_not_conflict() {
    disjoint();
    let profile = common::export();
    let root = common::only_root(&profile, "disjoint");
    assert_eq!(edges(&profile, root, |_, _| true), []);
    assert_eq!(flow(root).status, EvidenceStatus::Complete);
    // Nobody recorded where the buffer came from.
    let untraced = flow(root).accesses.iter().filter(|access| access.untraced);
    assert_eq!(untraced.count(), 2);
}

struct Opaque(#[allow(dead_code)] u32);

#[trace(name = "opaque", flow)]
fn opaque(_value: &Opaque) {}

#[trace(name = "chosen", flow(in = (value.len(), 7_u8)))]
fn chosen(value: &str, _other: &Opaque) -> u32 {
    value.len() as u32
}

#[trace(name = "undeclared")]
fn undeclared() {}

#[trace(root, name = "unidentified")]
fn unidentified() {
    let value = Opaque(1);
    opaque(&value);
    chosen("text", &value);
    undeclared();
}

#[test]
fn missing_identity_or_declaration_is_partial() {
    unidentified();
    let profile = common::export();
    let root = common::only_root(&profile, "unidentified");
    let complete = |name: &str| {
        let mut invocations = root.execution.invocations.iter();
        let found = invocations.find(|item| common::span_name(&profile, item.chain) == name);
        found.unwrap().flow_complete
    };
    assert_eq!(complete("opaque"), Some(false));
    assert_eq!(complete("chosen"), Some(true));
    assert_eq!(complete("undeclared"), None);
    assert_eq!(flow(root).status, EvidenceStatus::Partial);
    let address = &flow(root).values[flow(root).accesses[0].value as usize];
    assert_eq!(address.identity, ValueIdentity::Address);
}

struct Unit;

impl Unit {
    #[trace(name = "method", flow)]
    fn method(&self, mut values: Vec<u64>, _: &Opaque) -> impl Iterator<Item = u64> {
        values.push(0);
        values.into_iter()
    }
}

// The body may consume the reference that is fingerprinted again on return.
#[trace(name = "consume", flow)]
fn consume(values: &mut Vec<u64>) {
    for value in values {
        *value += 1;
    }
}

#[trace(name = "fails", flow)]
fn fails(values: &[u64]) -> Result<u64, String> {
    let first = values.first().ok_or("empty")?;
    Ok(*first)
}

#[trace(root, name = "shapes")]
fn shapes() {
    let mut values = Unit.method(source(5), &Opaque(2)).collect::<Vec<_>>();
    consume(&mut values);
    fails(&values).unwrap();
}

#[test]
fn unusual_signatures_expand() {
    shapes();
    let profile = common::export();
    let root = common::only_root(&profile, "shapes");
    let edges = strong(&profile, root);
    assert!(edges.contains(&("source", "method", ReadAfterWrite)));
    assert!(edges.contains(&("consume", "fails", ReadAfterWrite)));
    // `self` has no size and `_` is ignored: neither is data.
    let names = flow(root).accesses.iter().map(|access| &access.name);
    assert!(names.into_iter().all(|name| name != "self"));
}

#[trace(name = "fetch", flow)]
async fn fetch(seed: u64) -> Vec<u64> {
    tokio::task::yield_now().await;
    source(seed)
}

#[trace(name = "store", flow)]
async fn store(values: Vec<u64>, total: &mut Vec<u64>) {
    tokio::task::yield_now().await;
    total.extend(values);
}

#[trace(root, name = "tasks")]
async fn tasks() {
    let mut total = Vec::new();
    let values = fetch(11).await;
    store(values, &mut total).await;
}

#[test]
fn async_functions_record_on_the_first_and_last_poll() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .build()
        .unwrap()
        .block_on(async { tokio::spawn(tasks()).await.unwrap() });
    let profile = common::export();
    let root = common::only_root(&profile, "tasks");
    assert_eq!(strong(&profile, root), [("fetch", "store", ReadAfterWrite)]);
    assert_eq!(flow(root).status, EvidenceStatus::Complete);
    assert_eq!(root.execution.status, EvidenceStatus::Complete);
}

#[test]
fn nothing_is_recorded_outside_a_root() {
    #[trace(name = "alone", flow)]
    fn alone(value: &NeverHashed) -> usize {
        value.0
    }
    struct NeverHashed(usize);
    impl spanscope::memo::MemoKey for NeverHashed {
        type Key = usize;
        fn memo_key(&self) -> usize {
            panic!("fingerprinted without a root")
        }
    }
    assert_eq!(alone(&NeverHashed(3)), 3);
}

#[cfg(feature = "object-tracking")]
mod objects {
    use super::*;
    use spanscope::profile::AccessMode;
    use spanscope::{InstanceId, Tracked};

    #[derive(Tracked)]
    struct Account {
        #[tracked(id)]
        id: InstanceId,
        balance: u64,
    }

    #[derive(Tracked)]
    struct Bank {
        #[tracked(id)]
        id: InstanceId,
        accounts: Vec<Account>,
    }

    fn account(balance: u64) -> Account {
        let id = InstanceId::new();
        Account { id, balance }
    }

    #[trace(name = "deposit", flow)]
    fn deposit(account: &mut Account) {
        account.balance += 1;
    }

    #[trace(name = "withdraw", flow)]
    fn withdraw(account: &mut Account) {
        account.balance -= 1;
    }

    #[trace(name = "audit", flow)]
    fn audit(account: &Account) -> bool {
        account.balance > 0
    }

    #[trace(name = "report", flow)]
    fn report(account: &Account) -> bool {
        account.balance > 1
    }

    #[trace(name = "total", flow)]
    fn total(bank: &Bank) -> u64 {
        bank.accounts.iter().map(|account| account.balance).sum()
    }

    #[trace(root, name = "same_object")]
    fn same_object() {
        let mut one = account(5);
        deposit(&mut one);
        withdraw(&mut one);
        audit(&one);
        report(&one);
    }

    #[test]
    fn objects_carry_versions_and_order_writes() {
        same_object();
        let profile = common::export();
        let root = common::only_root(&profile, "same_object");
        let expected = [
            ("deposit", "withdraw", ReadAfterWrite),
            ("deposit", "withdraw", WriteAfterWrite),
            ("withdraw", "audit", ReadAfterWrite),
            ("withdraw", "report", ReadAfterWrite),
        ];
        assert_eq!(strong(&profile, root), expected);
        let accesses = &flow(root).accesses;
        let versions = accesses
            .iter()
            .filter(|access| access.name == "account")
            .map(|access| (access.mode, access.version))
            .collect::<Vec<_>>();
        let (read, write) = (AccessMode::Read, AccessMode::Write);
        assert_eq!(
            versions,
            [
                (read, Some(0)),
                (write, Some(1)),
                (read, Some(1)),
                (write, Some(2)),
                (read, Some(2)),
                (read, Some(2)),
            ]
        );
    }

    #[trace(root, name = "nested_objects")]
    fn nested_objects() {
        let id = InstanceId::new();
        let accounts = vec![account(1), account(2)];
        let mut bank = Bank { id, accounts };
        total(&bank);
        deposit(&mut bank.accounts[0]);
        audit(&bank.accounts[1]);
        total(&bank);
    }

    #[test]
    fn changing_a_nested_object_changes_its_owner() {
        nested_objects();
        let profile = common::export();
        let root = common::only_root(&profile, "nested_objects");
        let expected = [
            ("deposit", "total", ReadAfterWrite),
            ("total", "deposit", WriteAfterRead),
        ];
        assert_eq!(strong(&profile, root), expected);
        assert_eq!(flow(root).status, EvidenceStatus::Complete);
    }

    #[trace(root, name = "hidden_write")]
    fn hidden_write() {
        let mut one = account(5);
        deposit(&mut one);
        one.balance = 99;
        audit(&one);
    }

    #[test]
    fn an_undeclared_change_makes_the_reader_partial() {
        hidden_write();
        let profile = common::export();
        let root = common::only_root(&profile, "hidden_write");
        assert_eq!(flow(root).status, EvidenceStatus::Partial);
        let last = flow(root).accesses.iter().rfind(|a| a.name == "account");
        assert!(last.unwrap().untraced);
    }
}
