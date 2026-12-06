//! CPU use of the process and of its threads, for the perf log and the soak runner (macOS, and
//! Windows with the `profiling` feature; other builds get empty readings).
//!
//! The host runs in the same process, so the threads listed here include the host's audio and UI
//! threads, which is what the log is for. Every reading releases the thread handles and lists it
//! was given.

use std::collections::HashMap;
use std::time::Duration;

/// The process's CPU time and involuntary context switches, cumulative since it started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessCpu {
    /// User plus kernel CPU time of the whole process, in nanoseconds.
    pub cpu_ns: u64,
    /// Involuntary context switches. macOS only: Windows has no cheap count, so it is always 0.
    pub nivcsw: u64,
}

/// Threads below this share of the interval are not listed.
const MIN_PERCENT: f64 = 5.0;
/// At most this many threads are listed per interval.
const MAX_LISTED: usize = 12;

/// One thread at one moment: its id, its name, and its CPU time since it started.
#[cfg_attr(not(any(target_os = "macos", all(windows, feature = "profiling"))), allow(dead_code, reason = "no platform reader"))]
struct Reading {
    id: u64,
    name: String,
    cpu_ns: u64,
}

/// Keeps each thread's CPU time from the previous reading, to give the time of an interval.
#[derive(Default)]
pub struct ThreadSampler {
    primed: bool,
    prev: HashMap<u64, u64>,
}

impl ThreadSampler {
    /// Reads every thread and returns those that used at least 5 % of `interval` since the previous
    /// call, busiest first, at most 12 of them, as `(name, percent of one core)`. The first call
    /// only takes baselines and returns nothing.
    #[allow(clippy::cast_precision_loss, reason = "percentages for a log line")]
    pub fn sample(&mut self, interval: Duration) -> Vec<(String, f64)> {
        let readings = imp::read_threads();
        let first = !self.primed;
        self.primed = true;
        let secs = interval.as_secs_f64();
        let mut next = HashMap::with_capacity(readings.len());
        let mut rows = Vec::new();
        for r in readings {
            let before = self.prev.get(&r.id).copied().unwrap_or(0);
            if !first && secs > 0.0 {
                let pct = r.cpu_ns.saturating_sub(before) as f64 / (secs * 1e9) * 100.0;
                if pct >= MIN_PERCENT {
                    rows.push((r.name, pct));
                }
            }
            next.insert(r.id, r.cpu_ns);
        }
        // Threads that exited are dropped, so the map holds only live threads.
        self.prev = next;
        if first || secs <= 0.0 {
            return Vec::new();
        }
        rows.sort_by(|a, b| b.1.total_cmp(&a.1));
        rows.truncate(MAX_LISTED);
        rows
    }
}

