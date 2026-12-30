//! What a program declares about the innermost call: its size, its arguments and
//! result, the data it reads and writes, and the objects it changes.
//!
//! C cannot see any of this by itself. Every declared value is read at once, except
//! for tracked objects, which a function of the program describes again at the end.

use crate::{process, stack};
use spanscope::__private::{
    memo_fingerprint, probe_record, probe_unreadable, FlowCall, MemoProbe, SpanDescriptor,
    SpanGuard, TrackCall, NOWHERE,
};
use spanscope_core::dataflow::{Identity, Meter, Region};
use spanscope_core::objects::{InstanceKey, Track, TrackContext, TrackNode};
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::hash::Hasher;
use std::sync::Mutex;

/// Declared names are kept for the whole run; past this number they become one.
const MAX_NAMES: usize = 4096;

/// An open span and what was declared about it.
pub struct Frame {
    guard: SpanGuard,
    descriptor: &'static SpanDescriptor,
    declared: Option<Box<Declared>>,
}

#[derive(Default)]
struct Declared {
    arguments: Vec<u64>,
    check: bool,
    result: Vec<u64>,
    flow: Option<Flow>,
    tracked: Vec<Tracked>,
}

struct Flow {
    call: FlowCall,
    written: bool,
}

/// An object between `spanscope_track_begin` and `spanscope_track_end`.
struct Tracked {
    token: u64,
    call: TrackCall,
    object: Object,
}

/// How to look at an object of the program, now or later.
#[derive(Clone, Copy)]
struct Object {
    type_name: &'static str,
    describe: Describe,
    address: *const c_void,
}

/// `spanscope_describe` in the header.
type Describe = unsafe extern "C" fn(*const c_void, *mut State);

/// `spanscope_state` in the header: the fields of an object at one moment.
pub struct State {
    type_name: &'static str,
    address: usize,
    id: Option<u64>,
    fields: Vec<(&'static str, Vec<u8>)>,
}

impl Track for State {
    fn track(&self, ctx: &mut TrackContext) -> TrackNode {
        let mut object = TrackNode::object(self.type_name, ctx);
        object.instance(match self.id {
            Some(id) => InstanceKey::Domain(id.to_string()),
            None => InstanceKey::Address(self.address),
        });
        for (name, bytes) in &self.fields {
            object.opaque(name, bytes.as_slice());
        }
        object.finish()
    }
}

impl Frame {
    pub fn new(guard: SpanGuard, descriptor: &'static SpanDescriptor) -> Self {
        Self {
            guard,
            descriptor,
            declared: None,
        }
    }

    fn declared(&mut self) -> &mut Declared {
        self.declared.get_or_insert_with(Box::default)
    }

    /// Ends a call that was skipped. What it declared is dropped: its memory may
    /// be gone, so no object is described again.
    pub fn cancel(self) {
        self.guard.cancel();
    }

    /// Ends a call that returned.
    pub fn finish(self) {
        let Some(declared) = &self.declared else {
            return;
        };
        if declared.arguments.is_empty() && !declared.check {
            return;
        }
        let probe = probe(self.descriptor, declared.check);
        let arguments = memo_fingerprint(declared.arguments.as_slice());
        if !declared.check {
            probe_record(probe, &self.guard, arguments, None);
        } else if declared.result.is_empty() {
            // Left early, or the result was forgotten: nothing to compare.
            probe_unreadable(probe, &self.guard);
        } else {
            let result = memo_fingerprint(declared.result.as_slice());
            probe_record(probe, &self.guard, arguments, Some(result));
        }
    }
}

/// One probe for each function, created at its first use and never freed.
fn probe(descriptor: &'static SpanDescriptor, results: bool) -> &'static MemoProbe {
    static PROBES: Mutex<Option<HashMap<usize, &'static MemoProbe>>> = Mutex::new(None);
    let mut probes = PROBES.lock().unwrap_or_else(|error| error.into_inner());
    probes
        .get_or_insert_with(HashMap::new)
        .entry(std::ptr::from_ref(descriptor) as usize)
        .or_insert_with(|| Box::leak(Box::new(MemoProbe::new(descriptor, results))))
}

/// A name that the engine can keep.
///
/// # Safety
/// `name` must be null or point to a NUL-terminated string.
unsafe fn name(name: *const c_char) -> &'static str {
    static NAMES: Mutex<Option<HashMap<Vec<u8>, &'static str>>> = Mutex::new(None);
    if name.is_null() {
        return "unnamed";
    }
    // SAFETY: not null, and NUL-terminated by this function's contract.
    let name = unsafe { CStr::from_ptr(name) };
    let mut names = NAMES.lock().unwrap_or_else(|error| error.into_inner());
    let names = names.get_or_insert_with(HashMap::new);
    if let Some(known) = names.get(name.to_bytes()) {
        return known;
    }
    if names.len() >= MAX_NAMES {
        return "other";
    }
    let kept: &'static str = name.to_string_lossy().into_owned().leak();
    names.insert(name.to_bytes().to_vec(), kept);
    kept
}

/// The bytes at `data`, or `None` if there is nothing that can be read.
///
/// # Safety
/// `data` must be null or point to `len` initialized bytes that do not change
/// while the slice is in use.
pub unsafe fn bytes<'a>(data: *const c_void, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        Some(&[])
    } else if data.is_null() || isize::try_from(len).is_err() {
        None
    } else {
        // SAFETY: not null, not too long, and readable by this function's contract.
        Some(unsafe { std::slice::from_raw_parts(data.cast(), len) })
    }
}

