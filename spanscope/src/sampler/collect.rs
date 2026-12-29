//! Interrupts running threads and copies their call stacks.
//!
//! A background thread asks the kernel which threads are running and sends each of
//! them `SIGPROF`. The handler follows the chain of frame pointers and stores the
//! return addresses in a preallocated slot; names are looked up only at export.
#![allow(unsafe_code)]

use super::{Sampling, Stack};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub(crate) const SUPPORTED: bool = true;

const DEPTH: usize = 96;
const SLOTS: usize = 256;
/// Different stacks kept; samples of further ones count as lost.
const MAX_STACKS: usize = 100_000;
const MAX_THREADS: usize = 128;
/// Frames farther from the interrupted one than this are not on its stack.
const MAX_STACK_BYTES: usize = 64 << 20;
/// No open span on the thread.
const OUTSIDE: u32 = u32::MAX;

const FREE: u32 = 0;
const WRITING: u32 = 1;
const READY: u32 = 2;

struct Slot {
    state: AtomicU32,
    chain: AtomicU32,
    length: AtomicUsize,
    frames: [AtomicUsize; DEPTH],
}

static RING: [Slot; SLOTS] = [const {
    Slot {
        state: AtomicU32::new(FREE),
        chain: AtomicU32::new(OUTSIDE),
        length: AtomicUsize::new(0),
        frames: [const { AtomicUsize::new(0) }; DEPTH],
    }
}; SLOTS];
static NEXT: AtomicUsize = AtomicUsize::new(0);
static LOST: AtomicU64 = AtomicU64::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);
static RATE: AtomicU32 = AtomicU32::new(0);
static STACKS: Mutex<Option<HashMap<Stack, u64>>> = Mutex::new(None);

thread_local! {
    static CHAIN: Cell<u32> = const { Cell::new(OUTSIDE) };
    static PAUSED: Cell<bool> = const { Cell::new(false) };
}

/// Tells later samples of this thread which chain is open.
pub(crate) fn set_chain(chain: Option<u32>) {
    CHAIN.with(|current| current.set(chain.unwrap_or(OUTSIDE)));
}

/// What a sample of this thread would carry now; `None` while it is not sampled.
#[cfg(test)]
pub(crate) fn sampled_chain() -> Option<Option<u32>> {
    let chain = CHAIN.with(Cell::get);
    (!PAUSED.with(Cell::get)).then_some((chain != OUTSIDE).then_some(chain))
}

/// Keeps the profiler's own export out of the samples.
pub(crate) struct Pause {
    previous: bool,
}

impl Pause {
    pub(crate) fn new() -> Self {
        Self {
            previous: PAUSED.with(|paused| paused.replace(true)),
        }
    }
}

impl Drop for Pause {
    fn drop(&mut self) {
        PAUSED.with(|paused| paused.set(self.previous));
    }
}

fn stacks() -> MutexGuard<'static, Option<HashMap<Stack, u64>>> {
    STACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Instruction, frame, and stack pointer of the interrupted code.
#[cfg(target_arch = "x86_64")]
fn registers(context: &libc::ucontext_t) -> (usize, usize, usize) {
    let registers = &context.uc_mcontext.gregs;
    (
        registers[libc::REG_RIP as usize] as usize,
        registers[libc::REG_RBP as usize] as usize,
        registers[libc::REG_RSP as usize] as usize,
    )
}

#[cfg(target_arch = "aarch64")]
fn registers(context: &libc::ucontext_t) -> (usize, usize, usize) {
    let machine = &context.uc_mcontext;
    (
        machine.pc as usize,
        machine.regs[29] as usize,
        machine.sp as usize,
    )
}

/// Reads two words, or fails where the address is not mapped. Code built without
/// frame pointers leaves arbitrary values in the register.
fn read_frame(address: usize) -> Option<[usize; 2]> {
    let mut words = [0_usize; 2];
    let size = std::mem::size_of_val(&words);
    let local = libc::iovec {
        iov_base: words.as_mut_ptr().cast(),
        iov_len: size,
    };
    let remote = libc::iovec {
        iov_base: address as *mut libc::c_void,
        iov_len: size,
    };
    // SAFETY: the kernel copies into `words` and checks the other address itself.
    // Both system calls are safe in a signal handler.
    let read = unsafe {
        let process = libc::syscall(libc::SYS_getpid);
        libc::syscall(
            libc::SYS_process_vm_readv,
            process,
            &local,
            1_usize,
            &remote,
            1_usize,
            0_usize,
        )
    };
    (read == size as i64).then_some(words)
}

