//! Interrupts running threads and copies their call stacks.
//!
//! A background thread follows the processor time of every thread and sends those that
//! used enough of it `SIGPROF`. The handler follows the chain of frame pointers and stores the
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

/// Processor time that one thread still has to be sampled for.
struct Account {
    cpu_ns: u64,
    owed_ns: u64,
}

/// Decides which threads to interrupt. The kernel calls a thread running even while
/// it queues for a processor, so a loop that keeps yielding would fill the samples
/// without doing anything. Here each thread pays with its own processor time: one
/// sample for each period.
struct Accounts {
    period_ns: u64,
    threads: HashMap<i32, Account>,
}

impl Accounts {
    /// Periods that a thread can fall behind while it sleeps at every look.
    const MOST_OWED: u64 = 4;

    /// Whether the thread, which has used `cpu_ns` in total, is due for a sample.
    /// `start` below 1 spreads the first samples of threads shorter than a period.
    fn due(&mut self, thread: i32, cpu_ns: u64, start: f64) -> bool {
        let period = self.period_ns;
        let account = self.threads.entry(thread).or_insert_with(|| Account {
            cpu_ns: 0,
            owed_ns: (period as f64 * start) as u64,
        });
        // Less than before: another thread has taken over the number.
        let used = cpu_ns.checked_sub(account.cpu_ns).unwrap_or(cpu_ns);
        account.cpu_ns = cpu_ns;
        account.owed_ns = (account.owed_ns + used).min(period * Self::MOST_OWED);
        account.owed_ns >= period
    }

    fn sampled(&mut self, thread: i32) {
        if let Some(account) = self.threads.get_mut(&thread) {
            account.owed_ns = account.owed_ns.saturating_sub(self.period_ns);
        }
    }
}

/// Processor time of a thread of this process, `None` once it has exited.
fn thread_cpu_ns(thread: i32) -> Option<u64> {
    // How Linux numbers the clock that counts the time a thread was on a processor.
    const PER_THREAD: libc::clockid_t = 4;
    const SCHEDULED: libc::clockid_t = 2;
    let clock = ((!thread) << 3) | PER_THREAD | SCHEDULED;
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the pointer is valid for the duration of the call.
    let status = unsafe { libc::clock_gettime(clock, &mut time) };
    (status == 0).then(|| time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64)
}

/// Interrupting a sleeping thread would show where it waits, not where it worked.
fn is_running(thread: i32) -> bool {
    let status = std::fs::read(format!("/proc/self/task/{thread}/stat"));
    // The state follows the name, which may itself contain parentheses.
    status.is_ok_and(|status| {
        let end = status.iter().rposition(|&byte| byte == b')');
        end.and_then(|end| status.get(end + 2)) == Some(&b'R')
    })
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
    // SAFETY: neither call has preconditions.
    let (process, own) = unsafe {
        (
            libc::getpid(),
            libc::syscall(libc::SYS_gettid) as libc::pid_t,
        )
    };
    let mut random = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = Instant::now();
    let mut accounts = Accounts {
        period_ns: period.as_nanos() as u64,
        threads: HashMap::new(),
    };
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
        let threads = threads(own);
        accounts
            .threads
            .retain(|thread, _| threads.contains(thread));
        let mut interrupted = 0;
        for thread in threads {
            let start = (random.rotate_left(thread as u32) % 1_024) as f64 / 1_024.0;
            let due = thread_cpu_ns(thread).is_some_and(|used| accounts.due(thread, used, start));
            if !due || interrupted == MAX_THREADS || !is_running(thread) {
                continue;
            }
            // SAFETY: at worst the thread has exited and the call fails.
            unsafe { libc::syscall(libc::SYS_tgkill, process, thread, libc::SIGPROF) };
            accounts.sampled(thread);
            interrupted += 1;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_follow_the_processor_time() {
        let mut accounts = Accounts {
            period_ns: 100,
            threads: HashMap::new(),
        };
        // One thread works all the time, one gets a tenth of a processor.
        let mut samples = [0, 0];
        for round in 1..=1_000 {
            for (thread, used) in [100, 10].into_iter().enumerate() {
                if accounts.due(thread as i32, round * used, 0.0) {
                    accounts.sampled(thread as i32);
                    samples[thread] += 1;
                }
            }
        }
        assert_eq!(samples, [1_000, 100]);
        // A new thread with the same number starts over.
        assert!(!accounts.due(0, 50, 0.0));
        assert!(accounts.due(0, 150, 0.0));
        // Time that was never sampled does not pile up.
        accounts.due(1, 1_000_000, 0.0);
        for _ in 0..Accounts::MOST_OWED {
            accounts.sampled(1);
        }
        assert!(!accounts.due(1, 1_000_000, 0.0));
    }

    #[test]
    fn a_sleeping_thread_uses_no_processor_time() {
        // SAFETY: the call has no preconditions.
        let own = unsafe { libc::syscall(libc::SYS_gettid) } as i32;
        let before = thread_cpu_ns(own).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let slept = thread_cpu_ns(own).unwrap() - before;
        assert!(slept < 15_000_000, "{slept}");
        while thread_cpu_ns(own).unwrap() - before < 5_000_000 {}
        assert!(is_running(own) && threads(0).contains(&own));
        assert_eq!(thread_cpu_ns(i32::MAX - 1), None);
    }
}
