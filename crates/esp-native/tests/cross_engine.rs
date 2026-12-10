// SPDX-License-Identifier: GPL-3.0-only
//! The Rust interpreter and the native engine, from the same program and input stream, must agree
//! on the full state image: frame by frame for the reference program, at checkpoints for a corpus.
//! Kernel-eligible programs run on the kernel (checked through the statistics), and programs the
//! kernel cannot run exactly (`kernelHazard` in the shim) run on the lockstep interpreter.

use esp_dsp::Esp19;
use esp_native::{Compile, Engine, FRAME_CLOCKS, NativeEsp};

/// Frames per corpus program: the first 64 are interpreted settle frames, the rest may be kernel.
const CORPUS_FRAMES: u32 = 96;
const CORPUS_CHECKPOINTS: [u32; 6] = [0, 63, 64, 70, 80, 95];
/// Upstream keeps at most this many DINT edges per frame; the image carries no more.
const UPSTREAM_DINT_EDGES: usize = 8;

/// A 2048-word program aperture (core 0 then core 1) as (index, word) pairs.
type Program = Vec<(u16, u32)>;

/// Three words that cross the cores through GRAM slot 0x44 within one frame: core 0 stores it and
/// core 1 reads it back after the store. Found by delta-debugging the random program of
/// `native_kernel_matches_rust_on_random_program` (the kernel diverged at frame 64 on these).
const GRAM_HAZARD: [(u16, u32); 3] = [(653, 0x00a9_12bf), (655, 0x0c72_2d49), (1752, 0x0625_117c)];

/// How one program ran on both engines.
#[derive(Debug, Default)]
struct Outcome {
    /// Frames the native chip ran on a kernel.
    kernel_frames: u64,
    /// First checked frame whose images differ.
    mismatch: Option<u32>,
    /// Frame where the Rust port recorded more DINT edges than upstream can hold; the comparison
    /// stops there (a known difference of the port, not of the native layer).
    edge_overflow: Option<u32>,
}

fn lcg(seed: &mut u32) -> u32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    *seed
}

fn random_program(seed: &mut u32) -> Program {
    (0..2048u16).map(|i| (i, lcg(seed) & 0x0fff_ffff)).collect()
}

/// Random words, each replaced by zero with probability `zero_per_mille / 1000`.
fn sparse_program(seed: &mut u32, zero_per_mille: u32) -> Program {
    (0..2048u16)
        .map(|i| {
            let w = lcg(seed) & 0x0fff_ffff;
            (i, if lcg(seed) % 1000 < zero_per_mille { 0 } else { w })
        })
        .collect()
}

/// Random words with the opcode forced to MAC (0x00): no GRAM, MUL30 or special operation, so
/// nothing is shared between the cores and the kernel is eligible.
fn mac_program(seed: &mut u32) -> Program {
    (0..2048u16)
        .map(|i| {
            let w = lcg(seed) & 0x0fff_ffff;
            (i, w & !(0x7c << 16))
        })
        .collect()
}

/// The corpus member `n`: 500 sparse, 500 raw random and 1000 MAC-only programs, interleaved.
fn corpus_program(n: u32) -> Program {
    let mut seed = 0x2545_f491u32.wrapping_mul(n + 1);
    match n % 4 {
        0 => sparse_program(&mut seed, [900, 980, 995, 998][(n as usize / 4) % 4]),
        2 => random_program(&mut seed),
        _ => mac_program(&mut seed),
    }
}

/// Runs both engines on `program` with the same GRAM input stream and the board's per-frame DINT
/// drain. Images are compared at `checkpoints`.
fn run_pair(program: &[(u16, u32)], seed: u32, frames: u32, checkpoints: &[u32]) -> Outcome {
    run_pair_on(program, seed, frames, checkpoints, Engine::Native)
}

