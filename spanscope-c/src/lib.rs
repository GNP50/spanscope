//! C interface of the spanscope profiler.
//!
//! C programs use `include/spanscope.h`, which documents every function. This
//! library also provides the hooks that GCC and Clang call from code compiled
//! with `-finstrument-functions`, so such a program needs no source changes.

mod cache;
mod data;
mod functions;
mod process;
mod stack;

use spanscope::__private as engine;
use spanscope::context::Propagation;
use stack::{Kind, Owner};
use std::cell::RefCell;
use std::ffi::{c_char, c_double, c_int, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicPtr, Ordering};

pub use cache::{spanscope_cache_get, spanscope_cache_put, Cache};
pub use data::{
    spanscope_probe_arg, spanscope_probe_check, spanscope_probe_return, spanscope_reads,
    spanscope_size, spanscope_state_field, spanscope_state_id, spanscope_track_begin,
    spanscope_track_end, spanscope_writes, Data, State,
};
pub use functions::{__cyg_profile_func_enter, __cyg_profile_func_exit};

/// `spanscope_site` in the header.
#[repr(C)]
pub struct Site {
    name: *const c_char,
    file: *const c_char,
    line: u32,
    root: u32,
    descriptor: AtomicPtr<engine::SpanDescriptor>,
}

/// `spanscope_context` in the header.
pub struct Context(Propagation);

thread_local! {
    static LAST_ERROR: RefCell<CString> = RefCell::new(CString::default());
}

/// Copies a C string, replacing invalid UTF-8.
///
/// # Safety
/// `text` must be null or point to a NUL-terminated string.
unsafe fn text(text: *const c_char) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: not null, and NUL-terminated by this function's contract.
    let text = unsafe { CStr::from_ptr(text) };
    Some(text.to_string_lossy().into_owned())
}

/// Runs a fallible operation and stores its error for `spanscope_last_error`.
fn report(operation: impl FnOnce() -> Result<(), String>) -> c_int {
    let result = catch_unwind(AssertUnwindSafe(operation))
        .unwrap_or_else(|_| Err("internal error in spanscope".into()));
    let status = if result.is_ok() { 0 } else { -1 };
    let message = result.err().unwrap_or_default().replace('\0', " ");
    let _ = LAST_ERROR.try_with(|last| {
        *last.borrow_mut() = CString::new(message).unwrap_or_default();
    });
    status
}

/// See `spanscope.h`.
///
/// # Safety
/// `output` must be null or point to a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn spanscope_init(output: *const c_char) -> c_int {
    // SAFETY: forwarded contract.
    let output = unsafe { text(output) };
    report(|| process::init(output))
}

/// See `spanscope.h`.
#[no_mangle]
pub extern "C" fn spanscope_flush() -> c_int {
    report(|| {
        if !process::collecting() {
            return Err("collection is off in this process".into());
        }
        spanscope::export::flush()
            .map(drop)
            .map_err(|error| error.to_string())
    })
}

/// See `spanscope.h`.
#[no_mangle]
pub extern "C" fn spanscope_last_error() -> *const c_char {
    LAST_ERROR
        .try_with(|last| last.borrow().as_ptr())
        .unwrap_or(c"".as_ptr())
}

/// The descriptor of a site, created at its first use and never freed.
///
/// # Safety
/// The site's strings must be null or NUL-terminated.
unsafe fn descriptor(site: &'static Site) -> &'static engine::SpanDescriptor {
    let known = site.descriptor.load(Ordering::Acquire);
    // SAFETY: the pointer is null or was leaked below.
    if let Some(known) = unsafe { known.as_ref() } {
        return known;
    }
    // SAFETY: forwarded contract.
    let (name, file) = unsafe { (text(site.name), text(site.file)) };
    let name: &'static str = name.unwrap_or_else(|| "unnamed".into()).leak();
    let file: &'static str = file.unwrap_or_default().leak();
    let created: &'static mut _ = Box::leak(Box::new(engine::SpanDescriptor::new(
        name,
        file,
        site.line,
        &[],
    )));
    match site.descriptor.compare_exchange(
        std::ptr::null_mut(),
        created,
        Ordering::AcqRel,
        Ordering::Acquire,
    ) {
        Ok(_) => created,
        // SAFETY: another thread stored its own leaked descriptor first.
        Err(winner) => unsafe { &*winner },
    }
}

