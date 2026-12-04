//! The panels of the two skins. Each owns its layout, painting and input and draws the screen
//! through [`crate::editor::screen_area`].
//!
//! * [`hd`]: the HD skin, a minimal instrument face around the native synth UI.
//! * [`xt`]: the LCD skin, a control-for-control copy of the hardware front panel.

pub mod hd;
pub mod xt;
