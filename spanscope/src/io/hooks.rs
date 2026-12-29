//! Definitions of the C library's I/O functions that count and forward each call.
#![allow(unsafe_code, clippy::missing_safety_doc)]
// Newer compilers check programs that define these names: `open` has no variadic
// part here, which `hooks!` explains. Older ones do not know the lint.
#![allow(unknown_lints, invalid_runtime_symbol_definitions)]

use super::{Calls, Counts, Kind};
use libc::{
    c_char, c_int, c_long, c_uint, c_void, mode_t, nfds_t, off_t, size_t, sockaddr, socklen_t,
};
use libc::{dev_t, iovec, msghdr, ssize_t, stat as Stat, timespec, DIR};
use std::cell::Cell;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::Instant;

pub(crate) const SUPPORTED: bool = true;

/// Counters of the innermost open span. No destructor, no lazy setup: a wrapper
/// can run at any time, even in a signal handler.
struct Local {
    paused: Cell<bool>,
    used: Cell<bool>,
    counts: [Cell<Counts>; OPERATIONS.len()],
}

thread_local! {
    static LOCAL: Local = const {
        Local {
            paused: Cell::new(false),
            used: Cell::new(false),
            counts: [const { Cell::new(Counts::ZERO) }; OPERATIONS.len()],
        }
    };
}

/// Leaves out the I/O of the profiler itself.
pub(crate) struct Pause {
    previous: bool,
}

impl Pause {
    pub(crate) fn new() -> Self {
        Self {
            previous: LOCAL.with(|local| local.paused.replace(true)),
        }
    }
}

impl Drop for Pause {
    fn drop(&mut self) {
        LOCAL.with(|local| local.paused.set(self.previous));
    }
}

/// Empties the counters of this thread, if any call was made.
pub(crate) fn take() -> Option<Calls> {
    LOCAL.with(|local| {
        if !local.used.replace(false) {
            return None;
        }
        let counts = local.counts.iter().map(|cell| cell.replace(Counts::ZERO));
        let called = counts.enumerate().filter(|(_, counts)| counts.calls > 0);
        Some(Calls(called.collect()))
    })
}

/// Reads success and size from a result.
trait Outcome: Copy {
    /// Returned, with `errno` set, for functions that this C library lacks.
    const MISSING: Self;
    fn failed(self) -> bool;
    fn bytes(self) -> u64 {
        0
    }
}

impl Outcome for c_int {
    const MISSING: Self = -1;
    fn failed(self) -> bool {
        self < 0
    }
}

/// Also `off_t`, whose callers are metadata calls and ignore the bytes.
/// And `c_long`, the same type.
impl Outcome for ssize_t {
    const MISSING: Self = -1;
    fn failed(self) -> bool {
        self < 0
    }
    fn bytes(self) -> u64 {
        self.max(0) as u64
    }
}

impl Outcome for i64 {
    const MISSING: Self = -1;
    fn failed(self) -> bool {
        self < 0
    }
}

impl<T> Outcome for *mut T {
    const MISSING: Self = std::ptr::null_mut();
    /// `readdir` also ends this way, so only `realpath` could count failures.
    fn failed(self) -> bool {
        false
    }
}

fn measure<R: Outcome>(operation: usize, call: impl FnOnce() -> R) -> R {
    // The program's own output during a snapshot is not counted either.
    let start = LOCAL.with(|local| (!local.paused.get()).then(Instant::now));
    let result = call();
    if let Some(start) = start {
        let elapsed = start.elapsed().as_nanos() as u64;
        LOCAL.with(|local| {
            local.used.set(true);
            let cell = &local.counts[operation];
            let mut counts = cell.get();
            let transfers = matches!(OPERATIONS[operation].1, Kind::Read | Kind::Write);
            counts.add(&Counts {
                calls: 1,
                errors: u64::from(result.failed()),
                bytes: if transfers { result.bytes() } else { 0 },
                total_ns: elapsed,
            });
            cell.set(counts);
        });
    }
    result
}

/// Address of the C library's own function, looked up once.
fn original(cache: &AtomicPtr<c_void>, name: &'static std::ffi::CStr) -> *mut c_void {
    let known = cache.load(Ordering::Relaxed);
    if !known.is_null() {
        return known;
    }
    // SAFETY: the name is a C string; RTLD_NEXT skips this program's definition.
    let found = unsafe { libc::dlsym(libc::RTLD_NEXT, name.as_ptr()) };
    let address = if found.is_null() {
        replacement(name)
    } else {
        found
    };
    cache.store(address, Ordering::Relaxed);
    address
}