extern "C" fn handle(
    _signal: libc::c_int,
    _information: *mut libc::siginfo_t,
    context: *mut libc::c_void,
) {
    if PAUSED.with(Cell::get) || !RUNNING.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: errno belongs to this thread; the interrupted code must find it as
    // it was.
    let errno = unsafe { *libc::__errno_location() };
    let slot = &RING[NEXT.fetch_add(1, Ordering::Relaxed) % SLOTS];
    let claimed = slot
        .state
        .compare_exchange(FREE, WRITING, Ordering::Acquire, Ordering::Relaxed);
    if claimed.is_err() {
        LOST.fetch_add(1, Ordering::Relaxed);
        return;
    }
    // SAFETY: with SA_SIGINFO the kernel passes a valid context.
    let (instruction, mut frame, stack) = registers(unsafe { &*context.cast() });
    slot.frames[0].store(instruction, Ordering::Relaxed);
    let mut length = 1;
    let mut floor = stack;
    while length < DEPTH
        && frame >= floor
        && frame - stack < MAX_STACK_BYTES
        && frame % std::mem::align_of::<usize>() == 0
    {
        let Some([caller, address]) = read_frame(frame) else {
            break;
        };
        if address < 4_096 {
            break;
        }
        slot.frames[length].store(address, Ordering::Relaxed);
        length += 1;
        floor = frame + 1;
        frame = caller;
    }
    slot.length.store(length, Ordering::Relaxed);
    slot.chain.store(CHAIN.with(Cell::get), Ordering::Relaxed);
    slot.state.store(READY, Ordering::Release);
    // SAFETY: as above.
    unsafe { *libc::__errno_location() = errno };
}

/// Moves finished samples out of the slots.
fn drain() {
    let mut stacks = stacks();
    let stacks = stacks.get_or_insert_with(HashMap::new);
    for slot in &RING {
        if slot.state.load(Ordering::Acquire) != READY {
            continue;
        }
        let length = slot.length.load(Ordering::Relaxed);
        let chain = slot.chain.load(Ordering::Relaxed);
        let stack = Stack {
            chain: (chain != OUTSIDE).then_some(chain),
            frames: slot.frames[..length]
                .iter()
                .map(|frame| frame.load(Ordering::Relaxed))
                .collect(),
        };
        slot.state.store(FREE, Ordering::Release);
        if stacks.len() < MAX_STACKS || stacks.contains_key(&stack) {
            *stacks.entry(stack).or_default() += 1;
        } else {
            LOST.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Threads of this process that are using a processor right now.
fn running_threads(own: i32) -> Vec<i32> {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return Vec::new();
    };
    tasks
        .filter_map(|task| task.ok()?.file_name().to_str()?.parse::<i32>().ok())
        .filter(|&task| task != own)
        .filter(|task| {
            let status = std::fs::read(format!("/proc/self/task/{task}/stat"));
            // The state follows the name, which may itself contain parentheses.
            status.is_ok_and(|status| {
                let end = status.iter().rposition(|&byte| byte == b')');
                end.and_then(|end| status.get(end + 2)) == Some(&b'R')
            })
        })
        .take(MAX_THREADS)
        .collect()
}

fn install_handler() -> bool {
    // SAFETY: both structures are plain data for which zero is valid, and the
    // handler only does what is allowed in one.
    unsafe {
        let mut previous: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGPROF, std::ptr::null(), &mut previous) != 0
            || previous.sa_sigaction != libc::SIG_DFL
        {
            // The program or another profiler uses the signal.
            return false;
        }
        let mut action: libc::sigaction = std::mem::zeroed();
        let handler: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) = handle;
        action.sa_sigaction = handler as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART | libc::SA_ONSTACK;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGPROF, &action, std::ptr::null_mut()) == 0
    }
}

/// Starts sampling `rate` times per second. Returns whether it could.
pub(crate) fn start(rate: u32) -> bool {
    if rate == 0 || RUNNING.load(Ordering::Relaxed) || !install_handler() {
        return false;
    }
    RATE.store(rate, Ordering::Relaxed);
    RUNNING.store(true, Ordering::Relaxed);
    let thread = std::thread::Builder::new().name("spanscope-sampler".into());
    let spawned = thread.spawn(move || sample(Duration::from_secs(1) / rate));
    if spawned.is_err() {
        RUNNING.store(false, Ordering::Relaxed);
    }
    spawned.is_ok()
}

fn sample(period: Duration) {
    // SAFETY: neither call has preconditions.
    let (process, own) = unsafe {
        (
            libc::getpid(),
            libc::syscall(libc::SYS_gettid) as libc::pid_t,
        )
    };
    let mut random = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = Instant::now();
    loop {
        // An irregular beat does not lock onto a loop of the program.
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        let jitter = 0.75 + (random % 1_024) as f64 / 2_048.0;
        next += period.mul_f64(jitter);
        let now = Instant::now();
        match next.checked_duration_since(now) {
            Some(wait) => std::thread::sleep(wait),
            None => next = now,
        }
        for thread in running_threads(own) {
            // SAFETY: at worst the thread has exited and the call fails.
            unsafe { libc::syscall(libc::SYS_tgkill, process, thread, libc::SIGPROF) };
        }
        drain();
    }
}

/// Everything sampled so far.
pub(crate) fn snapshot() -> Sampling {
    drain();
    let stacks = stacks();
    let stacks = stacks.iter().flatten();
    Sampling {
        rate: RATE.load(Ordering::Relaxed),
        lost: LOST.load(Ordering::Relaxed),
        stacks: stacks
            .map(|(stack, count)| (stack.clone(), *count))
            .collect(),
    }
}
