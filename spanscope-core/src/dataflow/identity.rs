//! What a declared argument or result is: an object, a fingerprint, or a place.

use std::hash::Hasher;

/// Distinct byte values, or leaves of a hash tree, that make content telling.
/// Zeros, small integers, flags, and empty or uniform collections have fewer.
pub const MIN_VARIETY: usize = 4;

/// Content fingerprint with what is needed to judge accidental equality.
#[derive(Clone, Copy, Debug)]
pub struct Content {
    pub hash: u64,
    pub bytes: u64,
    /// Too uniform to be told from an equal value of another origin.
    pub uniform: bool,
}

/// One tracked instance and the hash of its state.
#[derive(Clone, Debug)]
pub struct Object {
    pub type_name: &'static str,
    pub key: String,
    pub state: u64,
}

/// Best identity that the type of a value supports.
#[derive(Clone, Debug)]
pub struct Identity {
    pub type_name: &'static str,
    /// The value itself is the first of `objects`.
    pub tracked: bool,
    pub objects: Vec<Object>,
    pub content: Option<Content>,
}

/// Memory behind a value: the value, and the elements it directly owns.
/// Each range is a start and an end address; equal ends mean nothing.
pub type Region = [(usize, usize); 2];

/// A value that is not in memory shared between calls.
pub const NOWHERE: Region = [(0, 0); 2];

/// `DefaultHasher` that also looks at how much, and how varied, the input is.
pub struct Meter {
    hasher: std::hash::DefaultHasher,
    bytes: u64,
    seen: [bool; 256],
    variety: usize,
}

impl Hasher for Meter {
    fn write(&mut self, bytes: &[u8]) {
        self.hasher.write(bytes);
        self.bytes += bytes.len() as u64;
        for byte in bytes {
            if self.variety >= MIN_VARIETY {
                break;
            }
            let seen = &mut self.seen[usize::from(*byte)];
            self.variety += usize::from(!*seen);
            *seen = true;
        }
    }

    fn finish(&self) -> u64 {
        self.hasher.finish()
    }
}

impl Default for Meter {
    fn default() -> Self {
        Self {
            hasher: std::hash::DefaultHasher::new(),
            bytes: 0,
            seen: [false; 256],
            variety: 0,
        }
    }
}

impl Meter {
    /// What was hashed so far.
    pub fn content(&self) -> Content {
        Content {
            hash: self.finish(),
            bytes: self.bytes,
            uniform: self.variety < MIN_VARIETY,
        }
    }
}
