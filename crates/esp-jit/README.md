# esp-jit

A native engine for [`esp-dsp`](../esp-dsp), the Rust port of the Roland ESP (TC170C140AF) effects-DSP
interpreter. A frame of both cores is compiled with Cranelift into one function, which runs the
frame's clock loop over the `esp-dsp` runtime image.

## Origin and licence

- Ported design from [gearmulator](https://github.com/dsp56300/gearmulator), directory
  `source/ronaldo/custom_chips/esp`, commit `39caafa2c8ff1681d312a2991a919d8f35aa91ab`:
  `esp_jit.h` (frame ABI), `esp_jit_emitter.h` and `esp_jit_backend.h` (code generator and kernel
  lifetime), `esp_core_program.h` and `esp_program.h` (program structure), and the dispatcher in
  `esp.h`. The Cranelift code here follows the frame and structure model of those files, not their
  asmjit back ends (`esp_jit_arm64.h`, `esp_jit_x86.h`).
- Licence: GPL-3.0-only (see `esp-dsp/LICENSE`). Every source file names the upstream files it ports.

## Use

```rust
use esp_jit::Dispatcher;

let mut chip: Dispatcher<19> = Dispatcher::new();   // native engine on
chip.set_external_clock(true);
chip.run_program(esp_dsp::FRAME_CLOCKS);            // compiles the program, runs the kernel
chip.sync();
```

`Dispatcher` derefs to `esp_dsp::Esp`, so host writes, GRAM staging and output reads are the
interpreter's API. `set_native(false)` runs every frame through the interpreter. `stats()` reports
kernel and interpreter frames, compiles, compile time, and the body count and code size of the last
kernel.

## Design

The kernel is generated for one decoded program: the 2 x 1024 program words as `esp-dsp` decodes
them. The loop runs cycle by cycle (`step_clock` of `esp-dsp`):

1. **Prelude.** Each core's next PC after a pending branch redirect, its run and stall decisions,
   coefficient publication (only when a next instruction owns a register write), the ERAM field of
   core 1 at its raw PC, the redirect and PC stores.
2. **Core 0.** Stall (GRAM arbitration), or dispatch to the instruction body at its PC.
3. **Core 1.** Dispatch to the instruction body at its PC.
4. **After.** Frame cycle, IRQ1 pulse edges.

Each distinct program word becomes one IR body with its operands baked in (opcode, memory operand,
constant, shift, coefficient byte, accumulator and replace flags). A `br_table` per core selects the
body by PC, so branches need no special code: the redirect is applied in the prelude and the body
only advances the PC.

### Baked and live

| Part | Where it lives | Notes |
| --- | --- | --- |
| Program words (opcode, operands, shifts, coefficient bytes) | baked into the kernel | any program-word change recompiles at the next frame |
| Coefficient registers (`mulcoeffs`), IRAM, GRAM, mailbox | runtime memory | read and written by the kernel |
| ERAM controller | runtime memory, stepped by `EramRuntime::clock` through a helper | idle cycles are counted inline, active ones call the helper |
| Core state (PCs, branch registers, pipelines, CMP predicates, accumulators, IRQ latches) | SSA variables for the whole frame | loaded at frame entry, stored at frame exit and around the interpreter helper |
| Conditional-branch flag (2003 bit 4), run flags, pulse edges, receive flag | per-call context | host configuration changes never recompile |

Configuration changes that leave the program alone do not recompile: `Esp::program_generation()`
changes only on program-word writes and `reset`, and the kernel is keyed by it.

The accumulator delay line is kept as a three-value shift register; the ring head is recomputed
from the head at frame entry and the number of pipeline steps when the state is stored.

### What runs in the interpreter

- Cycles 756 to 767 (the batched tail) and every cycle when a receive-input provider is installed:
  one call to `Esp::clock_once`, the interpreter's own step, with the state spilled before it and
  reloaded after.
- Frames without a DSP clock, and frames with output-cleared cores (2005 bits 5 and 6): the whole
  frame goes through `Esp::run_program`, which owns the output-cleared fast path.

### Compile policy

Synchronous: the first frame after a program change compiles the kernel and runs it. Upstream
settles for 64 frames before compiling (`esp_whole_core_test.cpp`); that policy is not implemented,
so a program that changes every frame compiles every frame.

## Verification

- `cargo test -p esp-jit`: `tests/whole_core.rs`, random programs (dense random words, so branches,
  ERAM fields, GRAM stalls and host tails all occur) and random host traffic, comparing the complete
  chip state of the kernel and the interpreter after every frame (24 seeds, both ERAM 2^19 and ERAM
  0), and after every DSP clock (two seeds, 2^19). Runs with the Cranelift verifier on in debug
  builds.
- `examples/replay.rs`: the scenario replay of `esp-dsp`, with the engine switch. `--interp` runs
  the interpreter only.
  `cargo run --release -p esp-jit --example replay -- <scenario> [--bench] [--interp]`

## Benchmarks

Machine: this Mac (arm64). Real V-Synth program (`real_after_23e9_*` scenarios, 1536 program words,
1000 frames), repeated 40 times, 30.7 M DSP clocks per run.

| Run | Interpreter | Kernel | Compile |
| --- | --- | --- | --- |
| ERAM 2^19 | 56.5 M clocks/s | 38.6 M clocks/s | 0.24 s (885 bodies, 388 KB code) |
| ERAM 0 | 72.5 M clocks/s | 41.4 M clocks/s | 0.29 s (885 bodies, 358 KB code) |

Uniform synthetic program (one `Mac` word everywhere, 4 bodies): interpreter 96.9 M, kernel 61 M
(78 M with the NOP-dispatch experiment; 61 M before the predicate fast path). The kernel is slower than the interpreter on both.

The target of 300 M clocks/s (about 3x real time, 33.9 M clocks/s per chip) is not met. Measured
causes, from timing-only experiments (not kept):

- Dispatch and bodies cost about half the time: replacing the `br_table` by a jump to the NOP body
  takes the real program from 40 M to 78 M clocks/s.
- The per-clock framework (prelude for two cores, ERAM idle check, idle bookkeeping) costs the rest.
- Code size: 885 bodies, 358 to 388 KB of machine code; the predicate and pipeline code is
  duplicated per body.

Reaching the target needs the upstream structure: a static schedule per (PC, timing context) node
(`esp_core_program.h`), not a per-clock dispatch, so that the common cycle is straight-line code with
no indirect jump, and ERAM commands lowered to their schedule rather than run through the controller
helper. Shared tail blocks would cut the code size.

## Known gaps

- Not verified: non-AArch64 targets (the code is portable Cranelift, but only this host was built and
  run).
- Receive-input frames run the interpreter clock per cycle, so they are no faster than the interpreter.
- No settling policy (see above).

## Licence of this README

GPL-3.0-only, like the crate.
