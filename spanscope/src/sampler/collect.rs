//! Interrupts running threads and copies their call stacks.
//!
//! Every thread gets a timer on its own processor time that sends it `SIGPROF`; a
//! background thread finds new threads. The signal must come from such a timer: sent by
//! another thread, it would wait while the target queues for a processor and then arrive
//! at the end of `sched_yield` or of a lock, wherever the work was. The handler follows the chain of frame pointers and stores the
//! return addresses in a preallocated slot; names are looked up only at export.
#![allow(unsafe_code)]

use super::{Sampling, Stack};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

pub(crate) const SUPPORTED: bool = true;

const DEPTH: usize = 96;
const SLOTS: usize = 256;
/// Different stacks kept; samples of further ones count as lost.
const MAX_STACKS: usize = 100_000;
/// Threads sampled at a time.
const MAX_THREADS: usize = 1_024;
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
    /// Periods that the sample stands for.
    weight: AtomicU32,
    length: AtomicUsize,
    frames: [AtomicUsize; DEPTH],
}

static RING: [Slot; SLOTS] = [const {
    Slot {
        state: AtomicU32::new(FREE),
        chain: AtomicU32::new(OUTSIDE),
        weight: AtomicU32::new(1),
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

/// How often the timer expired for this one signal. The kernel looks at the timers only
/// at its own beat, which can be slower than the sampling rate.
fn expirations(information: &libc::siginfo_t) -> u32 {
    if information.si_code != libc::SI_TIMER {
        return 1;
    }
    // On 64-bit Linux: signal, error, code, padding, timer, overrun.
    let words: *const libc::siginfo_t = information;
    // SAFETY: the structure is 128 bytes long, and the kernel fills in this field for a
    // signal of a timer.
    let overrun = unsafe { *words.cast::<i32>().add(5) };
    1 + u32::try_from(overrun).unwrap_or(0)
}

extern "C" fn handle(
    _signal: libc::c_int,
    information: *mut libc::siginfo_t,
    context: *mut libc::c_void,
) {
    if PAUSED.with(Cell::get) || !RUNNING.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: errno belongs to this thread; the interrupted code must find it as
    // it was.
    let errno = unsafe { *libc::__errno_location() };
    let slot = &RING[NEXT.fetch_add(1, Ordering::Relaxed) % SLOTS];
    // SAFETY: with SA_SIGINFO the kernel passes valid information.
    let weight = expirations(unsafe { &*information });
    let claimed = slot
        .state
        .compare_exchange(FREE, WRITING, Ordering::Acquire, Ordering::Relaxed);
    if claimed.is_err() {
        LOST.fetch_add(u64::from(weight), Ordering::Relaxed);
        return;
    }
    slot.weight.store(weight, Ordering::Relaxed);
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
        let weight = u64::from(slot.weight.load(Ordering::Relaxed));
        let stack = Stack {
            chain: (chain != OUTSIDE).then_some(chain),
            frames: slot.frames[..length]
                .iter()
                .map(|frame| frame.load(Ordering::Relaxed))
                .collect(),
        };
        slot.state.store(FREE, Ordering::Release);
        if stacks.len() < MAX_STACKS || stacks.contains_key(&stack) {
            *stacks.entry(stack).or_default() += weight;
        } else {
            LOST.fetch_add(weight, Ordering::Relaxed);
        }
    }
}

/// The clock that counts the time a thread of this process was on a processor.
fn thread_clock(thread: i32) -> libc::clockid_t {
    // How Linux numbers such clocks.
    const PER_THREAD: libc::clockid_t = 4;
    const SCHEDULED: libc::clockid_t = 2;
    ((!thread) << 3) | PER_THREAD | SCHEDULED
}

fn timespec(time: Duration) -> libc::timespec {
    libc::timespec {
        tv_sec: time.as_secs() as libc::time_t,
        tv_nsec: time.subsec_nanos() as libc::c_long,
    }
}

/// Sends a thread `SIGPROF` each time it has used a period of processor time.
struct Timer(libc::timer_t);

impl Timer {
    /// The first signal comes when the thread has used `first` in total, or right away.
    /// `None` when the thread has exited or the process has too many timers.
    fn start(thread: i32, first: Duration, period: Duration) -> Option<Self> {
        // SAFETY: the structure is plain data for which zero is valid.
        let mut event: libc::sigevent = unsafe { std::mem::zeroed() };
        event.sigev_notify = libc::SIGEV_THREAD_ID;
        event.sigev_signo = libc::SIGPROF;
        event.sigev_notify_thread_id = thread;
        let mut timer: libc::timer_t = std::ptr::null_mut();
        // SAFETY: both pointers are valid for the duration of the call.
        if unsafe { libc::timer_create(thread_clock(thread), &mut event, &mut timer) } != 0 {
            return None;
        }
        let timer = Self(timer);
        let times = libc::itimerspec {
            it_interval: timespec(period),
            // Zero would switch the timer off.
            it_value: timespec(first.max(Duration::from_nanos(1))),
        };
        let absolute = libc::TIMER_ABSTIME;
        // SAFETY: the timer exists and the pointers are valid; the old value is optional.
        let set = unsafe { libc::timer_settime(timer.0, absolute, &times, std::ptr::null_mut()) };
        (set == 0).then_some(timer)
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        // SAFETY: the timer was created and is deleted only here.
        unsafe { libc::timer_delete(self.0) };
    }
}

/// Processor time that a thread has used, `None` once it has exited.
fn used(thread: i32) -> Option<Duration> {
    let mut time = timespec(Duration::ZERO);
    // SAFETY: the pointer is valid for the duration of the call.
    let status = unsafe { libc::clock_gettime(thread_clock(thread), &mut time) };
    (status == 0).then(|| Duration::new(time.tv_sec as u64, time.tv_nsec as u32))
}

/// Threads of this process except `own`.
fn threads(own: i32) -> Vec<i32> {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return Vec::new();
    };
    tasks
        .filter_map(|task| task.ok()?.file_name().to_str()?.parse::<i32>().ok())
        .filter(|&task| task != own)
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
    // SAFETY: the call has no preconditions.
    let own = unsafe { libc::syscall(libc::SYS_gettid) } as i32;
    let mut random = 0x9e37_79b9_7f4a_7c15_u64;
    let mut timers = HashMap::<i32, Option<Timer>>::new();
    let mut at_start = true;
    loop {
        let threads = threads(own);
        timers.retain(|thread, _| threads.contains(thread));
        for thread in threads {
            if timers.len() >= MAX_THREADS || timers.contains_key(&thread) {
                continue;
            }
            // A random first moment also gives threads shorter than a period their share,
            // and threads that work in step different places.
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            let mut first = period.mul_f64((random % 1_024) as f64 / 1_024.0);
            if at_start {
                // The time before the start is not part of the recording.
                first += used(thread).unwrap_or_default();
            }
            timers.insert(thread, Timer::start(thread, first, period));
        }
        at_start = false;
        std::thread::sleep(period);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_of_a_thread_stands_still_while_it_sleeps() {
        // SAFETY: the call has no preconditions.
        let own = unsafe { libc::syscall(libc::SYS_gettid) } as i32;
        let before = used(own).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let slept = used(own).unwrap() - before;
        assert!(slept < Duration::from_millis(15), "{slept:?}");
        while used(own).unwrap() - before < Duration::from_millis(5) {}
        assert!(threads(0).contains(&own) && !threads(own).contains(&own));
        let missing = i32::MAX - 1;
        assert_eq!(used(missing), None);
        assert!(Timer::start(missing, Duration::ZERO, Duration::from_millis(4)).is_none());
    }
}
