// SPDX-License-Identifier: GPL-3.0-only
//! Native side of the differential check: replays a scenario on `esp_native::NativeEsp`
//! (the C++ dispatcher with its asmjit kernels, synchronous compile) and prints the full
//! state dump of every frame. Its output must equal `replay_rust`'s byte for byte.
//!
//! ```text
//! cargo run --release -p esp-native --example replay_native -- <scenario>
//! ```

#[path = "common/mod.rs"]
mod common;

use std::io::{self, BufWriter};
use std::process::ExitCode;

use common::Chip;
use esp_native::{Compile, Engine, NativeEsp};

impl Chip for NativeEsp {
    fn reset(&mut self) {
        NativeEsp::reset(self);
    }
    fn host_write(&mut self, address: u32, value: u8) {
        NativeEsp::host_write(self, address, value);
    }
    fn host_read(&self, address: u32) -> u8 {
        NativeEsp::host_read(self, address)
    }
    fn write_pmem(&mut self, byte_address: u16, value: u8) {
        NativeEsp::write_pmem(self, byte_address, value);
    }
    fn write_pmem32(&mut self, word_index: u16, value: u32) {
        NativeEsp::write_pmem32(self, word_index, value);
    }
    fn write_gram(&mut self, value: i32, offset: u8) {
        NativeEsp::write_gram(self, value, offset);
    }
    fn write_iram(&mut self, core: usize, value: i32, offset: u8) {
        NativeEsp::write_iram(self, core as u32, value, offset);
    }
    fn set_external_clock(&mut self, present: bool) {
        NativeEsp::set_external_clock(self, present);
    }
    fn set_dint_frame_cycles(&mut self, cycles: u32) {
        NativeEsp::set_dint_frame_cycles(self, cycles);
    }
    fn set_eram_compression(&mut self, compress: bool) {
        NativeEsp::set_eram_compression(self, compress);
    }
    fn set_inhibit_fast_path(&mut self, enable: bool) {
        NativeEsp::set_inhibit_fast_path(self, enable);
    }
    fn set_receive_input(&mut self, input: Box<dyn FnMut(u8) -> i32 + Send>) {
        NativeEsp::set_receive_input(self, input);
    }
    fn clear_receive_input(&mut self) {
        NativeEsp::clear_receive_input(self);
    }
    fn run_program(&mut self, clocks: u32) {
        NativeEsp::run_program(self, clocks);
    }
    fn sync(&mut self) {
        NativeEsp::sync(self);
    }
    fn drain_dint_edges(&mut self) {
        let _ = NativeEsp::drain_dint_edges(self);
    }
    fn dump(&self, frame: u32, clocks: u32) -> String {
        NativeEsp::dump_state(self, frame, clocks)
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let Some(path) = args.get(1) else {
        eprintln!("usage: replay_native <scenario>");
        return ExitCode::from(2);
    };
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            return ExitCode::from(2);
        }
    };
    let lines: Vec<&str> = text.lines().collect();
    let Some(lg2) = common::scenario_lg2(&lines) else {
        eprintln!("scenario must start with ERAM 0|17|18|19");
        return ExitCode::from(2);
    };
    // Synchronous compile: the kernel for a frame is in place before that frame runs, so the
    // run does not depend on thread timing.
    let mut chip = match NativeEsp::new(lg2, Engine::Native, Compile::Synchronous) {
        Ok(chip) => chip,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let mut out = BufWriter::new(io::stdout().lock());
    match common::replay(&mut chip, &lines, &mut out) {
        Ok(()) => {
            let s = chip.statistics();
            eprintln!(
                "stats interpreted={} native={} compiles={} adopted={} failed={}",
                s.interpreted, s.native, s.compiles, s.adopted, s.failed
            );
            eprintln!("gate {}", chip.gate_report());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}