/// The process's CPU time and involuntary context switches, or `None` where there is no reader.
#[must_use]
pub fn process_cpu() -> Option<ProcessCpu> {
    imp::process_cpu()
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::CStr;
    use std::os::raw::c_char;

    use super::{ProcessCpu, Reading};

    /// A `timeval` or `time_value_t` (seconds and microseconds) in nanoseconds.
    fn ns(seconds: i64, micros: i64) -> u64 {
        let secs = u64::try_from(seconds).unwrap_or(0);
        let micros = u64::try_from(micros).unwrap_or(0);
        secs.saturating_mul(1_000_000_000).saturating_add(micros.saturating_mul(1_000))
    }

    /// The process's CPU time (user plus system) and involuntary context switches.
    pub fn process_cpu() -> Option<ProcessCpu> {
        // SAFETY: an all-zero `rusage` is a valid value for every field; `getrusage` then fills it.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        // SAFETY: `usage` is a live, properly sized `struct rusage` that the call writes into.
        let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, &raw mut usage) };
        if rc != 0 {
            return None;
        }
        let cpu_ns = ns(usage.ru_utime.tv_sec, i64::from(usage.ru_utime.tv_usec))
            .saturating_add(ns(usage.ru_stime.tv_sec, i64::from(usage.ru_stime.tv_usec)));
        Some(ProcessCpu { cpu_ns, nivcsw: u64::try_from(usage.ru_nivcsw).unwrap_or(0) })
    }

    /// Read one thread through its port. The caller releases the port.
    fn read_thread(port: libc::thread_act_t) -> Option<Reading> {
        // SAFETY: an all-zero struct is valid for these plain-data mach structs; the call fills it.
        let mut basic: libc::thread_basic_info = unsafe { std::mem::zeroed() };
        let mut count = libc::THREAD_BASIC_INFO_COUNT;
        // SAFETY: `basic` is a `thread_basic_info` and `count` is its size in integers, as the
        // flavor requires; the port is a thread port from `task_threads`.
        let rc = unsafe {
            libc::thread_info(
                port,
                libc::THREAD_BASIC_INFO as libc::thread_flavor_t,
                (&raw mut basic).cast::<libc::integer_t>(),
                &raw mut count,
            )
        };
        if rc != libc::KERN_SUCCESS {
            return None;
        }
        let cpu_ns = ns(i64::from(basic.user_time.seconds), i64::from(basic.user_time.microseconds))
            .saturating_add(ns(i64::from(basic.system_time.seconds), i64::from(basic.system_time.microseconds)));

        // SAFETY: as above, for the identifier flavor.
        let mut ident: libc::thread_identifier_info = unsafe { std::mem::zeroed() };
        let mut ident_count = libc::THREAD_IDENTIFIER_INFO_COUNT;
        // SAFETY: `ident` is a `thread_identifier_info` and `ident_count` its size in integers.
        let rc = unsafe {
            libc::thread_info(
                port,
                libc::THREAD_IDENTIFIER_INFO as libc::thread_flavor_t,
                (&raw mut ident).cast::<libc::integer_t>(),
                &raw mut ident_count,
            )
        };
        if rc != libc::KERN_SUCCESS {
            return None;
        }
        let id = ident.thread_id;

        // SAFETY: the mach thread port maps to its pthread, or zero for a thread without one.
        let pthread = unsafe { libc::pthread_from_mach_thread_np(port) };
        let mut name = String::new();
        if pthread != 0 {
            let mut buf = [0 as c_char; 64];
            // SAFETY: `buf` holds 64 bytes, so a name of at most 63 bytes and its NUL fit.
            let rc = unsafe { libc::pthread_getname_np(pthread, buf.as_mut_ptr(), buf.len()) };
            if rc == 0 {
                // SAFETY: on success the name is NUL-terminated within `buf`.
                name = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned();
            }
        }
        if name.is_empty() {
            name = format!("tid{id}");
        }
        Some(Reading { id, name, cpu_ns })
    }

    /// Every thread of the process. All ports and the list are released before returning.
    pub fn read_threads() -> Vec<Reading> {
        // SAFETY: `mach_task_self` returns the task port of this process; it is not released.
        let task = unsafe { mach2::traps::mach_task_self() };
        let mut list: libc::thread_act_array_t = std::ptr::null_mut();
        let mut count: libc::mach_msg_type_number_t = 0;
        // SAFETY: the out-pointers are valid; on success `list` holds `count` ports that the caller
        // owns and must release (see below).
        let rc = unsafe { libc::task_threads(task, &raw mut list, &raw mut count) };
        if rc != libc::KERN_SUCCESS || list.is_null() {
            return Vec::new();
        }
        let n = usize::try_from(count).unwrap_or(0);
        let mut out = Vec::with_capacity(n);
        // SAFETY: `list` points at `n` thread ports allocated by `task_threads`, valid until the
        // array is deallocated below.
        for &port in unsafe { std::slice::from_raw_parts(list, n) } {
            if let Some(reading) = read_thread(port) {
                out.push(reading);
            }
            // SAFETY: each port is a send right we own from `task_threads`; released exactly once.
            unsafe { mach2::mach_port::mach_port_deallocate(task, port) };
        }
        let bytes = n * std::mem::size_of::<libc::thread_act_t>();
        // SAFETY: `list` and its byte size are exactly what `task_threads` returned; released once.
        unsafe { libc::vm_deallocate(task, list as libc::vm_address_t, bytes) };
        out
    }
}

