//! Standalone host for testing the emulator without a DAW.
//!
//! `cargo run --release -p vxt-plugin --bin vxt-standalone -- --help`

use nih_plug::prelude::*;
use vxt_plugin::VxtEmulator;

fn main() {
    nih_export_standalone::<VxtEmulator>();
}
