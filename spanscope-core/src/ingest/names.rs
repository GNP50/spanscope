//! Names that a program registers while it runs.
//!
//! The engine keeps names as `&'static str`, which costs nothing on the hot path. A
//! registered name is therefore never freed; both their number and their size have a
//! limit, past which registration fails and the caller counts the loss.

use crate::runtime::{lock, SpanDescriptor};
use std::collections::HashMap;
use std::sync::{Mutex, RwLock};

const MAX_NAMES: usize = 1 << 17;
const MAX_NAME_BYTES: usize = 32 << 20;
/// Longer names are cut.
const MAX_LENGTH: usize = 1 << 12;
const MAX_SITES: usize = 1 << 17;

#[derive(Default)]
struct Names {
    ids: HashMap<&'static str, u32>,
    bytes: usize,
}

static NAMES: Mutex<Option<Names>> = Mutex::new(None);
static BY_ID: RwLock<Vec<&'static str>> = RwLock::new(Vec::new());
static SITES: RwLock<Vec<&'static SpanDescriptor>> = RwLock::new(Vec::new());

fn cut(text: &str) -> &str {
    let mut end = text.len().min(MAX_LENGTH);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Registers a name once and returns its number.
pub fn intern(text: &str) -> Option<u32> {
    let text = cut(text);
    let mut names = lock(&NAMES);
    let names = names.get_or_insert_with(Names::default);
    if let Some(id) = names.ids.get(text) {
        return Some(*id);
    }
    if names.ids.len() >= MAX_NAMES || names.bytes + text.len() > MAX_NAME_BYTES {
        return None;
    }
    let id = u32::try_from(names.ids.len()).ok()?;
    names.bytes += text.len();
    let text: &'static str = Box::leak(text.into());
    names.ids.insert(text, id);
    let mut by_id = BY_ID.write().unwrap_or_else(|error| error.into_inner());
    by_id.push(text);
    Some(id)
}

/// The name behind a number.
pub fn name(id: u32) -> Option<&'static str> {
    let by_id = BY_ID.read().unwrap_or_else(|error| error.into_inner());
    by_id.get(id as usize).copied()
}

/// The registered copy of a name.
pub fn keep(text: &str) -> Option<&'static str> {
    name(intern(text)?)
}

/// Registers a place in the code and returns its number.
pub fn site(label: &str, file: &str, line: u32, tags: &[String]) -> Option<u32> {
    let (label, file) = (keep(label)?, keep(file)?);
    let tags = tags
        .iter()
        .map(|tag| keep(tag))
        .collect::<Option<Vec<_>>>()?;
    let mut sites = SITES.write().unwrap_or_else(|error| error.into_inner());
    if sites.len() >= MAX_SITES {
        return None;
    }
    let id = u32::try_from(sites.len()).ok()?;
    let descriptor = SpanDescriptor::new(label, file, line, Box::leak(tags.into_boxed_slice()));
    sites.push(Box::leak(Box::new(descriptor)));
    Some(id)
}

/// Copies the places registered since `known` was filled.
pub(super) fn update_sites(known: &mut Vec<&'static SpanDescriptor>) {
    let sites = SITES.read().unwrap_or_else(|error| error.into_inner());
    known.extend_from_slice(&sites[known.len()..]);
}