fn run_pair_on(program: &[(u16, u32)], seed: u32, frames: u32, checkpoints: &[u32], engine: Engine) -> Outcome {
    let mut seed = seed;
    let mut rust = Esp19::new();
    let mut native = NativeEsp::new(19, engine, Compile::Synchronous).expect("chip");
    rust.set_external_clock(true);
    native.set_external_clock(true);
    for &(i, w) in program {
        rust.write_pmem32(i, w);
        native.write_pmem32(i, w);
    }
    let mut out = Outcome::default();
    for frame in 0..frames {
        let k = (frame % 8) as u8;
        let v = (lcg(&mut seed) >> 8) as i32 & 0x00ff_ffff;
        rust.write_gram(v, 240 + 2 * k);
        native.write_gram(v, 240 + 2 * k);
        rust.run_program(FRAME_CLOCKS);
        rust.sync();
        native.run_frame(FRAME_CLOCKS);
        if rust.dint_edges().len() > UPSTREAM_DINT_EDGES {
            out.edge_overflow = Some(frame);
            break;
        }
        if checkpoints.contains(&frame) && rust.export_image() != native.export_image() {
            out.mismatch = Some(frame);
            break;
        }
        drop(rust.drain_dint_edges());
        native.drain_dint_edges();
    }
    out.kernel_frames = native.statistics().native;
    out
}

fn compare_frame_by_frame(engine: Engine) -> Option<u32> {
    let mut seed = 12345u32;
    let program = random_program(&mut seed);
    let mut rust = Esp19::new();
    let mut native = NativeEsp::new(19, engine, Compile::Synchronous).expect("chip");
    rust.set_external_clock(true);
    native.set_external_clock(true);
    for &(i, w) in &program {
        rust.write_pmem32(i, w);
        native.write_pmem32(i, w);
    }
    for frame in 0..300u32 {
        let k = (frame % 8) as u8;
        let v = (lcg(&mut seed) >> 8) as i32 & 0x00ff_ffff;
        rust.write_gram(v, 240 + 2 * k);
        native.write_gram(v, 240 + 2 * k);
        rust.run_program(FRAME_CLOCKS);
        rust.sync();
        native.run_frame(FRAME_CLOCKS);
        if rust.export_image() != native.export_image() {
            return Some(frame);
        }
        drop(rust.drain_dint_edges());
        native.drain_dint_edges();
    }
    None
}

/// The interpreter path of the native engine is the Rust interpreter, bit for bit.
#[test]
fn native_interpreter_matches_rust_frame_by_frame() {
    assert_eq!(compare_frame_by_frame(Engine::Interpreter), None);
}

/// A pseudo-random program (not a firmware program) with kernels enabled. It used to diverge at frame
/// 68, the first kernel frame; the gate now keeps it on the interpreter, so it must agree.
#[test]
fn native_kernel_matches_rust_on_random_program() {
    assert_eq!(compare_frame_by_frame(Engine::Native), None);
}

#[test]
fn starting_the_background_compiler_preserves_audio_and_state() {
    let program = mac_program(&mut 0x9e37_79b9);
    let mut reference = NativeEsp::new(19, Engine::Native, Compile::Synchronous).unwrap();
    let mut background = NativeEsp::new(19, Engine::Native, Compile::Synchronous).unwrap();
    for chip in [&mut reference, &mut background] {
        chip.set_external_clock(true);
        for &(offset, word) in &program {
            chip.write_pmem32(offset, word);
        }
    }
    assert!(background.enable_background_compile());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    for frame in 0.. {
        reference.write_gram(frame * 12345, 240);
        background.write_gram(frame * 12345, 240);
        reference.run_frame(FRAME_CLOCKS);
        background.run_frame(FRAME_CLOCKS);
        assert_eq!(reference.export_image(), background.export_image(), "frame {frame}");
        if frame >= 127 && background.statistics().native > 0 {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "no background kernel was installed");
    }
    assert!(reference.statistics().native > 0);
}