#[cfg(all(windows, feature = "profiling"))]
mod imp {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE, LocalFree};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, GetProcessTimes, GetThreadDescription, GetThreadTimes,
        OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
    };

    use super::{ProcessCpu, Reading};

    /// A zeroed `FILETIME`, for the out-parameters of the time calls.
    const ZERO_TIME: FILETIME = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };

    /// A `FILETIME` (100 ns units in two halves) in nanoseconds.
    fn filetime_ns(t: &FILETIME) -> u64 {
        ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)).saturating_mul(100)
    }

    /// The process's kernel plus user CPU time. Windows has no cheap involuntary-switch count.
    pub fn process_cpu() -> Option<ProcessCpu> {
        let (mut creation, mut exit, mut kernel, mut user) = (ZERO_TIME, ZERO_TIME, ZERO_TIME, ZERO_TIME);
        // SAFETY: `GetCurrentProcess` returns a pseudo-handle that needs no closing; the four
        // out-pointers are live `FILETIME`s that the call writes into.
        let ok = unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &raw mut creation,
                &raw mut exit,
                &raw mut kernel,
                &raw mut user,
            )
        };
        if ok == 0 {
            return None;
        }
        Some(ProcessCpu { cpu_ns: filetime_ns(&kernel).saturating_add(filetime_ns(&user)), nivcsw: 0 })
    }

    /// The thread's description, or `None` if it has none or the call fails. The buffer that
    /// `GetThreadDescription` allocates is freed before returning.
    fn thread_name(handle: HANDLE) -> Option<String> {
        let mut raw: *mut u16 = std::ptr::null_mut();
        // SAFETY: `handle` is an open thread handle with query access; `raw` is a live out-pointer.
        let hr = unsafe { GetThreadDescription(handle, &raw mut raw) };
        if raw.is_null() {
            return None;
        }
        let name = if hr >= 0 {
            let mut len = 0;
            // SAFETY: on success `raw` points at a NUL-terminated UTF-16 string, valid until freed
            // below, so every offset up to and including the terminator is readable.
            while unsafe { *raw.add(len) } != 0 {
                len += 1;
            }
            // SAFETY: the `len` code units before the terminator were just read and are still live.
            let wide = unsafe { std::slice::from_raw_parts(raw, len) };
            Some(String::from_utf16_lossy(wide))
        } else {
            None
        };
        // SAFETY: `raw` was allocated by `GetThreadDescription` (with `LocalAlloc`) and is freed
        // exactly once, after the last use above.
        unsafe { LocalFree(raw.cast()) };
        name.filter(|n| !n.is_empty())
    }

    /// Read one thread by id, or `None` if it cannot be opened (for example it just exited).
    fn read_thread(tid: u32) -> Option<Reading> {
        // SAFETY: plain call; a null return (checked below) means the thread could not be opened.
        let handle = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, tid) };
        if handle.is_null() {
            return None;
        }
        let (mut creation, mut exit, mut kernel, mut user) = (ZERO_TIME, ZERO_TIME, ZERO_TIME, ZERO_TIME);
        // SAFETY: `handle` is an open thread handle with query access; the out-pointers are live.
        let ok = unsafe {
            GetThreadTimes(handle, &raw mut creation, &raw mut exit, &raw mut kernel, &raw mut user)
        };
        let reading = (ok != 0).then(|| Reading {
            id: u64::from(tid),
            name: thread_name(handle).unwrap_or_else(|| format!("tid{tid}")),
            cpu_ns: filetime_ns(&kernel).saturating_add(filetime_ns(&user)),
        });
        // SAFETY: `handle` came from `OpenThread` above and is closed exactly once.
        unsafe { CloseHandle(handle) };
        reading
    }

    /// Every thread of the process, from a toolhelp snapshot. The snapshot and every thread handle
    /// are closed before returning.
    pub fn read_threads() -> Vec<Reading> {
        // SAFETY: plain call; the result is checked against `INVALID_HANDLE_VALUE` below.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return Vec::new();
        }
        // SAFETY: plain call with no arguments.
        let pid = unsafe { GetCurrentProcessId() };
        let size = u32::try_from(std::mem::size_of::<THREADENTRY32>()).unwrap_or(0);
        let mut entry = THREADENTRY32 { dwSize: size, ..THREADENTRY32::default() };
        let mut out = Vec::new();
        // SAFETY: `snapshot` is a valid snapshot handle and `entry.dwSize` is set, as the call requires.
        let mut more = unsafe { Thread32First(snapshot, &raw mut entry) } != 0;
        while more {
            if entry.th32OwnerProcessID == pid
                && let Some(reading) = read_thread(entry.th32ThreadID)
            {
                out.push(reading);
            }
            entry.dwSize = size;
            // SAFETY: as for `Thread32First`; `entry` is the same live, sized structure.
            more = unsafe { Thread32Next(snapshot, &raw mut entry) } != 0;
        }
        // SAFETY: `snapshot` came from `CreateToolhelp32Snapshot` and is closed exactly once.
        unsafe { CloseHandle(snapshot) };
        out
    }
}

/// Other systems have no readings.
#[cfg(not(any(target_os = "macos", all(windows, feature = "profiling"))))]
mod imp {
    use super::{ProcessCpu, Reading};

    /// No process reading on this platform.
    pub fn process_cpu() -> Option<ProcessCpu> {
        None
    }

    /// No thread readings on this platform.
    pub fn read_threads() -> Vec<Reading> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A busy thread shows up by name with most of an interval's CPU. The first call only takes
    /// baselines; the busy thread is alive for the whole sampled interval.
    #[cfg(any(target_os = "macos", all(windows, feature = "profiling")))]
    #[test]
    fn the_sampler_reports_a_busy_named_thread() {
        use std::time::Instant;

        let mut sampler = ThreadSampler::default();
        assert!(sampler.sample(Duration::from_millis(1)).is_empty(), "the first call is a baseline");

        let since = Instant::now();
        let busy = std::thread::Builder::new()
            .name("vxt-test-busy".into())
            .spawn(move || {
                let until = Instant::now() + Duration::from_millis(600);
                while Instant::now() < until {
                    std::hint::spin_loop();
                }
            })
            .expect("spawn the busy thread");
        std::thread::sleep(Duration::from_millis(300));
        let rows = sampler.sample(since.elapsed());
        busy.join().expect("busy thread");

        let (_, pct) = rows
            .iter()
            .find(|(name, _)| name == "vxt-test-busy")
            .unwrap_or_else(|| panic!("the busy thread is not listed: {rows:?}"));
        assert!(*pct > 20.0, "busy thread at {pct:.1}%");
        assert!(rows.len() <= MAX_LISTED);
    }

    #[test]
    fn process_cpu_only_grows() {
        if let (Some(a), Some(b)) = (process_cpu(), process_cpu()) {
            assert!(b.cpu_ns >= a.cpu_ns);
            assert!(b.nivcsw >= a.nivcsw);
        }
    }
}
