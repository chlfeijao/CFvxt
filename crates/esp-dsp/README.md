# esp-dsp

A Rust port of the interpreter of the Roland ESP (TC170C140AF) effects DSP.

## Origin and licence

- Ported from [gearmulator](https://github.com/dsp56300/gearmulator), directory
  `source/ronaldo/custom_chips/esp`, commit `39caafa2c8ff1681d312a2991a919d8f35aa91ab`.
- Files ported: `esp_common.h`, `esp_runtime.h`, `esp_base.h`, `esp_interpreter.h`, and the
  interpreter branch of `esp.h`. Every source file carries its upstream reference and the
  `SPDX-License-Identifier: GPL-3.0-only` line.
- Licence: GPL-3.0-only (see `LICENSE`, a copy of the upstream licence text).
- Not ported: the native JIT kernels (`esp_jit*.h`), the background compile worker, and the
  `runSequential` scheduling used by upstream's native engine.

## Use

```rust
use esp_dsp::Esp19;

let mut esp = Esp19::new();            // 2^19 words of delay memory
esp.set_external_clock(true);
esp.write_pmem32(0, 0x0010_0000);      // program word, core 0
esp.write_gram(1234, 0x10);            // board input
esp.run_program(esp_dsp::FRAME_CLOCKS); // 768 clocks per sample
esp.sync();
let out = esp.read_gram(0x20);
for edge in esp.drain_dint_edges() {   // IRQ pin transitions, replay into the MCU
    let _ = edge;
}
```

Known upstream behaviour, kept on purpose: a frame with both cores output-cleared (2005 bits
5/6 = 60) takes a fast path that zeroes the accumulators, predicates and last multiplicand at
the end of the frame, while the full clock loop keeps computing them. The next frame that is not
output-cleared can therefore differ. `set_inhibit_fast_path(false)` selects the full loop.

Per sample: stage inputs (`write_gram` or `set_receive_input`), `run_program(clocks)`, `sync()`,
then read outputs and drain DINT edges. Host writes (`host_write`) are accepted between frames.

The delay-memory size is a const generic: `Esp0` (no ERAM), `Esp17`, `Esp18`, `Esp19`.

## Verification

- `cargo test`: the interpreter-path unit tests ported from upstream `unitTests()`.
- `examples/replay.rs` replays a scenario text file and prints a full state dump after every
  frame. The same format is produced by a C++17 reference that includes the upstream headers;
  the two outputs are compared byte for byte in a differential test kept outside this crate.

## Licence of this README

GPL-3.0-only, like the crate.