/// Before version 2.33 the GNU C library had no such symbols to forward to.
fn replacement(name: &std::ffi::CStr) -> *mut c_void {
    unsafe extern "C" fn stat_path(path: *const c_char, output: *mut Stat) -> c_int {
        // SAFETY: forwards the caller's pointers; the kernel checks them.
        unsafe { stat_at(libc::AT_FDCWD, path, output, 0) }
    }
    unsafe extern "C" fn lstat_path(path: *const c_char, output: *mut Stat) -> c_int {
        // SAFETY: as above.
        unsafe { stat_at(libc::AT_FDCWD, path, output, libc::AT_SYMLINK_NOFOLLOW) }
    }
    unsafe extern "C" fn stat_fd(descriptor: c_int, output: *mut Stat) -> c_int {
        // SAFETY: as above.
        unsafe { libc::syscall(libc::SYS_fstat, descriptor, output) as c_int }
    }
    unsafe extern "C" fn stat_at(
        directory: c_int,
        path: *const c_char,
        output: *mut Stat,
        flags: c_int,
    ) -> c_int {
        // SAFETY: as above. `Stat` has the kernel's layout on these targets.
        unsafe { libc::syscall(libc::SYS_newfstatat, directory, path, output, flags) as c_int }
    }
    match name.to_bytes() {
        b"stat" | b"stat64" => stat_path as *mut c_void,
        b"lstat" | b"lstat64" => lstat_path as *mut c_void,
        b"fstat" | b"fstat64" => stat_fd as *mut c_void,
        b"fstatat" | b"fstatat64" => stat_at as *mut c_void,
        _ => std::ptr::null_mut(),
    }
}

fn set_missing() {
    // SAFETY: errno is always writable.
    unsafe { *libc::__errno_location() = libc::ENOSYS };
}

macro_rules! hooks {
    ($($kind:ident $name:ident($($argument:ident: $type:ty),*) -> $result:ty;)*) => {
        // The last three are calls of `syscall`, told apart by `waiting`.
        pub(super) const OPERATIONS: [(&str, Kind); [$(stringify!($name)),*].len() + 3] = [
            $((stringify!($name), Kind::$kind),)*
            ("lock", Kind::Lock),
            ("park", Kind::Wait),
            ("futex", Kind::Wait),
        ];

        #[allow(non_camel_case_types, clippy::enum_variant_names)]
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        enum Operation { $($name,)* Lock, Park, Futex }

        $(
            #[unsafe(no_mangle)]
            unsafe extern "C" fn $name($($argument: $type),*) -> $result {
                static ORIGINAL: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
                const NAME: &std::ffi::CStr =
                    match std::ffi::CStr::from_bytes_with_nul(
                        concat!(stringify!($name), "\0").as_bytes(),
                    ) {
                        Ok(name) => name,
                        Err(_) => panic!("a function name contains no zero byte"),
                    };
                let address = original(&ORIGINAL, NAME);
                if address.is_null() {
                    set_missing();
                    return <$result as Outcome>::MISSING;
                }
                // SAFETY: the C library defines the function with this signature.
                // `open` and `openat` are variadic there, but on these targets an
                // integer argument travels in the same register either way.
                let function = unsafe {
                    std::mem::transmute::<
                        *mut c_void,
                        unsafe extern "C" fn($($type),*) -> $result,
                    >(address)
                };
                // SAFETY: the caller's contract is that of the original.
                measure(Operation::$name as usize, || unsafe { function($($argument),*) })
            }
        )*

        /// Refers to every wrapper, so that the linker keeps them all.
        pub(crate) fn keep_linked() {
            $(std::hint::black_box($name as *const () as usize);)*
            std::hint::black_box(syscall as *const () as usize);
        }
    };
}