/// The cross-core GRAM hazard: kernel frames must not run for it, and the interpreter must agree.
#[test]
fn gram_cross_core_hazard_runs_on_the_interpreter() {
    let out = run_pair(&GRAM_HAZARD, 4242, CORPUS_FRAMES, &CORPUS_CHECKPOINTS);
    assert_eq!(out.mismatch, None);
    assert_eq!(out.kernel_frames, 0, "a cross-core GRAM program must not run a kernel");
}

/// Programs without any cross-core state run on the kernel and must agree with the interpreter.
#[test]
fn kernel_matches_rust_on_cross_core_free_programs() {
    let mut kernel_frames = 0;
    for n in 0..32u32 {
        let mut seed = 0x9e37_79b9 ^ n;
        let out = run_pair(&mac_program(&mut seed), n + 1, CORPUS_FRAMES, &CORPUS_CHECKPOINTS);
        assert_eq!(out.mismatch, None, "program {n}");
        kernel_frames += out.kernel_frames;
    }
    assert!(kernel_frames > 0, "the kernel never ran on a cross-core-free program");
}

/// Corpus of 2000 programs (see `corpus_program`), each run for 96 frames on both engines.
/// Zero divergence is required; programs whose Rust port exceeds the DINT edge limit are counted.
#[test]
fn random_corpus_has_no_divergence() {
    let (mut kernel_frames, mut kernel_programs, mut overflow) = (0u64, 0u32, 0u32);
    for n in 0..2000u32 {
        let out = run_pair(&corpus_program(n), n.wrapping_mul(7919) + 1, CORPUS_FRAMES, &CORPUS_CHECKPOINTS);
        assert_eq!(out.mismatch, None, "corpus program {n} diverges");
        kernel_frames += out.kernel_frames;
        kernel_programs += u32::from(out.kernel_frames > 0);
        overflow += u32::from(out.edge_overflow.is_some());
    }
    assert!(kernel_frames > 0, "no corpus program ran a kernel");
    eprintln!("corpus: 2000 programs, {kernel_programs} with kernel frames, {kernel_frames} kernel frames, {overflow} past the DINT edge limit");
}

/// Perturbed copies of a real program, read from the file named by `ESP_REAL_PROGRAM` (a scenario
/// with `P32 <index> <word>` lines). Firmware words are not stored in the repository, so without the
/// variable the test does nothing.
#[test]
fn real_program_perturbations_have_no_divergence() {
    let Ok(path) = std::env::var("ESP_REAL_PROGRAM") else {
        eprintln!("ESP_REAL_PROGRAM not set: skipped");
        return;
    };
    let text = std::fs::read_to_string(&path).expect("read ESP_REAL_PROGRAM");
    let base: Program = text
        .lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            (f.next() == Some("P32")).then(|| {
                let i = f.next().and_then(parse_num).expect("P32 index") as u16;
                let w = f.next().and_then(parse_num).expect("P32 word");
                (i, w)
            })
        })
        .collect();
    assert!(!base.is_empty(), "no P32 lines in {path}");
    let mut kernel_frames = 0u64;
    for n in 0..200u32 {
        let mut seed = 0x6a09_e667u32 ^ n;
        let mut program = base.clone();
        for _ in 0..1 + n % 8 {
            let at = lcg(&mut seed) as usize % program.len();
            program[at].1 = lcg(&mut seed) & 0x0fff_ffff;
        }
        let out = run_pair(&program, n + 1, CORPUS_FRAMES, &CORPUS_CHECKPOINTS);
        assert_eq!(out.mismatch, None, "perturbation {n} diverges");
        kernel_frames += out.kernel_frames;
    }
    eprintln!("real-program perturbations: 200 runs, {kernel_frames} kernel frames");
}

fn parse_num(s: &str) -> Option<u32> {
    match s.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => s.parse().ok(),
    }
}

