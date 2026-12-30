//! What a declared argument or result is: an object, a fingerprint, or a place.

use crate::memo::MemoKey;
use spanscope_core::dataflow::{Content, Meter};
pub use spanscope_core::dataflow::{Identity, Region, NOWHERE};
#[cfg(feature = "object-tracking")]
use spanscope_core::dataflow::{Object, MIN_VARIETY};
use std::collections::VecDeque;
use std::hash::Hash;

fn type_name<T: ?Sized>() -> &'static str {
    std::any::type_name::<T>()
        .trim_start_matches("&mut ")
        .trim_start_matches('&')
}

fn fingerprint<T: MemoKey + ?Sized>(value: &T) -> Content {
    let mut meter = Meter::default();
    value.memo_key().hash(&mut meter);
    meter.content()
}

/// Selects the best identity through method resolution on references to it.
pub struct Identify<'a, T: ?Sized>(pub &'a T);

/// Levels of [`Identify`], best first: tracked with content, tracked, content.
pub mod levels {
    use super::{fingerprint, type_name, Content, Identify, Identity};
    use super::{Buffer, Place, Region, NOWHERE};
    use crate::memo::MemoKey;

    /// Identity of a tracked type that also has a content key.
    #[cfg(feature = "object-tracking")]
    pub trait TrackedContent {
        /// Identifies the value now.
        fn __spanscope_identify(&self) -> Identity;
    }

    #[cfg(feature = "object-tracking")]
    impl<T: crate::objects::Track + MemoKey + ?Sized> TrackedContent for &&&Identify<'_, T> {
        fn __spanscope_identify(&self) -> Identity {
            let mut identity = super::observe(self.0);
            if !identity.tracked {
                identity.content = Some(fingerprint(self.0));
            }
            identity
        }
    }

    /// Identity of a tracked type.
    #[cfg(feature = "object-tracking")]
    pub trait TrackedOnly {
        /// Identifies the value now.
        fn __spanscope_identify(&self) -> Identity;
    }

    #[cfg(feature = "object-tracking")]
    impl<T: crate::objects::Track + ?Sized> TrackedOnly for &&Identify<'_, T> {
        fn __spanscope_identify(&self) -> Identity {
            super::observe(self.0)
        }
    }

    /// Identity of a type with a content key.
    pub trait ContentOnly {
        /// Identifies the value now.
        fn __spanscope_identify(&self) -> Identity;
    }

    impl<T: MemoKey + ?Sized> ContentOnly for &Identify<'_, T> {
        fn __spanscope_identify(&self) -> Identity {
            Identity {
                type_name: type_name::<T>(),
                tracked: false,
                objects: Vec::new(),
                content: Some(fingerprint(self.0)),
            }
        }
    }

    /// Fallback for types without any identity.
    pub trait Opaque {
        /// Identifies the value now.
        fn __spanscope_identify(&self) -> Identity;
    }

    impl<T: ?Sized> Opaque for Identify<'_, T> {
        fn __spanscope_identify(&self) -> Identity {
            Identity {
                type_name: type_name::<T>(),
                tracked: false,
                objects: Vec::new(),
                // A value without size holds no data, whatever its type.
                content: (size_of_val(self.0) == 0).then_some(Content {
                    hash: 0,
                    bytes: 0,
                    uniform: true,
                }),
            }
        }
    }

    /// Memory of a reference to a collection.
    pub trait BufferReference {
        /// Memory behind the value, if it is a reference.
        fn __spanscope_reference(&self) -> Region;
        /// Memory of the place that the expression names.
        fn __spanscope_place(&self) -> Region;
    }

    /// Memory of any other reference.
    pub trait AnyReference {
        /// Memory behind the value, if it is a reference.
        fn __spanscope_reference(&self) -> Region;
        /// Memory of the place that the expression names.
        fn __spanscope_place(&self) -> Region;
    }

    macro_rules! references {
        ($($reference:ty),*) => {$(
            impl<T: Buffer> BufferReference for &&Place<'_, $reference> {
                fn __spanscope_reference(&self) -> Region {
                    [super::range(&**self.0), self.0.elements()]
                }
                fn __spanscope_place(&self) -> Region {
                    self.__spanscope_reference()
                }
            }
        )*};
    }
    references!(&T, &mut T);

    macro_rules! any_references {
        ($($reference:ty),*) => {$(
            impl<T: ?Sized> AnyReference for &Place<'_, $reference> {
                fn __spanscope_reference(&self) -> Region {
                    [super::range(&**self.0), (0, 0)]
                }
                fn __spanscope_place(&self) -> Region {
                    self.__spanscope_reference()
                }
            }
        )*};
    }
    any_references!(&T, &mut T);

    /// Memory of a value that is not a reference.
    pub trait Value {
        /// Memory behind the value, if it is a reference.
        fn __spanscope_reference(&self) -> Region;
        /// Memory of the place that the expression names.
        fn __spanscope_place(&self) -> Region;
    }

    impl<T: ?Sized> Value for Place<'_, T> {
        fn __spanscope_reference(&self) -> Region {
            NOWHERE
        }
        fn __spanscope_place(&self) -> Region {
            [super::range(self.0), (0, 0)]
        }
    }
}

/// Finds the memory of a reference, or of a place expression.
pub struct Place<'a, T: ?Sized>(pub &'a T);

fn range<T: ?Sized>(value: &T) -> (usize, usize) {
    let start = std::ptr::from_ref(value).cast::<()>() as usize;
    (start, start + size_of_val(value))
}

/// Collections whose elements live behind one pointer.
pub trait Buffer {
    /// Address range of the elements.
    fn elements(&self) -> (usize, usize);
}

impl<T> Buffer for Vec<T> {
    fn elements(&self) -> (usize, usize) {
        range(self.as_slice())
    }
}

impl Buffer for String {
    fn elements(&self) -> (usize, usize) {
        range(self.as_str())
    }
}

impl<T: ?Sized> Buffer for Box<T> {
    fn elements(&self) -> (usize, usize) {
        range(&**self)
    }
}

impl<T> Buffer for VecDeque<T> {
    fn elements(&self) -> (usize, usize) {
        // The two halves share one allocation, but not always contiguously.
        let (front, back) = self.as_slices();
        let (front, back) = (range(front), range(back));
        if back.0 == back.1 {
            front
        } else {
            (front.0.min(back.0), front.1.max(back.1))
        }
    }
}

/// Identity from a hash tree: every instance in it, or its content.
#[cfg(feature = "object-tracking")]
fn observe<T: crate::objects::Track + ?Sized>(value: &T) -> Identity {
    let summary = spanscope_core::objects::summarize(value);
    Identity {
        type_name: summary.type_name.unwrap_or_else(type_name::<T>),
        tracked: summary.tracked,
        content: (!summary.tracked).then_some(Content {
            hash: summary.hash,
            // A hash tree does not know sizes: count one byte for each leaf.
            bytes: summary.leaves,
            uniform: summary.truncated || summary.variety < MIN_VARIETY,
        }),
        objects: summary
            .instances
            .into_iter()
            .map(|(object, state)| Object {
                type_name: object.type_name,
                key: object.key.to_string(),
                state,
            })
            .collect(),
    }
}
