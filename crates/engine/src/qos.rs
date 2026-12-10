//! Scheduling class of the engine's threads.
//!
//! On macOS a normal-priority thread can be moved to the efficiency cores or starved by a busy
//! DAW, and then the worker falls behind the 44.1 kHz clock. `pthread_set_qos_class_self_np` puts
//! the calling thread in the user-interactive class, the class that Core Audio's own threads use.
//! On Windows the engine worker joins MMCSS for the lifetime of its thread.

/// `QOS_CLASS_USER_INTERACTIVE` from `<sys/qos.h>`.
pub const USER_INTERACTIVE: u32 = 0x21;
/// `QOS_CLASS_USER_INITIATED` from `<sys/qos.h>`: below the host's audio threads, above utility.
pub const USER_INITIATED: u32 = 0x19;
/// `QOS_CLASS_UTILITY` from `<sys/qos.h>`. Long-running work the host does not wait on. Unlike
/// `QOS_CLASS_BACKGROUND` it is not I/O-throttled, so a state delta still finishes inside the
/// save's timeout.
pub const UTILITY: u32 = 0x11;

/// Put the calling thread in the user-interactive `QoS` class. Returns `false` if the platform has no
/// such class or the system refused it. Never blocks and does not allocate.
#[must_use]
pub fn set_user_interactive() -> bool {
    set_class(USER_INTERACTIVE)
}

/// Put the calling thread in the user-initiated `QoS` class: high enough to stay on performance
/// cores, low enough that the host's audio threads always win. Returns `false` if the platform has
/// no such class or the system refused it.
#[must_use]
pub fn set_user_initiated() -> bool {
    set_class(USER_INITIATED)
}

/// Put the calling thread in the utility `QoS` class, so it never competes with the audio threads.
/// Returns `false` if the platform has no such class or the system refused it.
#[cfg(not(windows))]
#[must_use]
pub fn set_utility() -> bool {
    set_class(UTILITY)
}

#[cfg(windows)]
#[allow(unsafe_code, reason = "changes the current background helper's scheduling priority")]
#[must_use]
pub fn set_utility() -> bool {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut c_void;
        fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
    }
    const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
    // SAFETY: the pseudo-handle names this thread and needs no release.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) != 0 }
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code, reason = "calls the documented libSystem QoS API")]
fn set_class(class: u32) -> bool {
    unsafe extern "C" {
        fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
    }
    // SAFETY: the call takes a plain QoS class constant and a priority offset (0). It only changes
    // the scheduling class of the calling thread and reads no memory of ours.
    unsafe { pthread_set_qos_class_self_np(class, 0) == 0 }
}

#[cfg(not(target_os = "macos"))]
fn set_class(_class: u32) -> bool {
    false
}

#[cfg(windows)]
#[allow(unsafe_code, reason = "calls the Windows MMCSS API for the current worker thread")]
pub(crate) mod mmcss {
    use std::ffi::c_void;

    #[link(name = "avrt")]
    unsafe extern "system" {
        fn AvSetMmThreadCharacteristicsW(task_name: *const u16, task_index: *mut u32) -> *mut c_void;
        fn AvSetMmThreadPriority(handle: *mut c_void, priority: i32) -> i32;
        fn AvRevertMmThreadCharacteristics(handle: *mut c_void) -> i32;
    }

    /// The registration must be reverted by the thread that created it. The raw handle
    /// makes this guard neither Send nor Sync.
    pub(crate) struct Registration(*mut c_void);

    impl Registration {
        pub(crate) fn audio() -> Option<Self> {
            const AUDIO_TASK: [u16; 6] =
                [b'A' as u16, b'u' as u16, b'd' as u16, b'i' as u16, b'o' as u16, 0];
            const AVRT_PRIORITY_LOW: i32 = -1;
            let mut task_index = 0;
            // SAFETY: the task name is nul-terminated and the index is writable for the call.
            let handle = unsafe { AvSetMmThreadCharacteristicsW(AUDIO_TASK.as_ptr(), &mut task_index) };
            if handle.is_null() {
                return None;
            }
            // SAFETY: this handle was just obtained on this thread. Request a low relative
            // priority within Audio because the host's device callback has its own deadline.
            if unsafe { AvSetMmThreadPriority(handle, AVRT_PRIORITY_LOW) } == 0 {
                // SAFETY: the current thread owns the registration being reverted.
                unsafe { AvRevertMmThreadCharacteristics(handle) };
                return None;
            }
            Some(Self(handle))
        }
    }

    impl Drop for Registration {
        fn drop(&mut self) {
            // SAFETY: this guard owns a live registration on the current thread.
            unsafe { AvRevertMmThreadCharacteristics(self.0) };
        }
    }
}