#[test]
fn image_moves_between_engines() {
    let mut seed = 777u32;
    let mut rust = Esp19::new();
    rust.set_external_clock(true);
    for &(i, w) in &random_program(&mut seed) {
        rust.write_pmem32(i, w);
    }
    for _ in 0..40 {
        rust.run_program(FRAME_CLOCKS);
        rust.sync();
    }
    let image = rust.export_image();
    let mut native = NativeEsp::new(19, Engine::Native, Compile::Synchronous).expect("chip");
    native.import_image(&image).expect("import into native");
    assert!(native.export_image() == image, "native export differs from the image it imported");
    for _ in 0..40 {
        rust.run_program(FRAME_CLOCKS);
        rust.sync();
        native.run_frame(FRAME_CLOCKS);
    }
    assert!(rust.export_image() == native.export_image(), "continuation after import differs");
}

/// A word with opcode `op` (a multiple of four, bits 18..22 of the word), operand `mem` and low ten
/// bits `low` (coefficient byte and shift bits).
fn op_word(op: u32, mem: u32, low: u32) -> u32 {
    ((op & 0x7c) << 16) | ((mem & 0xff) << 10) | (low & 0x3ff)
}

/// Cross-core corpus member: words drawn from the forms that touch state the other core can see.
/// GRAM operands come from a small set so both cores collide on slots; coefficient reads (MUL30 and
/// control-6, any register index), coefficient writes (opcode 34, operands A0..AF), varOffset (control
/// 7), the mailbox (control 10) and branches (control 0..3 with random targets) are all frequent. With
/// `conditional` off, conditional branch forms are unconditional; with it on they may depend on data.
fn cross_core_program(seed: &mut u32) -> Program {
    (0..2048u16)
        .map(|i| {
            let pc = u32::from(i) % 1024;
            if pc >= 768 {
                return (i, 0);
            }
            let r = lcg(seed) % 100;
            let rnd = lcg(seed);
            let w = match r {
                0..=29 => {
                    let op = [0x20, 0x24, 0x28, 0x2c, 0x38, 0x3c][(rnd >> 3) as usize % 6];
                    op_word(op, (rnd >> 8) % 8, rnd)
                }
                30..=44 => op_word(0x30, rnd >> 8, rnd),
                45..=56 => op_word(0x34, 0xa0 | ((rnd >> 8) & 15), rnd),
                57..=64 => op_word(0x34, 0xc6 | (((rnd >> 8) & 3) << 4), rnd),
                65..=68 => op_word(0x34, 0xc7 | (((rnd >> 8) & 3) << 4), rnd),
                69..=71 => op_word(0x34, 0xca | (((rnd >> 8) & 3) << 4), rnd),
                72..=74 => op_word(0x34, 0xc3 | (((rnd >> 8) & 3) << 4), rnd),
                75..=77 => op_word(0x34, 0xc0 | ((rnd >> 8) % 3), rnd),
                78..=80 => op_word(0x34, [0xc4, 0xc5, 0xcb, 0xcc, 0xcd][(rnd >> 8) as usize % 5], rnd),
                81..=88 => rnd & 0x007f_ffff,
                89..=92 => 0,
                _ => op_word(0x00, rnd >> 8, rnd),
            };
            (i, w)
        })
        .collect()
}