/// See `spanscope.h`.
///
/// # Safety
/// `site` must be null or point to a site with static storage duration whose
/// strings are null or NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn spanscope_enter(site: *mut Site) -> u64 {
    // SAFETY: null or valid for the whole program by contract; only `descriptor`
    // is ever modified, and it is atomic.
    let Some(site) = (unsafe { site.as_ref::<'static>() }) else {
        return 0;
    };
    if !process::collecting() {
        return 0;
    }
    let token = stack::next_token();
    let opened = stack::open(Owner::Token(token), |_| {
        // SAFETY: forwarded contract.
        let descriptor = unsafe { descriptor(site) };
        let guard = engine::enter(descriptor, site.root != 0);
        Kind::Span(data::Frame::new(guard, descriptor))
    });
    if opened {
        token
    } else {
        0
    }
}

/// See `spanscope.h`.
#[no_mangle]
pub extern "C" fn spanscope_exit(token: u64) {
    if token != 0 {
        stack::close(Owner::Token(token));
    }
}

/// See `spanscope.h`.
///
/// # Safety
/// `name` must be null or point to a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn spanscope_metric(name: *const c_char, value: c_double) {
    // SAFETY: forwarded contract.
    if let (true, Some(name)) = (process::collecting(), unsafe { text(name) }) {
        stack::quietly(|| engine::metric(&name, value));
    }
}

/// See `spanscope.h`.
///
/// # Safety
/// `name` and `value` must be null or point to NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn spanscope_attribute(name: *const c_char, value: *const c_char) {
    if !process::collecting() {
        return;
    }
    // SAFETY: forwarded contract.
    if let (Some(name), Some(value)) = unsafe { (text(name), text(value)) } {
        stack::quietly(|| engine::attribute(&name, value));
    }
}

/// See `spanscope.h`.
///
/// # Safety
/// `value` must be null or point to a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn spanscope_outcome(value: *const c_char) {
    // SAFETY: forwarded contract.
    if let (true, Some(value)) = (process::collecting(), unsafe { text(value) }) {
        stack::quietly(|| engine::outcome(value));
    }
}

/// See `spanscope.h`.
#[no_mangle]
pub extern "C" fn spanscope_context_capture() -> *mut Context {
    if !process::collecting() {
        return std::ptr::null_mut();
    }
    stack::quietly(|| Box::into_raw(Box::new(Context(spanscope::context::propagate()))))
        .unwrap_or(std::ptr::null_mut())
}

/// See `spanscope.h`.
///
/// # Safety
/// `context` must be null or a captured context that was not released.
#[no_mangle]
pub unsafe extern "C" fn spanscope_context_attach(context: *const Context) -> u64 {
    // SAFETY: null or live by contract.
    let Some(context) = (unsafe { context.as_ref() }) else {
        return 0;
    };
    if !process::collecting() {
        return 0;
    }
    let token = stack::next_token();
    if stack::open(Owner::Token(token), |_| Kind::Attached(context.0.attach())) {
        token
    } else {
        0
    }
}

/// See `spanscope.h`.
///
/// # Safety
/// `context` must be null or a captured context that was not released.
#[no_mangle]
pub unsafe extern "C" fn spanscope_context_release(context: *mut Context) {
    // After a fork the engine's locks may be held by threads that no longer exist.
    if !context.is_null() && process::collecting() {
        stack::quietly(|| {
            // SAFETY: created by `Box::into_raw` and released once, by contract.
            drop(unsafe { Box::from_raw(context) });
        });
    }
}

/// See `spanscope.h`.
///
/// # Safety
/// `context` must be null or a captured context that was not released.
#[no_mangle]
pub unsafe extern "C" fn spanscope_context_join(context: *const Context) {
    // SAFETY: null or live by contract.
    if let (Some(context), true) = (unsafe { context.as_ref() }, process::collecting()) {
        stack::quietly(|| context.0.join_point());
    }
}

/// Lets the conformance program say how long its calls take.
#[cfg(spanscope_fake_clock)]
#[no_mangle]
pub extern "C" fn spanscope_clock_advance(nanoseconds: u64) {
    spanscope::clock::advance(nanoseconds);
}
