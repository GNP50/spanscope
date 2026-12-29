//! Hooks for `-finstrument-functions`, and names for the addresses they report.

use crate::data::Frame;
use crate::stack::{self, Kind, Owner};
use spanscope::__private::{enter, SpanDescriptor, Symbol};
use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const CACHE_SIZE: usize = 1024;
const DEPTH_VARIABLE: &str = "SPANSCOPE_FUNCTION_DEPTH";

type Cached = Cell<(usize, Option<&'static SpanDescriptor>)>;

static MAX_DEPTH: AtomicUsize = AtomicUsize::new(usize::MAX);
static DESCRIPTORS: Mutex<Option<HashMap<usize, &'static SpanDescriptor>>> = Mutex::new(None);

thread_local! {
    static CACHE: [Cached; CACHE_SIZE] = const { [const { Cell::new((0, None)) }; CACHE_SIZE] };
}

/// Reads the settings that only concern instrumented functions.
pub fn read_settings() -> Result<(), String> {
    let Some(value) = std::env::var_os(DEPTH_VARIABLE) else {
        return Ok(());
    };
    match value.to_str().and_then(|value| value.parse().ok()) {
        Some(depth) if depth > 0 => {
            MAX_DEPTH.store(depth, Ordering::Relaxed);
            Ok(())
        }
        _ => Err(format!("{DEPTH_VARIABLE} must be a positive integer")),
    }
}

fn descriptor(function: usize) -> &'static SpanDescriptor {
    CACHE.with(|cache| {
        // Functions are usually aligned to 16 bytes.
        let slot = &cache[(function >> 4 ^ function >> 14) % CACHE_SIZE];
        if let (address, Some(descriptor)) = slot.get() {
            if address == function {
                return descriptor;
            }
        }
        let mut descriptors = DESCRIPTORS
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let descriptor: &'static SpanDescriptor = descriptors
            .get_or_insert_with(HashMap::new)
            .entry(function)
            .or_insert_with(|| Box::leak(Box::new(SpanDescriptor::for_address(function, resolve))));
        slot.set((function, Some(descriptor)));
        descriptor
    })
}

/// Called by compiled code when it enters a function. The outermost function of
/// a thread is a root, so that the report shows it as a run.
#[no_mangle]
pub extern "C" fn __cyg_profile_func_enter(function: *mut c_void, call_site: *mut c_void) {
    if !crate::process::collecting() {
        return;
    }
    let function = function as usize;
    stack::open(Owner::Function(function, call_site as usize), |depth| {
        if depth >= MAX_DEPTH.load(Ordering::Relaxed) {
            return Kind::Skipped;
        }
        let descriptor = descriptor(function);
        Kind::Span(Frame::new(enter(descriptor, depth == 0), descriptor))
    });
}

/// Called by compiled code when it leaves a function.
#[no_mangle]
pub extern "C" fn __cyg_profile_func_exit(function: *mut c_void, call_site: *mut c_void) {
    stack::close(Owner::Function(function as usize, call_site as usize));
}

/// Finds a function's name in debug information or the symbol table.
fn resolve(function: usize) -> Symbol {
    let mut name = None;
    let mut file = None;
    let mut line = 0;
    // The lookup is for return addresses and steps back by one byte. Inlined
    // functions come first and the function that contains the address last.
    backtrace::resolve((function + 1) as *mut c_void, |symbol| {
        if let Some(found) = symbol.name() {
            file = symbol.filename().map(relative);
            name = Some(c_name(format!("{found:#}"), function));
            line = symbol.lineno().unwrap_or(0);
        }
    });
    Symbol {
        name: name.unwrap_or_else(|| unnamed(function)).leak(),
        file: file.unwrap_or_default().leak(),
        line,
    }
}

/// The path below the working directory, so that profiles taken in different
/// checkouts can be compared.
fn relative(file: &Path) -> String {
    let directory = std::env::current_dir().unwrap_or_default();
    file.strip_prefix(&directory)
        .unwrap_or(file)
        .to_string_lossy()
        .into_owned()
}

/// What the dynamic loader knows about an address.
#[cfg(unix)]
fn loader_info(function: usize) -> Option<libc::Dl_info> {
    // SAFETY: an all-zero `Dl_info` is valid; `dladdr` accepts any address.
    unsafe {
        let mut info: libc::Dl_info = std::mem::zeroed();
        (libc::dladdr(function as *const c_void, &mut info) != 0).then_some(info)
    }
}

/// Removes the underscore that Apple's symbol tables put before every C name.
/// Debug information has the plain name, and the lookup does not tell which of
/// the two it used, so ask the loader, which always reports the plain one.
#[cfg(target_vendor = "apple")]
fn c_name(found: String, function: usize) -> String {
    let Some(plain) = found.strip_prefix('_') else {
        return found;
    };
    let same = loader_info(function).is_some_and(|info| {
        // SAFETY: a non-null name is NUL-terminated and owned by the loader.
        !info.dli_sname.is_null()
            && unsafe { std::ffi::CStr::from_ptr(info.dli_sname) }.to_bytes() == plain.as_bytes()
    });
    if same {
        plain.into()
    } else {
        found
    }
}

#[cfg(not(target_vendor = "apple"))]
fn c_name(found: String, _function: usize) -> String {
    found
}

/// `program+0x1234`, which does not change with the load address.
#[cfg(unix)]
fn unnamed(function: usize) -> String {
    match loader_info(function) {
        Some(info) if !info.dli_fname.is_null() => {
            // SAFETY: a non-null file name is NUL-terminated and owned by the loader.
            let file = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }.to_string_lossy();
            let module = file.rsplit('/').next().unwrap_or_default();
            format!("{module}+{:#x}", function - info.dli_fbase as usize)
        }
        _ => format!("{function:#x}"),
    }
}

#[cfg(not(unix))]
fn unnamed(function: usize) -> String {
    format!("{function:#x}")
}
