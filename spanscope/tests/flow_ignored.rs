//! Without `dataflow`, a declaration is checked but expands to nothing.
#![cfg(all(feature = "enabled", not(feature = "dataflow")))]

mod functions {
    #[spanscope::trace(name = "function")]
    pub fn plain(values: &mut Vec<u32>, extra: u32) -> usize {
        values.push(extra);
        values.len()
    }

    #[spanscope::trace(name = "function", flow(in = (extra), inout = (values), out = result))]
    pub fn declared(values: &mut Vec<u32>, extra: u32) -> usize {
        values.push(extra);
        values.len()
    }
}

#[test]
fn declarations_record_nothing() {
    let mut values = Vec::new();
    let _root = spanscope::span!("caller");
    assert_eq!(functions::plain(&mut values, 1), 1);
    assert_eq!(functions::declared(&mut values, 2), 2);
}
