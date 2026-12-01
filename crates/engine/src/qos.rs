//! Scheduling class of the engine's threads.
//!
//! On macOS a normal-priority thread can be moved to the efficiency cores or starved by a busy
//! DAW, and then the worker falls behind the 44.1 kHz clock. `pthread_set_qos_class_self_np` puts
//! the calling thread in the user-interactive class, the class that Core Audio's own threads use.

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
#[must_use]
pub fn set_utility() -> bool {
    set_class(UTILITY)
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code, reason = "the only FFI in the engine: a documented libSystem call")]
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
