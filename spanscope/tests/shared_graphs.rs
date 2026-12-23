//! Tracking shared pointers visits each pointee once per hash tree.
#![cfg(feature = "object-tracking")]

use spanscope::{trace, Tracked};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// Every level refers to the next one twice, so paths double at each level.
#[derive(Tracked)]
struct Diamond {
    #[tracked(id)]
    level: u32,
    value: Cell<u32>,
    left: Option<Rc<Diamond>>,
    right: Option<Rc<Diamond>>,
}

#[trace(track(diamond))]
fn touch(diamond: &Diamond, level: u32) {
    let mut node = diamond;
    while node.level != level {
        node = node.right.as_deref().unwrap();
    }
    node.value.set(node.value.get() + 1);
}

#[derive(Tracked)]
struct Pair {
    #[tracked(id)]
    id: u32,
    first: Arc<str>,
    second: Arc<str>,
}

#[trace(track(pair))]
fn swap_second(pair: &mut Pair, value: &Arc<str>) {
    pair.second = Arc::clone(value);
}

#[test]
fn shared_pointees_are_hashed_once_and_still_diffed() {
    let mut top: Option<Rc<Diamond>> = None;
    for level in 0..60 {
        top = Some(Rc::new(Diamond {
            level,
            value: Cell::new(0),
            left: top.clone(),
            right: top,
        }));
    }
    let top = top.unwrap();
    // 2^60 paths: this only ends if shared nodes are not walked again.
    for level in [59, 40, 30] {
        touch(&top, level);
    }

    let (one, two): (Arc<str>, Arc<str>) = ("one".into(), "two".into());
    let mut pair = Pair {
        id: 7,
        first: Arc::clone(&one),
        second: Arc::clone(&one),
    };
    swap_second(&mut pair, &one);
    swap_second(&mut pair, &two);

    let objects = spanscope::collection::snapshot().objects;
    let instance = |key: &str| {
        objects
            .instances
            .iter()
            .find(|instance| instance.object.key.to_string() == key)
            .unwrap()
    };
    assert_eq!(instance("59").versions, 3);
    // The changed node is named even though the change was made through `right`.
    assert_eq!(instance("30").versions, 1);
    assert_eq!(instance("30").field_changes["value"], 1);
    assert_eq!(instance("40").versions, 2);
    assert_eq!(instance("7").versions, 1);
    assert_eq!(
        instance("7").field_changes.keys().collect::<Vec<_>>(),
        ["second"]
    );
}
