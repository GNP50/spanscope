//! A cache for pure functions, keyed by bytes that the program chooses.
//!
//! The storage, the limits and the counters are those of `#[spanscope::memo]`.
//! A cache changes what the program does, so it also works when profiling is off.

use crate::{data, process, stack};
use spanscope::__memo::{self as memo, MemoFn, Spec};
use spanscope::memo::Cache as Store;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::atomic::{AtomicPtr, Ordering};

/// `spanscope_cache` in the header.
#[repr(C)]
pub struct Cache {
    name: *const c_char,
    value_size: usize,
    max_entries: usize,
    clear_on_full: c_int,
    state: AtomicPtr<Kept>,
}

/// What a cache holds, created at its first use and never freed.
pub struct Kept {
    function: MemoFn,
    store: Store<Vec<u8>, Vec<u8>>,
}

/// # Safety
/// The name of the cache must be null or NUL-terminated.
unsafe fn kept(cache: &'static Cache) -> &'static Kept {
    let known = cache.state.load(Ordering::Acquire);
    // SAFETY: the pointer is null or was leaked below.
    if let Some(known) = unsafe { known.as_ref() } {
        return known;
    }
    let name = if cache.name.is_null() {
        "unnamed".into()
    } else {
        // SAFETY: not null, and NUL-terminated by this function's contract.
        unsafe { CStr::from_ptr(cache.name) }.to_string_lossy()
    };
    let name: &'static str = name.into_owned().leak();
    let created: &'static mut Kept = Box::leak(Box::new(Kept {
        function: MemoFn::new(Spec {
            name,
            attribute: format!("memo.{name}").leak(),
            max_entries: (cache.max_entries > 0).then_some(cache.max_entries),
            max_bytes: None,
            clear_on_full: cache.clear_on_full != 0,
            toggle: None,
            verify: None,
        }),
        store: Store::new(),
    }));
    match cache.state.compare_exchange(
        std::ptr::null_mut(),
        created,
        Ordering::AcqRel,
        Ordering::Acquire,
    ) {
        Ok(_) => created,
        // SAFETY: another thread stored its own leaked state first.
        Err(winner) => unsafe { &*winner },
    }
}

/// Runs `f` on the cache and the key, unless they cannot be used.
///
/// # Safety
/// As for [`spanscope_cache_get`].
unsafe fn with<R>(
    cache: *mut Cache,
    key: *const c_void,
    key_len: usize,
    f: impl FnOnce(&'static Kept, usize, Vec<u8>) -> R,
) -> Option<R> {
    // SAFETY: null or valid for the whole program by contract; only `state` is
    // ever modified, and it is atomic.
    let cache = unsafe { cache.as_ref::<'static>() }?;
    // Starts collection, which registers what a forked child needs to know.
    process::collecting();
    if process::forked() {
        // A lock may be held by a thread that the child does not have.
        return None;
    }
    // SAFETY: forwarded contract.
    let key = unsafe { data::bytes(key, key_len) }?.to_vec();
    // SAFETY: forwarded contract.
    stack::quietly(|| f(unsafe { kept(cache) }, cache.value_size, key))
}

/// See `spanscope.h`.
///
/// # Safety
/// `cache` must be null or have static storage duration and a name that is null or
/// NUL-terminated, `key` null or `key_len` initialized bytes, and `value` null or
/// writable for the value size of the cache.
#[no_mangle]
pub unsafe extern "C" fn spanscope_cache_get(
    cache: *mut Cache,
    key: *const c_void,
    key_len: usize,
    value: *mut c_void,
) -> c_int {
    if value.is_null() {
        return 0;
    }
    // SAFETY: forwarded contract.
    let found = unsafe {
        with(cache, key, key_len, |kept, size, key| {
            let store = memo::field(&kept.function, &kept.store);
            match memo::lookup(&kept.function, store, &key) {
                memo::Probe::Hit(found) if found.len() == size => Some(found),
                _ => None,
            }
        })
    };
    let Some(found) = found.flatten() else {
        return 0;
    };
    // SAFETY: `value` is writable for the value size, which `found` has, and the
    // copy was made by this call, so they do not overlap.
    unsafe { std::ptr::copy_nonoverlapping(found.as_ptr(), value.cast(), found.len()) };
    1
}

/// See `spanscope.h`.
///
/// # Safety
/// As for [`spanscope_cache_get`], with `value` readable for the value size.
#[no_mangle]
pub unsafe extern "C" fn spanscope_cache_put(
    cache: *mut Cache,
    key: *const c_void,
    key_len: usize,
    value: *const c_void,
) {
    // SAFETY: forwarded contract.
    unsafe {
        with(cache, key, key_len, |kept, size, key| {
            let Some(value) = data::bytes(value, size) else {
                return;
            };
            let store = memo::field(&kept.function, &kept.store);
            memo::finish(
                &kept.function,
                store,
                key,
                memo::Probe::Miss,
                value.to_vec(),
                |_| true,
                |_, _| true,
                |key, value| key.len() + value.len(),
            );
        })
    };
}