/// One cross-core run: both engines get the same program, input stream and the host's conditional
/// branch flag (2003 bit 4). Images are compared at `checkpoints`.
fn run_cross(program: &[(u16, u32)], seed: u32, conditional: bool, checkpoints: &[u32]) -> (Outcome, String) {
    let mut seed = seed;
    let mut rust = Esp19::new();
    let mut native = NativeEsp::new(19, Engine::Native, Compile::Synchronous).expect("chip");
    rust.set_external_clock(true);
    native.set_external_clock(true);
    let flag = if conditional { 0x10 } else { 0x00 };
    rust.host_write(0x2003, flag);
    native.host_write(0x2003, flag);
    for &(i, w) in program {
        rust.write_pmem32(i, w);
        native.write_pmem32(i, w);
    }
    let mut out = Outcome::default();
    for frame in 0..CORPUS_FRAMES {
        let k = (frame % 8) as u8;
        let v = (lcg(&mut seed) >> 8) as i32 & 0x00ff_ffff;
        rust.write_gram(v, 240 + 2 * k);
        native.write_gram(v, 240 + 2 * k);
        rust.run_program(FRAME_CLOCKS);
        rust.sync();
        native.run_frame(FRAME_CLOCKS);
        if rust.dint_edges().len() > UPSTREAM_DINT_EDGES {
            out.edge_overflow = Some(frame);
            break;
        }
        if checkpoints.contains(&frame) && rust.export_image() != native.export_image() {
            out.mismatch = Some(frame);
            break;
        }
        drop(rust.drain_dint_edges());
        native.drain_dint_edges();
    }
    out.kernel_frames = native.statistics().native;
    (out, native.gate_report())
}

/// Filler word with no shared state (MAC, stores, nop), or an unconditional branch.
fn filler_word(rnd: u32) -> u32 {
    match (rnd >> 4) % 20 {
        0..=5 => op_word(0x00, rnd >> 8, rnd),
        6 => op_word(0x40, rnd >> 8, rnd),
        7 => op_word(0x58, rnd >> 8, rnd),
        8..=9 => 0,
        10 => op_word(0x34, 0xc3, rnd),
        _ => op_word(0x08, rnd >> 8, rnd),
    }
}

/// Phased cross-core member, both directions of dependence in a fixed order. Core 1 produces early
/// (up to `split`): GRAM slots 64..67, coefficient registers 0..2, varOffset. Core 0 consumes those late
/// (after `split + gap`), reading slots 64..67 and registers 0..2 and 6. Core 1 also reads, early,
/// what core 0 produces late (slots 0..3, registers 3..5), so core-major, which runs core 1 first, sees
/// the same values as lockstep. Core 0 produces late. Private GRAM slots (128..255) are used by both
/// cores in both windows, so GRAM stalls occur without sharing. Branches shift the schedule, and the
/// gap is the margin. With `perturb`, a few core 0 slot writes are moved into the early window, so the
/// rule must reject those programs.
fn phased_program(seed: &mut u32, perturb: bool) -> Program {
    let split = 60 + lcg(seed) % 340;
    let late = split + lcg(seed) % 48;
    let moved: Vec<u16> = (0..if perturb { 6 } else { 0 }).map(|_| (lcg(seed) % split) as u16).collect();
    (0..2048u16)
        .map(|i| {
            let pc = u32::from(i) % 1024;
            let core = u32::from(i) / 1024;
            if pc >= 768 {
                return (i, 0);
            }
            let rnd = lcg(seed);
            let k = (rnd >> 4) % 4;
            let private = 128 + 64 * core + (rnd >> 6) % 64;
            let gram_store = [0x28, 0x2c, 0x38, 0x3c][(rnd >> 3) as usize % 4];
            let gram_load = [0x20, 0x24][(rnd >> 3) as usize % 2];
            let w = if perturb && core == 0 && moved.contains(&(pc as u16)) {
                op_word(0x28, k, rnd)
            } else if pc < split && core == 1 {
                match (rnd >> 8) % 100 {
                    0..=14 => op_word(gram_store, 64 + k, rnd),
                    15..=24 => op_word(gram_load, k, rnd),
                    25..=34 => op_word(0x34, 0xa0 | ((k % 3) << 1), rnd),
                    35..=44 => op_word(0x30, rnd >> 8, ((3 + k % 3) << 5) | (rnd & 31)),
                    45..=47 => op_word(0x34, 0xc7 | (((rnd >> 8) & 3) << 4), rnd),
                    48..=60 => op_word(gram_store, private, rnd),
                    _ => filler_word(rnd),
                }
            } else if pc < split {
                match (rnd >> 8) % 100 {
                    0..=24 => op_word(gram_store, private, rnd),
                    _ => filler_word(rnd),
                }
            } else if pc < late {
                match (rnd >> 8) % 100 {
                    0..=29 => op_word(gram_store, private, rnd),
                    _ => filler_word(rnd),
                }
            } else if core == 0 {
                match (rnd >> 8) % 100 {
                    0..=14 => op_word(gram_store, k, rnd),
                    15..=24 => op_word(0x34, 0xa0 | ((3 + k % 3) << 1), rnd),
                    25..=44 => op_word(gram_load, 64 + k, rnd),
                    45..=64 => {
                        let idx = [0, 1, 2, 6][(rnd >> 6) as usize % 4];
                        op_word(0x30, rnd >> 8, (idx << 5) | (rnd & 31))
                    }
                    65..=69 => {
                        let idx = [0, 1, 2, 6][(rnd >> 6) as usize % 4];
                        op_word(0x34, 0xc6 | (((rnd >> 8) & 3) << 4), (idx << 5) | (rnd & 31))
                    }
                    70..=72 => op_word(0x34, 0xca, rnd),
                    73..=84 => op_word(gram_store, private, rnd),
                    _ => filler_word(rnd),
                }
            } else {
                filler_word(rnd)
            };
            (i, w)
        })
        .collect()
}