hooks! {
    Read read(fd: c_int, buffer: *mut c_void, count: size_t) -> ssize_t;
    Read readv(fd: c_int, buffers: *const iovec, count: c_int) -> ssize_t;
    Read pread(fd: c_int, buffer: *mut c_void, count: size_t, offset: off_t) -> ssize_t;
    Read pread64(fd: c_int, buffer: *mut c_void, count: size_t, offset: off_t) -> ssize_t;
    Read preadv(fd: c_int, buffers: *const iovec, count: c_int, offset: off_t) -> ssize_t;
    Read recv(fd: c_int, buffer: *mut c_void, count: size_t, flags: c_int) -> ssize_t;
    Read recvfrom(
        fd: c_int, buffer: *mut c_void, count: size_t, flags: c_int,
        address: *mut sockaddr, length: *mut socklen_t
    ) -> ssize_t;
    Read recvmsg(fd: c_int, message: *mut msghdr, flags: c_int) -> ssize_t;
    Write write(fd: c_int, buffer: *const c_void, count: size_t) -> ssize_t;
    Write writev(fd: c_int, buffers: *const iovec, count: c_int) -> ssize_t;
    Write pwrite(fd: c_int, buffer: *const c_void, count: size_t, offset: off_t) -> ssize_t;
    Write pwrite64(fd: c_int, buffer: *const c_void, count: size_t, offset: off_t) -> ssize_t;
    Write pwritev(fd: c_int, buffers: *const iovec, count: c_int, offset: off_t) -> ssize_t;
    Write send(fd: c_int, buffer: *const c_void, count: size_t, flags: c_int) -> ssize_t;
    Write sendto(
        fd: c_int, buffer: *const c_void, count: size_t, flags: c_int,
        address: *const sockaddr, length: socklen_t
    ) -> ssize_t;
    Write sendmsg(fd: c_int, message: *const msghdr, flags: c_int) -> ssize_t;
    Write sendfile(output: c_int, input: c_int, offset: *mut off_t, count: size_t) -> ssize_t;
    Write sendfile64(output: c_int, input: c_int, offset: *mut off_t, count: size_t) -> ssize_t;
    Write copy_file_range(
        input: c_int, input_offset: *mut off_t, output: c_int, output_offset: *mut off_t,
        count: size_t, flags: c_uint
    ) -> ssize_t;
    Metadata open(path: *const c_char, flags: c_int, mode: mode_t) -> c_int;
    Metadata open64(path: *const c_char, flags: c_int, mode: mode_t) -> c_int;
    Metadata openat(directory: c_int, path: *const c_char, flags: c_int, mode: mode_t) -> c_int;
    Metadata openat64(directory: c_int, path: *const c_char, flags: c_int, mode: mode_t) -> c_int;
    Metadata close(fd: c_int) -> c_int;
    Metadata lseek(fd: c_int, offset: off_t, whence: c_int) -> off_t;
    Metadata lseek64(fd: c_int, offset: off_t, whence: c_int) -> off_t;
    Metadata stat64(path: *const c_char, output: *mut Stat) -> c_int;
    Metadata lstat64(path: *const c_char, output: *mut Stat) -> c_int;
    Metadata fstat64(fd: c_int, output: *mut Stat) -> c_int;
    Metadata fstatat64(directory: c_int, path: *const c_char, output: *mut Stat, flags: c_int) -> c_int;
    Metadata stat(path: *const c_char, output: *mut Stat) -> c_int;
    Metadata lstat(path: *const c_char, output: *mut Stat) -> c_int;
    Metadata fstat(fd: c_int, output: *mut Stat) -> c_int;
    Metadata fstatat(directory: c_int, path: *const c_char, output: *mut Stat, flags: c_int) -> c_int;
    Metadata statx(
        directory: c_int, path: *const c_char, flags: c_int, mask: c_uint, output: *mut c_void
    ) -> c_int;
    Metadata access(path: *const c_char, mode: c_int) -> c_int;
    Metadata faccessat(directory: c_int, path: *const c_char, mode: c_int, flags: c_int) -> c_int;
    Metadata readlink(path: *const c_char, buffer: *mut c_char, count: size_t) -> ssize_t;
    Metadata readlinkat(
        directory: c_int, path: *const c_char, buffer: *mut c_char, count: size_t
    ) -> ssize_t;
    Metadata realpath(path: *const c_char, resolved: *mut c_char) -> *mut c_char;
    Metadata opendir(path: *const c_char) -> *mut DIR;
    Metadata readdir(directory: *mut DIR) -> *mut libc::dirent;
    Metadata readdir64(directory: *mut DIR) -> *mut libc::dirent64;
    Metadata unlink(path: *const c_char) -> c_int;
    Metadata unlinkat(directory: c_int, path: *const c_char, flags: c_int) -> c_int;
    Metadata rename(from: *const c_char, to: *const c_char) -> c_int;
    Metadata mkdir(path: *const c_char, mode: mode_t) -> c_int;
    Metadata rmdir(path: *const c_char) -> c_int;
    Metadata mknod(path: *const c_char, mode: mode_t, device: dev_t) -> c_int;
    Metadata ftruncate(fd: c_int, length: off_t) -> c_int;
    Metadata ftruncate64(fd: c_int, length: off_t) -> c_int;
    Metadata socket(domain: c_int, kind: c_int, protocol: c_int) -> c_int;
    Wait fsync(fd: c_int) -> c_int;
    Wait fdatasync(fd: c_int) -> c_int;
    Wait flock(fd: c_int, operation: c_int) -> c_int;
    Wait connect(fd: c_int, address: *const sockaddr, length: socklen_t) -> c_int;
    Wait accept(fd: c_int, address: *mut sockaddr, length: *mut socklen_t) -> c_int;
    Wait accept4(
        fd: c_int, address: *mut sockaddr, length: *mut socklen_t, flags: c_int
    ) -> c_int;
    Wait poll(descriptors: *mut libc::pollfd, count: nfds_t, timeout: c_int) -> c_int;
    Wait epoll_wait(
        epoll: c_int, events: *mut libc::epoll_event, count: c_int, timeout: c_int
    ) -> c_int;
    Wait nanosleep(duration: *const timespec, remaining: *mut timespec) -> c_int;
    Wait clock_nanosleep(
        clock: c_int, flags: c_int, duration: *const timespec, remaining: *mut timespec
    ) -> c_int;
    Wait pthread_join(thread: libc::pthread_t, value: *mut *mut c_void) -> c_int;
}

