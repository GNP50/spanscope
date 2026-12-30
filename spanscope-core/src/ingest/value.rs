//! The canonical encoding of values: equal values have equal bytes in every language.
//!
//! Lengths and counts are `u32`, least significant byte first. Values of different
//! types never have the same bytes, floats are compared by their bits, and sets and
//! maps have one order.

use super::wire::tag;
use std::hash::Hasher;

/// Deeper values are rejected: they would exhaust the stack of the thread.
const MAX_DEPTH: usize = 64;
/// Smallest encoding of a list item or of a field, to bound a count before reading.
const MIN_ITEM: usize = 1;

/// A decoded value that borrows from its encoding.
#[derive(Clone, Debug, PartialEq)]
pub enum Value<'a> {
    Null,
    Bool(bool),
    Integer(&'a [u8]),
    Float(u64),
    Text(&'a str),
    Bytes(&'a [u8]),
    List(Vec<Value<'a>>),
    /// A fixed number of values.
    Tuple(Vec<Value<'a>>),
    /// Each item with its encoding.
    Set(Vec<&'a [u8]>),
    /// The encoding of each key, and its value.
    Map(Vec<(&'a [u8], Value<'a>)>),
    Object {
        type_name: &'a str,
        key: Box<Value<'a>>,
        fields: Vec<(&'a str, Value<'a>)>,
    },
    Buffer {
        type_name: &'a str,
        bytes: &'a [u8],
    },
    Address(u64),
    Unobservable,
}

struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.rest.split_at_checked(count)?;
        self.rest = rest;
        Some(taken)
    }

    fn length(&mut self) -> Option<usize> {
        let bytes = self.take(4)?;
        usize::try_from(u32::from_le_bytes(bytes.try_into().ok()?)).ok()
    }

    /// A number of items that the rest could hold.
    fn count(&mut self) -> Option<usize> {
        self.length()
            .filter(|count| *count <= self.rest.len() / MIN_ITEM)
    }

    fn eight(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn data(&mut self) -> Option<&'a [u8]> {
        let length = self.length()?;
        self.take(length)
    }

    fn text(&mut self) -> Option<&'a str> {
        std::str::from_utf8(self.data()?).ok()
    }

    /// One value together with its encoding.
    fn encoded(&mut self, depth: usize) -> Option<(&'a [u8], Value<'a>)> {
        let before = self.rest;
        let value = self.value(depth)?;
        Some((&before[..before.len() - self.rest.len()], value))
    }

    fn values(&mut self, depth: usize) -> Option<Vec<Value<'a>>> {
        let mut items = Vec::new();
        for _ in 0..self.count()? {
            items.push(self.value(depth + 1)?);
        }
        Some(items)
    }

    fn value(&mut self, depth: usize) -> Option<Value<'a>> {
        if depth > MAX_DEPTH {
            return None;
        }
        Some(match self.take(1)?[0] {
            tag::NULL => Value::Null,
            tag::FALSE => Value::Bool(false),
            tag::TRUE => Value::Bool(true),
            tag::INTEGER => Value::Integer(self.data()?),
            tag::FLOAT => Value::Float(self.eight()?),
            tag::TEXT => Value::Text(self.text()?),
            tag::BYTES => Value::Bytes(self.data()?),
            tag::LIST => Value::List(self.values(depth)?),
            tag::TUPLE => Value::Tuple(self.values(depth)?),
            tag::SET => {
                let mut items = Vec::new();
                for _ in 0..self.count()? {
                    items.push(self.encoded(depth + 1)?.0);
                }
                Value::Set(items)
            }
            tag::MAP => {
                let mut entries = Vec::new();
                for _ in 0..self.count()? {
                    let (key, _) = self.encoded(depth + 1)?;
                    entries.push((key, self.value(depth + 1)?));
                }
                Value::Map(entries)
            }
            tag::OBJECT => {
                let type_name = self.text()?;
                let key = Box::new(self.value(depth + 1)?);
                let mut fields = Vec::new();
                for _ in 0..self.count()? {
                    fields.push((self.text()?, self.value(depth + 1)?));
                }
                Value::Object {
                    type_name,
                    key,
                    fields,
                }
            }
            tag::BUFFER => Value::Buffer {
                type_name: self.text()?,
                bytes: self.data()?,
            },
            tag::ADDRESS => Value::Address(self.eight()?),
            tag::UNOBSERVABLE => Value::Unobservable,
            _ => return None,
        })
    }
}

