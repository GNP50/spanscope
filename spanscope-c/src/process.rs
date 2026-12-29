//! Process-wide start of collection.

use spanscope::config::ConfigBuilder;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;

const NOT_STARTED: u8 = 0;
const ON: u8 = 1;
/// The settings were invalid or ask for it, or this process is a forked child.
const OFF: u8 = 2;

static STATE: AtomicU8 = AtomicU8::new(NOT_STARTED);
static STARTING: Mutex<()> = Mutex::new(());
static FORKED: AtomicBool = AtomicBool::new(false);

/// Whether this process is a forked child, where no lock may be taken.
pub fn forked() -> bool {
    FORKED.load(Ordering::Acquire)
}

/// `SPANSCOPE_ENABLED=0` turns profiling off without a change to the program.
fn enabled() -> bool {
    let value = std::env::var("SPANSCOPE_ENABLED").unwrap_or_default();
    !matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "off"
    )
}

/// Without this, the profile would give advice for Rust.
fn declare() {
    spanscope_core::declare_runtime(spanscope_core::profile::Runtime {
        language: "c".into(),
        version: String::new(),
        package: env!("CARGO_PKG_NAME").into(),
        package_version: env!("CARGO_PKG_VERSION").into(),
        parallelism: Some(spanscope_core::profile::Parallelism::Threads),
    });
}

/// Whether events should be recorded; the first call starts collection.
pub fn collecting() -> bool {
    match STATE.load(Ordering::Acquire) {
        ON => true,
        NOT_STARTED => {
            // An event raised by the start itself, on this thread, is ignored.
            crate::stack::quietly(|| {
                if let Err(error) = start(None) {
                    eprintln!("spanscope: profiling is off: {error}");
                }
            });
            STATE.load(Ordering::Acquire) == ON
        }
        _ => false,
    }
}

/// Starts collection on request of the program.
pub fn init(output: Option<String>) -> Result<(), String> {
    crate::stack::quietly(|| start(output)).unwrap_or_else(|| Err("called too late".into()))
}

fn start(output: Option<String>) -> Result<(), String> {
    let _starting = STARTING.lock().unwrap_or_else(|error| error.into_inner());
    match STATE.load(Ordering::Acquire) {
        ON if output.is_none() => return Ok(()),
        ON => {
            return Err(
                "collection already started; call spanscope_init first or set SPANSCOPE_OUTPUT"
                    .into(),
            )
        }
        OFF => return Err("collection is off in this process".into()),
        _ => {}
    }
    // Forked children of a program that started here must know it too.
    turn_off_after_fork();
    if !enabled() {
        STATE.store(OFF, Ordering::Release);
        return Ok(());
    }
    declare();
    spanscope::__private::set_thread_namer(thread_name);
    let mut builder = ConfigBuilder::new();
    if let Some(output) = output {
        builder = builder.output(output);
    }
    let result = crate::functions::read_settings()
        .and_then(|()| builder.init().map_err(|error| error.to_string()));
    STATE.store(if result.is_ok() { ON } else { OFF }, Ordering::Release);
    result
}

/// The name of a thread for the report: `main`, or the name that the program
/// gave it. A new thread starts with the name of its creator, which says nothing.
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
fn thread_name() -> Option<String> {
    if is_main_thread() {
        return Some("main".into());
    }
    let mut name = [0 as std::ffi::c_char; 64];
    // SAFETY: the buffer is as long as the call is told, and is NUL-terminated
    // when it succeeds.
    let name = unsafe {
        if libc::pthread_getname_np(libc::pthread_self(), name.as_mut_ptr(), name.len()) != 0 {
            return None;
        }
        std::ffi::CStr::from_ptr(name.as_ptr())
    };
    let name = name.to_string_lossy().into_owned();
    (!name.is_empty() && Some(&name) != inherited_name().as_ref()).then_some(name)
}

#[cfg(target_os = "linux")]
fn is_main_thread() -> bool {
    // SAFETY: both only read numbers of the calling thread and process.
    unsafe { libc::syscall(libc::SYS_gettid) == libc::c_long::from(libc::getpid()) }
}

#[cfg(target_vendor = "apple")]
fn is_main_thread() -> bool {
    // SAFETY: reads a property of the calling thread.
    unsafe { libc::pthread_main_np() != 0 }
}

/// The name that Linux passes on to new threads.
#[cfg(target_os = "linux")]
fn inherited_name() -> Option<String> {
    let name = std::fs::read_to_string("/proc/self/comm").ok()?;
    Some(name.trim_end_matches('\n').to_owned())
}

#[cfg(target_vendor = "apple")]
fn inherited_name() -> Option<String> {
    None
}

#[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
fn thread_name() -> Option<String> {
    None
}

#[cfg(unix)]
fn turn_off_after_fork() {
    extern "C" fn child() {
        STATE.store(OFF, Ordering::Release);
        FORKED.store(true, Ordering::Release);
    }
    // SAFETY: the handler only stores to an atomic, which is allowed after a fork.
    unsafe { libc::pthread_atfork(None, None, Some(child)) };
}

#[cfg(not(unix))]
fn turn_off_after_fork() {}