/// See `spanscope.h`.
#[no_mangle]
pub extern "C" fn spanscope_size(size: u64) {
    if process::collecting() {
        stack::quietly(|| spanscope::__private::size(size));
    }
}

/// # Safety
/// As for [`bytes`].
unsafe fn declare_bytes(data: *const c_void, len: usize, add: impl FnOnce(&mut Declared, u64)) {
    stack::with_span(|frame| {
        // SAFETY: forwarded contract.
        if let Some(bytes) = unsafe { bytes(data, len) } {
            let fingerprint = memo_fingerprint(bytes);
            add(frame.declared(), fingerprint);
        }
    });
}

/// See `spanscope.h`.
///
/// # Safety
/// `data` must be null or point to `len` initialized bytes.
#[no_mangle]
pub unsafe extern "C" fn spanscope_probe_arg(data: *const c_void, len: usize) {
    // SAFETY: forwarded contract.
    unsafe { declare_bytes(data, len, |declared, value| declared.arguments.push(value)) };
}

/// See `spanscope.h`.
#[no_mangle]
pub extern "C" fn spanscope_probe_check() {
    stack::with_span(|frame| frame.declared().check = true);
}

/// See `spanscope.h`.
///
/// # Safety
/// `data` must be null or point to `len` initialized bytes.
#[no_mangle]
pub unsafe extern "C" fn spanscope_probe_return(data: *const c_void, len: usize) {
    // SAFETY: forwarded contract.
    unsafe { declare_bytes(data, len, |declared, value| declared.result.push(value)) };
}

/// `spanscope_data` in the header: one value that a function reads or writes.
#[repr(C)]
pub struct Data {
    name: *const c_char,
    data: *const c_void,
    len: usize,
    copy: i32,
}

/// What the engine needs to know about one value.
///
/// # Safety
/// The fields of `value` must satisfy the contracts of [`name`] and [`bytes`].
unsafe fn access(value: &Data) -> (&'static str, Identity, Region) {
    // SAFETY: forwarded contract.
    let (name, bytes) = unsafe { (name(value.name), bytes(value.data, value.len)) };
    let content = bytes.map(|bytes| {
        let mut meter = Meter::default();
        meter.write_usize(bytes.len());
        meter.write(bytes);
        meter.content()
    });
    let region = if value.copy != 0 || bytes.is_none_or(<[u8]>::is_empty) {
        NOWHERE
    } else {
        let start = value.data as usize;
        [(start, start + value.len), (0, 0)]
    };
    let identity = Identity {
        type_name: "bytes",
        tracked: false,
        objects: Vec::new(),
        content,
    };
    (name, identity, region)
}

/// Records the values of the entry or of the end of the innermost call.
///
/// # Safety
/// `values` must be null or point to `count` values that satisfy [`access`].
unsafe fn flow(values: *const Data, count: usize, exit: bool) {
    let values = if values.is_null() || count == 0 {
        &[]
    } else {
        // SAFETY: not null, and `count` values long by contract.
        unsafe { std::slice::from_raw_parts(values, count) }
    };
    stack::with_span(|frame| {
        let declared = frame.declared();
        if declared
            .flow
            .as_ref()
            .is_some_and(|flow| !exit || flow.written)
        {
            // Each list is declared once in a call.
            return;
        }
        let flow = declared.flow.get_or_insert_with(|| {
            let call = FlowCall::enter();
            if exit {
                // A function that only writes: nothing was read on entry.
                drop(call.phase(false));
            }
            Flow {
                call,
                written: false,
            }
        });
        flow.written = exit;
        let Some(mut phase) = flow.call.phase(exit) else {
            return;
        };
        for value in values {
            // SAFETY: forwarded contract.
            let (name, identity, region) = unsafe { access(value) };
            if exit {
                phase.write(name, identity, region);
            } else {
                phase.read(name, identity, region);
            }
        }
    });
}

