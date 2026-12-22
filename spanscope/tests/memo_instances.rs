//! One cache per instantiation of a generic `impl` or trait default method.
#![cfg(feature = "memo")]

use spanscope::memo;

struct Buf<const N: usize>;

impl<const N: usize> Buf<N> {
    #[memo(name = "buf.scaled")]
    fn scaled(x: u32) -> u32 {
        x * N as u32
    }
}

trait Shape {
    const SIDES: u32;

    #[memo]
    fn perimeter(length: u32) -> u32 {
        length * Self::SIDES
    }
}

struct Triangle;
struct Square<'a>(#[allow(dead_code)] &'a str);

impl Shape for Triangle {
    const SIDES: u32 = 3;
}

impl Shape for Square<'_> {
    const SIDES: u32 = 4;
}

struct Holder<T>(T);

impl<T: Clone + Send + Sync + 'static> Holder<T> {
    /// The cached value type differs between instantiations.
    #[memo(key = (index), name = "holder.wrap")]
    fn wrap(&self, index: u8) -> Vec<T> {
        vec![self.0.clone(); usize::from(index)]
    }
}

#[test]
fn const_generic_impls_do_not_share_results() {
    for _ in 0..2 {
        assert_eq!(Buf::<2>::scaled(10), 20);
        assert_eq!(Buf::<3>::scaled(10), 30);
        assert_eq!(Buf::<4>::scaled(10), 40);
    }
    let stats = memo::stats("buf.scaled").unwrap();
    assert_eq!((stats.misses, stats.hits, stats.entries), (3, 3, 3));
    assert_eq!(memo::clear("buf.scaled"), 3);
    assert_eq!(memo::stats("buf.scaled").unwrap().entries, 0);
    assert_eq!(Buf::<3>::scaled(10), 30);
}

#[test]
fn trait_default_methods_do_not_share_results() {
    for _ in 0..2 {
        assert_eq!(Triangle::perimeter(5), 15);
        assert_eq!(Square::perimeter(5), 20);
    }
}

#[test]
fn every_value_type_is_cached() {
    for _ in 0..2 {
        assert_eq!(Holder(1u8).wrap(2), [1, 1]);
        assert_eq!(Holder("a").wrap(2), ["a", "a"]);
    }
    let stats = memo::stats("holder.wrap").unwrap();
    assert_eq!((stats.misses, stats.hits, stats.bypasses), (2, 2, 0));
}
