//! Process resource counters for diagnostics: page faults and peak resident size.
//!
//! The host's CPU meter and its audio threads share the process with the engine. Big allocations
//! that are freed again cost page faults and VM-map work in the whole process, so the diagnostics
//! read these counters around the work they want to attribute.

/// Process-wide counters at one moment (cumulative since the process started).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Page faults served without I/O (zero-fill of new pages, copy-on-write, remapping).
    pub minor_faults: u64,
    /// Page faults that needed I/O.
    pub major_faults: u64,
    /// Peak resident set size so far, in bytes.
    pub peak_rss_bytes: u64,
}

/// The process's counters, or `None` where the platform gives none.
#[cfg(unix)]
#[must_use]
#[allow(unsafe_code, reason = "the one libSystem/libc call of the diagnostics: getrusage")]
pub fn process_usage() -> Option<Usage> {
    /// `struct timeval` with 64-bit fields (the same size on the platforms this builds for).
    #[repr(C)]
    #[derive(Default)]
    struct TimeVal {
        sec: i64,
        usec: i64,
    }
    /// `struct rusage`: two timevals, then fourteen `long` counters in the platform's order.
    #[repr(C)]
    #[derive(Default)]
    struct RUsage {
        utime: TimeVal,
        stime: TimeVal,
        maxrss: i64,
        ixrss: i64,
        idrss: i64,
        isrss: i64,
        minflt: i64,
        majflt: i64,
        nswap: i64,
        inblock: i64,
        oublock: i64,
        msgsnd: i64,
        msgrcv: i64,
        nsignals: i64,
        nvcsw: i64,
        nivcsw: i64,
    }
    unsafe extern "C" {
        fn getrusage(who: i32, usage: *mut RUsage) -> i32;
    }
    const RUSAGE_SELF: i32 = 0;
    let mut u = RUsage::default();
    // SAFETY: `u` is a properly sized and aligned `struct rusage` that the call fills in; `who` is
    // a plain constant. Nothing else is read or written.
    let rc = unsafe { getrusage(RUSAGE_SELF, &raw mut u) };
    if rc != 0 {
        return None;
    }
    // macOS reports the peak in bytes, other unixes in kibibytes.
    let rss_unit = if cfg!(target_os = "macos") { 1 } else { 1024 };
    Some(Usage {
        minor_faults: u.minflt.max(0) as u64,
        major_faults: u.majflt.max(0) as u64,
        peak_rss_bytes: u.maxrss.max(0) as u64 * rss_unit,
    })
}

/// The process's counters, or `None` where the platform gives none.
#[cfg(not(unix))]
#[must_use]
pub fn process_usage() -> Option<Usage> {
    None
}