/// See `spanscope.h`.
///
/// # Safety
/// `values` must be null or point to `count` values whose names are null or
/// NUL-terminated and whose data is null or `len` initialized bytes.
#[no_mangle]
pub unsafe extern "C" fn spanscope_reads(values: *const Data, count: usize) {
    // SAFETY: forwarded contract.
    unsafe { flow(values, count, false) };
}

/// See `spanscope.h`.
///
/// # Safety
/// As for [`spanscope_reads`].
#[no_mangle]
pub unsafe extern "C" fn spanscope_writes(values: *const Data, count: usize) {
    // SAFETY: forwarded contract.
    unsafe { flow(values, count, true) };
}

impl Object {
    /// Asks the program for the fields. The stack must not be borrowed meanwhile,
    /// and events that the function causes are ignored.
    ///
    /// # Safety
    /// The object must be alive, and `describe` must return normally.
    unsafe fn state(self) -> State {
        let mut state = State {
            type_name: self.type_name,
            address: self.address as usize,
            id: None,
            fields: Vec::new(),
        };
        // SAFETY: forwarded contract.
        unsafe { (self.describe)(self.address, &mut state) };
        state
    }
}

/// See `spanscope.h`.
///
/// # Safety
/// `type_name` must be null or NUL-terminated. `object` must stay alive until the
/// matching `spanscope_track_end`, and `describe` must be able to read it.
#[no_mangle]
pub unsafe extern "C" fn spanscope_track_begin(
    type_name: *const c_char,
    describe: Option<Describe>,
    object: *const c_void,
) -> u64 {
    let Some(describe) = describe else {
        return 0;
    };
    if object.is_null() || !process::collecting() {
        return 0;
    }
    // Only a call of this thread can track.
    let Some(descriptor) = stack::with_span(|frame| frame.descriptor) else {
        return 0;
    };
    stack::quietly(|| {
        let object = Object {
            // SAFETY: forwarded contract.
            type_name: unsafe { name(type_name) },
            describe,
            address: object,
        };
        // SAFETY: the program passes the object now.
        let before = spanscope::__private::observe(&unsafe { object.state() });
        let tracked = Tracked {
            token: stack::next_token(),
            call: TrackCall::enter(descriptor, &[], [before]),
            object,
        };
        let token = tracked.token;
        let mut tracked = Some(tracked);
        stack::find_span(|frame| {
            frame.declared().tracked.push(tracked.take()?);
            Some(token)
        })
        .unwrap_or(0)
    })
    .unwrap_or(0)
}

/// See `spanscope.h`.
///
/// # Safety
/// The object of `token` must still be alive.
#[no_mangle]
pub unsafe extern "C" fn spanscope_track_end(token: u64) {
    if token == 0 || !process::collecting() {
        return;
    }
    stack::quietly(|| {
        let tracked = stack::find_span(|frame| {
            let list = &mut frame.declared.as_mut()?.tracked;
            let at = list.iter().position(|tracked| tracked.token == token)?;
            Some(list.remove(at))
        });
        if let Some(tracked) = tracked {
            // SAFETY: the object is alive by contract.
            let after = spanscope::__private::observe(&unsafe { tracked.object.state() });
            tracked.call.exit([after]);
        }
    });
}

/// See `spanscope.h`.
///
/// # Safety
/// `state` must be null or the argument of a running describe function.
#[no_mangle]
pub unsafe extern "C" fn spanscope_state_id(state: *mut State, id: u64) {
    // SAFETY: null or borrowed by this call alone.
    if let Some(state) = unsafe { state.as_mut() } {
        state.id = Some(id);
    }
}

/// See `spanscope.h`.
///
/// # Safety
/// `state` must be null or the argument of a running describe function, `field`
/// null or NUL-terminated, and `data` null or `len` initialized bytes.
#[no_mangle]
pub unsafe extern "C" fn spanscope_state_field(
    state: *mut State,
    field: *const c_char,
    data: *const c_void,
    len: usize,
) {
    // SAFETY: null or borrowed by this call alone.
    let Some(state) = (unsafe { state.as_mut() }) else {
        return;
    };
    // SAFETY: forwarded contract.
    let (field, data) = unsafe { (name(field), bytes(data, len)) };
    if let Some(data) = data {
        state.fields.push((field, data.to_vec()));
    }
}
