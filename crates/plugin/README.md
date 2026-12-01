# VXT Emulator (plugin)

An instrument plugin (CLAP and VST3, plus a standalone for testing) that runs **your own** V-Synth XT
OS package in the emulator engine (`crates/engine`, crate `vxt-engine`) and plays its sound through
the host. No Roland firmware, data or artwork is included in this repository or in the bundles.

This folder is its own Cargo workspace (see "Why a separate workspace" below).

## Requirements

- macOS on Apple silicon (other platforms: the code is portable, but only macOS is built and tested)
- Rust 1.97 or newer
- Your V-Synth XT OS package, the ZIP file (for example `VSYNTHXTv202.zip`), which you have legally obtained

## Build

From this folder (`crates/plugin`):

```sh
cargo build --release                  # library, standalone binary
cargo test                             # unit tests (no package needed)
cargo xtask bundle vxt-plugin --release
```

The bundles are written to `target/bundled/`:

- `target/bundled/VXT Emulator.vst3`
- `target/bundled/VXT Emulator.clap`

## Install

Copy the bundles to the plugin folders (not done by the build):

```sh
cp -R "target/bundled/VXT Emulator.vst3" ~/Library/Audio/Plug-Ins/VST3/
cp -R "target/bundled/VXT Emulator.clap" ~/Library/Audio/Plug-Ins/CLAP/
```

Rescan plugins in your DAW afterwards.

## Tell the plugin where your package is

The package path is looked up in this order:

1. The plugin's persisted state (`package-path`). The editor's "Choose package..." button sets it and
   restarts the engine on the new package.
2. The environment variable `VXT_PACKAGE`, for example `export VXT_PACKAGE=/path/to/VSYNTHXTv202.zip`.
   Note that a DAW started from the Dock does not inherit shell variables; use the config file for that.
3. The config file `~/Library/Application Support/VXT Emulator/config.txt` containing one line:

   ```text
   package = /path/to/VSYNTHXTv202.zip
   ```

Boot snapshots are cached in `~/Library/Application Support/VXT Emulator/cache/`. The file name is the
SHA-256 of the ZIP and the snapshot format version, so a different package gets its own snapshot.
Nothing from the package is written anywhere else.

## Standalone (no DAW)

```sh
VXT_PACKAGE=/path/to/VSYNTHXTv202.zip target/release/vxt-standalone
target/release/vxt-standalone --help    # audio and MIDI backend options
```

The standalone needs an audio device. The `--backend dummy` option runs without one, which is
useful to check start-up and logging only.

## Behaviour

- The engine starts when the host initialises the plugin. The first start boots the package to the
  play screen (about 46 to 51 s on the development machine) and writes the snapshot; later starts
  load it (about 0.3 s).
- The plugin is silent until the engine has queued about one second of audio.
- Latency reported to the host: about 93 ms (4096 frames at 44.1 kHz) plus the resampler's delay.
  MIDI is applied at the engine's current position, so it is not sample-accurate within a host
  buffer; it takes effect about one fill's worth of audio later than the note's position in the
  buffer.
- The first note played in each process takes about 2 s to sound, while the emulated CPU JIT-compiles
  the code path that the note uses. This happens once per process. The JIT cache is not saved.
- MIDI in: note on/off, poly and channel pressure, CC, pitch bend and program change, on channel 1 to 16.
- MIDI is never dropped on the plugin side. `process()` queues every message in `midi::Relay`, a
  pre-sized FIFO on the audio thread, and hands it to the engine port in order. When the engine refuses
  a message (its queue is full, or no engine is running yet) the message waits for the next block.
  The relay tracks which notes are held per channel. When the engine is replaced, or the relay
  overflows (16384 messages, which only happens if the engine is stuck), it sends a note-off for every
  held note, so a note cannot latch. The audio thread never waits for the lifecycle or the GUI thread:
  a new engine port is handed over through `Hub::exchange_audio` (a `try_lock`), and the port the
  audio thread gives up is dropped on the lifecycle thread. The engine's MIDI queue holds 8192 messages.
- Audio out: stereo. The host sample rate is converted from 44.1 kHz with `rubato` (cubic polynomial).

## Vendored baseview and egui-baseview (macOS OpenGL fix)

The editor's window comes from `baseview` and its egui backend `egui-baseview`. On macOS their OpenGL
code made its own context current and then cleared the current context (`clearCurrentContext`) after
each frame, and dropped the window's GL objects in whatever context was current at the time. VCV Rack
draws its interface with OpenGL on the same thread, so after the editor was closed VCV's text and menus
disappeared.

This folder patches both crates with `[patch]` entries that point at copies in `vendor/`:

- `vendor/baseview` is `RustAudio/baseview` at `9a0b42c09d712777b2edb4c5e0cb6baf21e988f0`, the revision
  `Cargo.lock` uses for `egui-baseview` and `nih_plug_egui`. `Cargo.lock` also lists the revision
  `579130ecb4f9f315ae52190af42f0ea46aeaa4a2` for nih-plug's standalone wrapper; the `[patch]` replaces
  that one too, so `cargo tree -i baseview` shows a single package, the vendored copy.
- `vendor/egui-baseview` is `BillyDM/egui-baseview` at `ec70c3fe6b2f070dcacbc22924431edbe24bd1c0`.