impl<'a> Value<'a> {
    /// Reads exactly one value. `None` when the encoding is malformed.
    pub fn decode(bytes: &'a [u8]) -> Option<Self> {
        let mut reader = Reader { rest: bytes };
        let value = reader.value(0)?;
        reader.rest.is_empty().then_some(value)
    }

    /// An integer that fits, sign-extended.
    pub fn as_integer(&self) -> Option<i64> {
        let Value::Integer(bytes) = self else {
            return None;
        };
        let negative = bytes.last().is_some_and(|byte| byte & 0x80 != 0);
        let mut wide = [if negative { 0xff } else { 0 }; 8];
        wide.get_mut(..bytes.len())?.copy_from_slice(bytes);
        Some(i64::from_le_bytes(wide))
    }

    /// Whether some part could not be read.
    pub fn is_unobservable(&self) -> bool {
        match self {
            Value::Unobservable => true,
            Value::List(items) | Value::Tuple(items) => items.iter().any(Value::is_unobservable),
            Value::Map(entries) => entries.iter().any(|(_, value)| value.is_unobservable()),
            Value::Object { fields, .. } => fields.iter().any(|(_, value)| value.is_unobservable()),
            _ => false,
        }
    }

    /// Text that identifies an object.
    pub fn as_key(&self) -> Option<String> {
        match self {
            Value::Text(text) => Some((*text).to_owned()),
            Value::Integer(_) => self.as_integer().map(|value| value.to_string()),
            Value::Bytes(bytes) => Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect()),
            _ => None,
        }
    }

    /// Feeds the data of the value as the `Hash` of the same Rust value would, so that
    /// a datum looks as telling in every language: numbers take eight bytes, and only
    /// what can grow has a length.
    pub fn data(&self, sink: &mut impl Hasher) {
        let length = |sink: &mut _, length: usize| {
            Hasher::write(sink, &(length as u64).to_le_bytes());
        };
        match self {
            Value::Null | Value::Unobservable | Value::Address(_) => {}
            Value::Bool(value) => sink.write(&[u8::from(*value)]),
            Value::Integer(bytes) => match self.as_integer() {
                Some(value) => sink.write(&value.to_le_bytes()),
                None => sink.write(bytes),
            },
            Value::Float(bits) => sink.write(&bits.to_le_bytes()),
            Value::Text(text) => {
                sink.write(text.as_bytes());
                sink.write(&[0xff]);
            }
            Value::Bytes(bytes) | Value::Buffer { bytes, .. } => {
                length(sink, bytes.len());
                sink.write(bytes);
            }
            Value::List(items) => {
                length(sink, items.len());
                items.iter().for_each(|item| item.data(sink));
            }
            Value::Tuple(items) => items.iter().for_each(|item| item.data(sink)),
            Value::Set(items) => {
                length(sink, items.len());
                for item in items {
                    if let Some(item) = Value::decode(item) {
                        item.data(sink);
                    }
                }
            }
            Value::Map(entries) => {
                length(sink, entries.len());
                for (key, value) in entries {
                    if let Some(key) = Value::decode(key) {
                        key.data(sink);
                    }
                    value.data(sink);
                }
            }
            Value::Object { fields, .. } => fields.iter().for_each(|(_, value)| value.data(sink)),
        }
    }
}

/// 64-bit fingerprint of an encoding, the same in every run.
pub fn fingerprint(encoded: &[u8]) -> u64 {
    // Fixed keys: `DefaultHasher::new` never draws random ones.
    let mut hasher = std::hash::DefaultHasher::new();
    hasher.write(encoded);
    hasher.finish()
}
