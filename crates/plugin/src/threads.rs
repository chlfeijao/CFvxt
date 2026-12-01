//! CPU use of the process and of its threads, for the perf log (macOS; other systems get empty
//! readings).
//!
//! The host runs in the same process, so the threads listed here include the host's audio and UI
//! threads, which is what the log is for. Every reading releases the thread ports and the thread
//! list it was given.

/// The process's CPU time and involuntary context switches, cumulative since it started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessCpu {
    pub cpu_ns: u64,
    pub nivcsw: u64,
}

/// Threads below this share of the interval are not listed.
const MIN_PERCENT: f64 = 5.0;
/// At most this many threads are listed per interval.
const MAX_LISTED: usize = 12;

#[cfg(target_os = "macos")]
#[allow(clippy::cast_precision_loss, reason = "percentages for a log line")]
mod imp {
    use std::collections::HashMap;
    use std::ffi::CStr;
    use std::os::raw::c_char;
    use std::time::Duration;

    use super::{MAX_LISTED, MIN_PERCENT, ProcessCpu};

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

    /// One thread at one moment: its id, its name, and its CPU time since it started.
    struct Reading {
        id: u64,
        name: String,
        cpu_ns: u64,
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
    fn read_threads() -> Vec<Reading> {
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

    /// Keeps each thread's CPU time from the previous reading, to give the time of an interval.
    #[derive(Default)]
    pub struct ThreadSampler {
        primed: bool,
        prev: HashMap<u64, u64>,
    }

    impl ThreadSampler {
        pub fn sample(&mut self, interval: Duration) -> Vec<(String, f64)> {
            let readings = read_threads();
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
}

#[cfg(target_os = "macos")]
pub use imp::ThreadSampler;

/// The process's CPU time and involuntary context switches, or `None` off macOS.
#[cfg(target_os = "macos")]
#[must_use]
pub fn process_cpu() -> Option<ProcessCpu> {
    imp::process_cpu()
}

/// Off macOS there are no readings.
#[cfg(not(target_os = "macos"))]
#[must_use]
pub fn process_cpu() -> Option<ProcessCpu> {
    None
}

/// Off macOS the sampler lists no threads.
#[cfg(not(target_os = "macos"))]
#[derive(Default)]
pub struct ThreadSampler;

#[cfg(not(target_os = "macos"))]
impl ThreadSampler {
    /// Returns no threads on this platform.
    pub fn sample(&mut self, _interval: std::time::Duration) -> Vec<(String, f64)> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A busy thread shows up by name with most of an interval's CPU. The first call only takes
    /// baselines; the busy thread is alive for the whole sampled interval.
    #[cfg(target_os = "macos")]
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
