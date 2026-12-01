// Rust port of gearmulator source/ronaldo/custom_chips/esp (esp_common.h, esp_runtime.h,
// esp_base.h, esp_interpreter.h and the interpreter path of esp.h).
// Upstream: https://github.com/dsp56300/gearmulator (commit 39caafa2c8ff1681d312a2991a919d8f35aa91ab)
// SPDX-License-Identifier: GPL-3.0-only
//! Rust port of the Roland ESP (TC170C140AF) effects-DSP interpreter.
//!
//! Upstream: <https://github.com/dsp56300/gearmulator>, `source/ronaldo/custom_chips/esp`,
//! commit `39caafa2c8ff1681d312a2991a919d8f35aa91ab`. This crate ports the interpreter path:
//! `esp_common.h`, `esp_runtime.h`, `esp_base.h`, `esp_interpreter.h` and the interpreter branch
//! of `esp.h`. The native JIT kernels and the background compile worker are not ported.
//!
//! Licence: GPL-3.0-only, as the upstream sources.
//!
//! ```no_run
//! use esp_dsp::Esp19;
//!
//! let mut esp = Esp19::new();
//! esp.set_external_clock(true);
//! esp.write_pmem32(0, 0); // one NOP word on core 0
//! esp.run_program(esp_dsp::FRAME_CLOCKS);
//! esp.sync();
//! ```

#![forbid(unsafe_code)]
// Pedantic lints accepted on purpose for a faithful port; each has a reason.
#![allow(clippy::must_use_candidate, reason = "accessors mirror upstream's getters; ignoring a value is harmless")]
#![allow(clippy::inline_always, reason = "the per-clock path is inlined by design, as upstream's ESP_ALWAYS_INLINE")]
#![allow(clippy::too_many_lines, reason = "state machines transcribed line for line; splitting hides the correspondence")]
#![allow(clippy::struct_excessive_bools, reason = "Instr and CoreRuntime mirror upstream's flag fields")]

mod common;
mod esp;
mod image;
mod interp;
mod runtime;

pub use common::{
    FRAME_CLOCKS, IRAM_SIZE, Instr, NORMAL_DECODE_END, Op, PRAM_SIZE, PRAM_WORDS, freeze_position, pack_eram,
    unpack_eram,
};
pub use esp::{DintEdge, Esp, FramePlan, ReceiveInput};
pub use image::{IMAGE_VERSION, ImageError};
pub use runtime::{Accumulator, CoreRuntime, EramRuntime, RING_SIZE, Runtime};

/// A chip with no delay memory (the board without ERAM).
pub type Esp0 = Esp<0>;
/// A chip with 2^17 words of delay memory.
pub type Esp17 = Esp<17>;
/// A chip with 2^18 words of delay memory.
pub type Esp18 = Esp<18>;
/// A chip with 2^19 words of delay memory (the largest board configuration).
pub type Esp19 = Esp<19>;

/// Serde adapter for `[T; N]` with `N` past serde's built-in limit of 32: stored as a sequence.
#[cfg(feature = "serde")]
pub(crate) mod serde_arr {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer, T: Serialize, const N: usize>(v: &[T; N], s: S) -> Result<S::Ok, S::Error> {
        v.as_slice().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>, const N: usize>(
        d: D,
    ) -> Result<[T; N], D::Error> {
        let v = Vec::<T>::deserialize(d)?;
        let len = v.len();
        <[T; N]>::try_from(v).map_err(|_| <D::Error as serde::de::Error>::invalid_length(len, &"an array of the expected length"))
    }
}
