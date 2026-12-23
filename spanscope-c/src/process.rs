//! Process-wide start of collection.

use spanscope::config::ConfigBuilder;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

const NOT_STARTED: u8 = 0;
const ON: u8 = 1;
/// The settings were invalid, or this process is a forked child.
const OFF: u8 = 2;

static STATE: AtomicU8 = AtomicU8::new(NOT_STARTED);
static STARTING: Mutex<()> = Mutex::new(());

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
    let mut builder = ConfigBuilder::new();
    if let Some(output) = output {
        builder = builder.output(output);
    }
    let result = crate::functions::read_settings()
        .and_then(|()| builder.init().map_err(|error| error.to_string()));
    if result.is_ok() {
        turn_off_after_fork();
    }
    STATE.store(if result.is_ok() { ON } else { OFF }, Ordering::Release);
    result
}

#[cfg(unix)]
fn turn_off_after_fork() {
    extern "C" fn child() {
        STATE.store(OFF, Ordering::Release);
    }
    // SAFETY: the handler only stores to an atomic, which is allowed after a fork.
    unsafe { libc::pthread_atfork(None, None, Some(child)) };
}

#[cfg(not(unix))]
fn turn_off_after_fork() {}