/// The locks of the standard library and most others sleep in the futex system call,
/// for which the C library has no function of its own. It is variadic there, but on
/// these targets integers travel in the same places either way.
#[unsafe(no_mangle)]
unsafe extern "C" fn syscall(
    number: c_long,
    a: c_long,
    b: c_long,
    c: c_long,
    d: c_long,
    e: c_long,
    f: c_long,
) -> c_long {
    type Syscall =
        unsafe extern "C" fn(c_long, c_long, c_long, c_long, c_long, c_long, c_long) -> c_long;
    static ORIGINAL: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
    let address = original(&ORIGINAL, c"syscall");
    if address.is_null() {
        set_missing();
        return -1;
    }
    // SAFETY: the C library defines the function with this signature.
    let function = unsafe { std::mem::transmute::<*mut c_void, Syscall>(address) };
    // SAFETY: the caller's contract is that of the original. Arguments that the
    // caller left out are only passed on, as the original does with them.
    let call = || unsafe { function(number, a, b, c, d, e, f) };
    match waiting(number, b, c) {
        Some(operation) => measure(operation as usize, call),
        None => call(),
    }
}

/// What a thread that enters this system call waits for, judging by the value that it
/// expects in memory. The standard library stores 2 in a mutex that others wait for,
/// sets one of the two highest bits in such a read-write lock, and stores all ones to
/// park a thread. Condition variables and the locks of other libraries have no value
/// of their own, so a few of their waits can look like a lock.
fn waiting(number: c_long, operation: c_long, expected: c_long) -> Option<Operation> {
    if number != libc::SYS_futex {
        return None;
    }
    match operation as c_int & !(libc::FUTEX_PRIVATE_FLAG | libc::FUTEX_CLOCK_REALTIME) {
        libc::FUTEX_LOCK_PI => Some(Operation::Lock),
        libc::FUTEX_WAIT | libc::FUTEX_WAIT_BITSET => Some(match expected as u32 {
            u32::MAX => Operation::Park,
            2 | 0x4000_0000.. => Operation::Lock,
            _ => Operation::Futex,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_locks_from_other_waits() {
        let of = |operation: c_int, expected: u32| {
            waiting(libc::SYS_futex, operation.into(), expected.into())
        };
        let private = libc::FUTEX_WAIT_BITSET | libc::FUTEX_PRIVATE_FLAG;
        assert_eq!(of(private, 2), Some(Operation::Lock));
        assert_eq!(of(private, 0x4000_0001), Some(Operation::Lock));
        assert_eq!(of(private, u32::MAX), Some(Operation::Park));
        assert_eq!(of(private, 7), Some(Operation::Futex));
        assert_eq!(of(libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG, 2), None);
        assert_eq!(waiting(libc::SYS_getrandom, 0, 2), None);
    }
}