/// The cross-core corpus: every program is run for 96 frames, compared with the interpreter every
/// eight frames, with the conditional-branch flag alternating. Families: random cross-core words (n % 4
/// = 0), phased producers and consumers (1, 2), and phased with perturbed consumers (3). Zero divergence
/// is required. The count of programs the rule accepts, per family, and the kernel frames are printed.
/// `ESP_NATIVE_GATE=off` (the gate bypassed) is the negative control: it must diverge on this corpus.
#[test]
fn cross_core_corpus_has_no_divergence() {
    let count: u32 = std::env::var("ESP_CROSS_CORE_PROGRAMS").ok().and_then(|v| v.parse().ok()).unwrap_or(2400);
    let checkpoints: Vec<u32> = (0..CORPUS_FRAMES).step_by(8).chain([CORPUS_FRAMES - 1]).collect();
    let mut kernel_frames = 0u64;
    let mut kernel_programs = 0u32;
    let mut accepted = [0u32; 3];
    let mut families = [0u32; 3];
    let mut diverged = Vec::new();
    for n in 0..count {
        let mut seed = 0x243f_6a88u32 ^ n.wrapping_mul(0x9e37_79b9);
        let family = match n % 4 {
            0 => 0,
            1 | 2 => 1,
            _ => 2,
        };
        let program = match family {
            0 => cross_core_program(&mut seed),
            1 => phased_program(&mut seed, false),
            _ => phased_program(&mut seed, true),
        };
        let conditional = n % 2 == 1;
        let (out, report) = run_cross(&program, n.wrapping_mul(104_729) + 3, conditional, &checkpoints);
        families[family] += 1;
        if out.mismatch.is_some() {
            diverged.push(n);
        }
        accepted[family] += u32::from(report.contains("rule holds"));
        kernel_frames += out.kernel_frames;
        kernel_programs += u32::from(out.kernel_frames > 0);
    }
    eprintln!(
        "cross-core corpus: {count} programs (random {}, phased {}, perturbed {}), accepted by the rule {} / {} / {}, \
         {kernel_programs} ran kernel frames ({kernel_frames} frames), {} diverged",
        families[0], families[1], families[2], accepted[0], accepted[1], accepted[2], diverged.len()
    );
    assert!(diverged.is_empty(), "cross-core programs diverge from the interpreter: {diverged:?}");
    assert!(kernel_frames > 0, "no cross-core program ran a kernel frame");
}