Both copies come from the cargo git checkouts at the revisions in `Cargo.lock`, with `.git` and `.github`
removed. Their licence files are kept (`vendor/baseview/LICENSE-APACHE`, `vendor/baseview/LICENSE-MIT`,
`vendor/egui-baseview/LICENSE`). I searched upstream for an existing fix and found none.

Changes (search for "Patched in by vxt-plugin" or "vxt-plugin" in `vendor/`):

- `vendor/baseview/src/gl/macos.rs`: `GlContext::make_current` saves the CGL context that is current
  (`CGLGetCurrentContext`) before making its own current. `make_not_current` restores that saved context
  (`CGLSetCurrentContext`) instead of clearing the current context. `Drop` restores the saved context
  first if its own context is still current, so a released context never stays current.
- `vendor/baseview/src/macos/window.rs` and `view.rs`: `WindowInner::close` now emits
  `WindowEvent::WillClose` to the handler before it tears the window down. Before this, only a close
  from the window's close button did. The handler is called only if it is not already borrowed.
- `vendor/egui-baseview/src/window.rs`: handles `WillClose` by calling `Renderer::destroy`.
- `vendor/egui-baseview/src/renderer/opengl/renderer.rs`: `Renderer::destroy` deletes the painter's GL
  objects while the window's own context is current, then restores the previous one. The painter is
  no longer dropped on whatever context the host has current. If `destroy` never ran, the painter's
  objects are leaked (they are freed with the NSOpenGLContext) rather than deleted in a foreign context.
- `Cargo.toml`: `[patch]` entries, and `vendor/*` excluded from the workspace.

Not verified in VCV (the user's check): that VCV's interface survives the editor being closed and
reopened. The standalone opens and runs without errors (`--backend dummy`); a window open and close
through the GUI was not automated.

## Why a separate workspace

nih-plug's `standalone` feature pulls in `midir` 0.9, which links `alsa` 0.7. The `poc` frontend in
the main emu workspace uses `cpal` 0.18, which links `alsa` 0.9. Cargo refuses to resolve two packages
that link the same native library, so the two cannot share one workspace. This folder has its own
`Cargo.lock` and `target/`.

The bundler in `nih_plug_xtask` finds the workspace root by walking up to the outermost `Cargo.toml`,
which here would be the emu workspace. `xtask/` therefore calls `nih_plug_xtask::build` and `bundle`
directly from this folder.

## Panel skin

The window is the V-Synth XT front panel from the UI handoff (`synth-rs-ui-handoff`), drawn from its
pre-rendered sprites (route A). The geometry and the draw order are in `src/skin/layout.rs`, a copy of
the handoff's `spec/layout.json`; `src/skin/mod.rs` paints them with egui. The window is 1040 x 606 px.

- `assets/skin/1x` and `assets/skin/2x`: the sprites from the handoff, with the background relabelled for
  this panel (the handoff's background carries another synth's key labels). Rendered with headless Chrome
  from the handoff's `reference/panel.html`, with the labels changed in a copy of that file.
- `assets/fonts`: JetBrains Mono Medium (the live readouts) and Roboto Condensed Regular and Bold. Only
  JetBrains Mono is embedded; Roboto is kept for route B, where the labels are drawn, not baked.
- The placeholder screen photo of the handoff is not in this crate.

Key map, panel rows left to right:

- MODE, MENU, FUNC, TRANSFORM (page keys, lit while held)
- EXIT, ENTER, UP, DOWN
- LEFT, PANIC (all notes off), RIGHT, BANK (opens the BANK popover: BANK down and up, NUM 1 to 10)
- DEC, INC; SETUP (the small key by the status strip, opens the SETUP popover: package, backlight colour,
  engine numbers, analog channels)

Encoders 1 to 8 (a 4 x 2 grid above the key rows, numbered row by row) are edit knobs 1 to 8, the VALUE
wheel is the value dial. The status strip shows BOOTING,
LOADING, READY (green, red when there are dropouts) or ERROR, with the speed, dropouts and latency.

## Licences of bundled assets

- JetBrains Mono (`assets/fonts/JetBrainsMono-Medium.ttf`): Copyright 2020 The JetBrains Mono Project
  Authors. SIL Open Font License 1.1, text in `assets/fonts/OFL-JetBrainsMono.txt`.
- Roboto Condensed (`assets/fonts/RobotoCondensed-Regular.ttf`, `RobotoCondensed-Bold.ttf`): Copyright 2011
  Google Inc. SIL Open Font License 1.1, text in `assets/fonts/OFL-RobotoCondensed.txt`.
- The sprites and the relabelled background are derived from the UI handoff package for this project.

## Known limits (phase 1)

- The page keys MODE, MENU, FUNC and TRANSFORM light only while held: the panel's LED packets are not
  decoded yet, so the active page is not shown. The LCD shows a loading screen (the engine's state, the boot percentage, and what to do after an error or
with no package) until the engine is ready and its first picture has arrived.
  The analog channels are a collapsed slider section under SETUP. The LCD's crosshair of the old window
  is gone with the new panel. Parameters: the backlight colour (saved in the plugin state).
- DAW loading and audio have not been tested in a DAW. The standalone and the bundle layout were checked
  locally; the user should test in their DAW.
- Only macOS arm64 is built and measured.
- Long stalls in the emulated machine (50 to 120 ms, and once about 1 s at start-up) can still cause
  silence; the fill target trades latency for robustness (`Options::target_fill_frames`).