/// Forward conditional branches written over `base` in both cores: control sub 0..2 (taken or not by
/// data when the flag is on), with the odd sub 3 (always taken), at least three words apart, with
/// targets 3..26 words ahead. This is the shape the static branch rule accepts (README "Kernel gate"),
/// so the rule decides which of these programs run kernels, depending on what the base shares.
fn with_forward_branches(seed: &mut u32, base: &mut Program) {
    // Remove the base's own branch words (opcode 34, control 0..3): their random targets would break
    // the forward shape, and the families below are meant to differ only in sharing.
    for (_, w) in base.iter_mut() {
        let is_branch = (*w >> 16) & 0x7c == 0x34 && ((*w >> 10) & 0xff) >= 0xc0 && ((*w >> 10) & 0xf) <= 3;
        if is_branch {
            *w &= !(0x7c << 16);
        }
    }
    for core in 0..2u32 {
        let mut pc = 0u32;
        while pc + 30 < 768 {
            let rnd = lcg(seed);
            if rnd % 128 == 0 {
                let sub = if (rnd >> 8) % 10 == 0 { 3 } else { (rnd >> 12) % 3 };
                let target = pc + 3 + (rnd >> 16) % 24;
                base[(core * 1024 + pc) as usize].1 = op_word(0x34, 0xc0 | sub, target);
                pc += 3;
            } else {
                pc += 1;
            }
        }
    }
}

/// Forward-branch corpus: 1800 programs in three families, each run for 96 frames with the conditional
/// flag on (the schedule depends on data), compared with the interpreter at the usual checkpoints. Family
/// 0 shares no state between the cores (filler words), family 1 is the phased producer/consumer program
/// (the rule holds when the ordering holds), family 2 is the perturbed one (the rule must reject it).
/// Zero divergence is required, and the rule must accept some programs and run kernel frames on them.
/// `ESP_NATIVE_GATE=off` is the negative control: the schedule-sensitive families must diverge.
#[test]
fn forward_branch_corpus_has_no_divergence() {
    let count: u32 = std::env::var("ESP_BRANCH_PROGRAMS").ok().and_then(|v| v.parse().ok()).unwrap_or(1800);
    let checkpoints: Vec<u32> = (0..CORPUS_FRAMES).step_by(8).chain([CORPUS_FRAMES - 1]).collect();
    let mut kernel_frames = 0u64;
    let mut kernel_programs = 0u32;
    let mut accepted = [0u32; 3];
    let mut families = [0u32; 3];
    let mut diverged = Vec::new();
    for n in 0..count {
        let mut seed = 0x7f4a_7c15u32 ^ n.wrapping_mul(0x9e37_79b9);
        let family = (n % 3) as usize;
        let mut program = match family {
            0 => mac_program(&mut seed),
            1 => phased_program(&mut seed, false),
            _ => phased_program(&mut seed, true),
        };
        with_forward_branches(&mut seed, &mut program);
        let (out, report) = run_cross(&program, n.wrapping_mul(15_485_863) + 5, true, &checkpoints);
        families[family] += 1;
        if out.mismatch.is_some() {
            diverged.push(n);
        }
        accepted[family] += u32::from(report.contains("static order rule holds"));
        kernel_frames += out.kernel_frames;
        kernel_programs += u32::from(out.kernel_frames > 0);
    }
    eprintln!(
        "forward-branch corpus: {count} programs (no shared state {}, phased {}, perturbed {}), accepted by the \
         static rule {} / {} / {}, {kernel_programs} ran kernel frames ({kernel_frames} frames), {} diverged",
        families[0], families[1], families[2], accepted[0], accepted[1], accepted[2], diverged.len()
    );
    assert!(diverged.is_empty(), "forward-branch programs diverge from the interpreter: {diverged:?}");
    assert!(accepted.iter().sum::<u32>() > 0, "the static rule accepted no forward-branch program");
    assert!(kernel_frames > 0, "no forward-branch program ran a kernel frame");
}
