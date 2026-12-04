# Card RANDOM (VC-1 / VC-2) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** RANDOM, AMOUNT and UNDO on the VC-1 and VC-2 HOME pages, rolling the card's parameters as block DT1 writes (VC-2 in two passes: types, readback, values), muted while they land.

**Architecture:** A card roll table over the existing `Param`s (`card/random.rs`), a small run state machine on `CardUiState` (`card/random_run.rs`) that reuses the V-Synth mute actions, and the HOME controls drawn by one helper shared with the V-Synth HOME row.

**Tech Stack:** Rust 2024, nih-plug, egui 0.31; engine crate `vxt-engine` (`card_sysex`, `CardImage`).

**Spec:** `docs/superpowers/specs/2026-12-04-card-random-design.md`

## Global Constraints

- No Claude/AI attribution anywhere (code, comments, docs, commits).
- No Roland data, firmware, patch or wave names in code or tests: synthetic values only.
- Do NOT commit or push. Do not spawn subagents.
- `crates/plugin` is its own cargo workspace: run cargo from `crates/plugin`. Do not touch `crates/engine`.
- Idiomatic Rust 2024; no `unwrap` outside tests; comments only where they explain why.
- `cargo clippy --lib --tests` from `crates/plugin`: no NEW warnings in the lines you touch.
- Firmware tests are env-gated: skip with an `eprintln!` when `VSYNTH_XT_ZIP` is unset; run them with
  `--release`, `VSYNTH_XT_ZIP=<path to the OS ZIP>`,
  `VSYNTH_XT_CACHE=<scratch dir>/vxtcache`.
- The V-Synth editor's behaviour and look must not change.

## Review Focus

- Bytes between rolled parameters (names, unlisted bytes) must be resent unchanged: a message never
  carries a byte the base image does not hold at that offset unless the target changes it.
- A roll must never move an excluded parameter, and every `Cont` entry must land inside its safe range
  even when the current value is outside it.
- On the VC-2, the value pass must be built from the readback after the type pass, not from the
  pre-roll image (the type change reset bytes the card now holds differently).
- A program change while a run is in progress must not change the shown program number nor send
  anything; a program change drops the undo snapshot.
- An engine image that arrives during a run must not overwrite `local`; after the run `local` must
  re-read the engine image even if its generation was seen during the run.

---

### Task 1: Shared HOME controls helper

**Files:**
- Modify: `crates/plugin/src/native_ui/kit.rs` (add the helper next to `amount_slider`)
- Modify: `crates/plugin/src/native_ui/page_home.rs:484-527` (`random_row` uses the helper)

**Interfaces:**
- Produces:
  ```rust
  /// What the RANDOM/UNDO row shows.
  pub(crate) struct RandomControls<'a> {
      pub caption: &'a str,        // "RANDOM" or the progress caption
      pub fraction: Option<f32>,   // Some while a run is in progress: the 2 px ACCENT bar
      pub muted: bool,             // the MUTED tag 20 px above RANDOM
      pub can_roll: bool,
      pub can_undo: bool,
  }
  /// The AMOUNT label and slider, RANDOM (112 px) and UNDO (48 px) ending at `right`, centred on `cy`.
  /// Widget ids are `"{id}_amount"`, `"{id}_random"`, `"{id}_undo"`. Returns (RANDOM clicked, UNDO clicked).
  pub(crate) fn random_controls(ui: &mut egui::Ui, id: &str, x: f32, right: f32, cy: f32, amount: &mut f32, c: &RandomControls<'_>) -> (bool, bool)
  ```
  The slider's default/reset value is `crate::native_ui::random::AMOUNT_DEFAULT`.

- [ ] **Step 1:** Move the drawing of `page_home::random_row` (label, slider, MUTED tag, buttons, bar) into `kit::random_controls` unchanged in geometry and colours; `random_row` keeps `progress_label`, `roll_seed` and the state calls and passes `id = "home"`. Keep the V-Synth ids exactly: the slider id was `ui.id().with("home_amount")`, the buttons `"home_random"` / `"home_undo"`.
- [ ] **Step 2:** Run `cargo test --lib` — all pass.
- [ ] **Step 3:** Render the V-Synth previews and compare them byte for byte with the ones rendered before the change:
  `NATIVE_UI_OUT=<scratch dir>/hd-after cargo test --lib render_native_ui_previews -- --ignored`, then
  `cmp` each `native_ui_home*.png` against `<scratch dir>/cardprev/hd/`. Expected: identical. If not identical, report the differing files.

### Task 2: Card roll table, roll and block messages

**Files:**
- Create: `crates/plugin/src/native_ui/card/random.rs` (declare `pub(crate) mod random;` in `card/mod.rs`)
- Modify: `crates/plugin/src/native_ui/card/vc2/mod.rs:20` — `mod params;` → `pub(crate) mod params;`

**Interfaces:**
- Consumes: `card::Param` (`offset`, `min`, `max`, `.at()`), `vc1::params`, `vc2::params`,
  `crate::native_ui::random::Rng` (`pick`, `unit`), `vxt_engine::card_sysex::{self, Model}`
  (`dt1`, `address_of`, `blocks`, `image_len`).
- Produces:
  ```rust
  pub(crate) enum Kind { Cont { lo: u8, hi: u8 }, Choice }
  pub(crate) struct Entry { pub param: Param /* absolute offset */, pub kind: Kind, pub is_type: bool }
  pub(crate) fn table(model: Model) -> Vec<Entry>
  pub(crate) fn type_offsets(model: Model) -> Vec<usize>          // VC-1: empty; VC-2: algorithm, MFX, chorus, reverb type
  pub(crate) fn roll(model: Model, current: &[u8], amount: f32, rng: &mut Rng) -> Vec<u8>
  pub(crate) fn block_messages(model: Model, base: &[u8], target: &[u8]) -> Vec<Vec<u8>>
  pub(crate) const MAX_BLOCK: usize = 128;
  ```

**The roll** (same formula as `native_ui::random::next_value`): for each entry in table order,
`Cont { lo, hi }`: `t = lo + rng.pick(hi - lo + 1)`, `new = round(cur + amount·(t − cur))` clamped to
`lo..=hi`; `Choice`: if `rng.unit() < amount / 2` then `param.min + rng.pick(max − min + 1)`, else
unchanged. `amount` is clamped to `0.0..=1.0`; NaN or `<= 0` returns `current` unchanged. Only table
offsets change.

**The table.** `C` = `Cont` over the param's own `min..=max`; `C a..b` = `Cont { lo: a, hi: b }`;
`X` = `Choice`; `T` = `Choice` with `is_type: true`. Anything not listed is never rolled.

VC-1, each partial (`P_*` at `partial_base(tone, partial)` for tone 0..2, partial 0..2):
`P_COARSE C 24..48`, `P_FINE C 40..60`, `P_LFO_MODE X`, `P_ENV_MODE X`, `P_BENDER_MODE X`, `P_WAVE X`,
`P_PCM X`, `P_PW C`, `P_PW_VELO C`, `P_PW_LFO_SEL X`, `P_PW_LFO_DEPTH C`, `P_PW_AFT C`,
`P_CUTOFF C 25..100`, `P_RESO C 0..24`, `P_TVF_KF X`, `P_TVF_BIAS_PT C`, `P_TVF_BIAS_LV C`,
`P_TVF_ENV_DEPTH C`, `P_TVF_ENV_VELO C`, `P_TVF_DEPTH_KF C`, `P_TVF_TIME_KF C`, `P_TVF_T[0..5] C`,
`P_TVF_L[0..3] C`, `P_TVF_SUSTAIN C`, `P_TVF_END X`, `P_TVF_LFO_SEL X`, `P_TVF_LFO_DEPTH C`,
`P_TVF_AFT C`, `P_LEVEL C 60..100`, `P_VELO C 40..80`, `P_TVA_BIAS_PT C`, `P_TVA_BIAS_LV C`,
`P_TVA_T[0] C 0..70`, `P_TVA_T[1..5] C`, `P_TVA_L[0..3] C 40..100`, `P_TVA_SUSTAIN C 40..100`,
`P_TVA_VELO_FOLLOW C`, `P_TVA_TIME_KF C`, `P_TVA_LFO_SEL X`, `P_TVA_LFO_DEPTH C`, `P_TVA_AFT C`.
Never: `P_KEYFOLLOW`, `P_TVA_END`.

VC-1, each tone's common block (`C_*` at `common_base(tone)`):
`C_STRUCTURE X`, `C_PENV_VELO X`, `C_PENV_TIME_KF C`, `C_PENV_T[0..4] C`, `C_PENV_L[0..3] C 35..65`,
`C_PITCH_LFO_DEPTH C`, `C_LEVER C`, `C_AFT C`, `C_LFO_WAVE[0..3] X`, `C_LFO_RATE[0..3] C`,
`C_LFO_DELAY[0..3] C`, `C_LFO_SYNC[0..3] X`, `C_EQ_LOW_FREQ X`, `C_EQ_LOW_GAIN C 6..18`,
`C_EQ_HIGH_FREQ X`, `C_EQ_HIGH_Q X`, `C_EQ_HIGH_GAIN C 6..18`, `C_CHORUS_TYPE X`, `C_CHORUS_RATE C`,
`C_CHORUS_DEPTH C`, `C_CHORUS_BALANCE C`, `C_PARTIAL_BALANCE C 20..80`.
Never: the tone name, `C_PENV_SUSTAIN`, `C_PENV_END`, `C_PARTIAL_MUTE`.

VC-1, patch block (`K_*` at `PATCH_BASE`): `K_PORTA_TIME C`, `K_REVERB_TYPE X`, `K_REVERB_BAL C`,
`K_TONE_BAL C 20..80`, `K_CHASE_MODE X`, `K_CHASE_LEVEL C`, `K_CHASE_TIME C`.
Never: the patch name, `K_KEY_MODE`, `K_SPLIT`, `K_PORTA_MODE`, `K_HOLD_MODE`, `K_U_SHIFT`,
`K_L_SHIFT`, `K_U_FINE`, `K_L_FINE`, `K_BENDER_RANGE`, `K_AFT_BEND`, `K_OUTPUT_MODE`, `K_TOTAL_VOL`,
`K_CHASE_SW`, `K_PORTA_SW`.

VC-2 (absolute offsets already): `ALGORITHM T`, `MFX_TYPE T`, `CHO_TYPE T`, `REV_TYPE T`;
`MFX_SW X`, `CHO_SW X`, `REV_SW X`, `MFX_LEVEL C 64..127`, `MFX_CHO_SEND C`, `MFX_REV_SEND C`,
`CHO_LEVEL C 64..127`, `CHO_REV_SEND C`, `REV_LEVEL C 64..127`, `MONO_POLY X`, `GLIDE_TIME C`,
`PORTA_TIME C`, `VIB_TYPE X`, `VIB_RATE C`;
`OSC1`: `level C 64..127`, `pan C 32..96`, `tune C 62..66`, `glide C`, `pw C`, `sub X`, `sub_level C`,
`detune C`, `style X`, `formant C`, `formant_kf C`, `vib C`;
`OSC2`: `switch X`, `level C`, `pan C 32..96`, `tune C 52..76`, `fine C 54..74`, `glide C`, `pw C`,
`sub X`, `sub_level C`, `detune C`, `style X`, `formant C`, `formant_kf C`, `vib C`;
`GROWL_SW X`, `GROWL_INTENSITY C`, `GROWL_SPEED C`, `GROWL_INTENSITY_MOD C`, `GROWL_SPEED_MOD C`,
`EQ1_FREQ X`, `EQ1_Q X`, `EQ1_GAIN C 9..21`, `EQ2_FREQ X`, `EQ2_Q X`, `EQ2_GAIN C 9..21`,
`TVA_LEVEL C 80..127`, `TVA_VELO C`, `TVA_ATTACK C 0..80`, `TVA_ATTACK_VELO C`, `TVA_RELEASE C`,
`TVA_PAN C 32..96`, `MOD_PITCH C`, `MOD_TIME C`, `MOD_FORMANT C`, `MOD_SYNC X`, `MOD_LEVEL C 64..127`,
`MOD_PITCH_DEPTH C`, `MOD_TIME_DEPTH C`, `MOD_FORMANT_DEPTH C`, `MOD_LEVEL_DEPTH C`, `VOC_NATURAL C`,
`VOC_NATURAL_REVERB C`, `VOC_LEVEL C 80..127`, `VOC_ATTACK C`, `VOC_RELEASE C`, `VOC_HOLD C`,
`VOC_UNVOICE_DETECT C`, `VOC_UNVOICE_LEVEL C`, `VOC_FORMANT_TYPE X`.
Never: the name, the tempo nibbles, `PORTA_SW`, `PORTA_MODE`, `PORTA_TYPE`, `BENDER_RANGE`,
`MOD_KEY_MODE`, `VOC_AUTO_NOTE_ON`, `VOC_TONE` (read back values never sent; see the spec).

**The messages.** For each block of `model.blocks()` in order: the changed offsets
(`base[i] != target[i]`) inside the block; if none, nothing; else the run `first..=last` cut into
chunks of at most `MAX_BLOCK` bytes, each `card_sysex::dt1(model, model.address_of(start), &target[chunk])`.

- [ ] **Step 1: Write the failing tests** in `card/random.rs` `mod tests`, on synthetic images
  (`vec![…; model.image_len()]`; fill with a pattern such as `i % 50`):
  - `a_zero_amount_rolls_nothing` (both models; also NaN).
  - `the_same_seed_rolls_the_same_image` and `another_seed_rolls_another_image`.
  - `a_roll_changes_only_table_offsets` (amount 1.0, many seeds; every changed offset is in `table(model)`).
  - `every_cont_entry_lands_in_its_safe_range` (amount 1.0 and 0.05, current image all 0 and all 127: every `Cont` entry's result is in `lo..=hi`).
  - `every_choice_lands_in_the_param_range` (amount 1.0, current all 127).
  - `excluded_params_never_move` — VC-1: `P_KEYFOLLOW`, `P_TVA_END` (all four partials), tone names, `C_PARTIAL_MUTE`, `K_KEY_MODE`, `K_TOTAL_VOL`, patch name; VC-2: name, tempo nibbles (`TEMPO_OFFSET..+4`), `VOC_TONE`, `PORTA_SW`, `BENDER_RANGE` — unchanged over 50 seeds at amount 1.0.
  - `only_vc2_has_type_entries` (`type_offsets(Vc1)` empty; `type_offsets(Vc2)` == the four type offsets; `table(Vc1)` has no `is_type`).
  - `messages_cover_every_changed_byte_and_only_resend_unchanged_ones` (apply each message's data at its address to a copy of `base` → equals `target`; every byte in a message equals `target` at its offset).
  - `messages_stay_inside_one_block_and_under_128_bytes` (VC-2 Common changed at offsets 0 and 300 → three messages of 128, 128, 45 bytes; none crosses a block boundary).
  - `no_change_sends_nothing`.
- [ ] **Step 2:** `cargo test --lib card::random` — the new tests fail (functions missing).
- [ ] **Step 3:** Implement the table, `type_offsets`, `roll`, `block_messages`.
- [ ] **Step 4:** `cargo test --lib` — all pass; `cargo clippy --lib --tests` — no new warnings in `card/random.rs`.

### Task 3: The card run (state machine, editor wiring)

**Files:**
- Create: `crates/plugin/src/native_ui/card/random_run.rs` (`mod random_run;` in `card/mod.rs`)
- Modify: `crates/plugin/src/native_ui/card/mod.rs` (`CardUiState` fields, `sync_from_engine`, `program_change`, `draw`)
- Modify: the four `program_change` call sites: `card/vc1/page_home.rs:57-61`, `card/vc1/mod.rs:~56`, `card/vc2/page_home.rs:62-66`, `card/vc2/mod.rs:~57`
- Modify: `crates/plugin/src/editor.rs:~314` (`refresh_lcd`: set the card's mute and queue fields)

**Interfaces:**
- Consumes: Task 2's `roll`, `block_messages`, `table`, `type_offsets`; `native_ui::random::{Rng, AMOUNT_DEFAULT}`;
  `native_ui::random_run::RunKind` (make it reachable as `pub(crate)` if needed); `NativeAction::{MidiRaw, HoldMute, ReleaseMute, RestartMuteCap}`;
  `card_sysex::dump_requests(model)`.
- Produces on `CardUiState`:
  ```rust
  pub random: CardRandom,                // amount (default AMOUNT_DEFAULT via a manual Default), run, undo snapshot
  pub audio_muted: bool,                 // set by the editor each frame (hub.mute_acknowledged())
  pub sysex_queued: u64,                 // set by the editor each frame (hub.sysex_queued())
  pub(crate) fn start_roll_at(&mut self, seed: u64, now: Instant)
  pub(crate) fn start_undo_at(&mut self, now: Instant)
  pub(crate) fn can_roll(&self) -> bool  // has_state, a model, no run
  pub(crate) fn can_undo(&self) -> bool  // a snapshot, no run
  pub(crate) fn is_random_running(&self) -> bool
  pub(crate) fn progress(&self) -> Option<CardProgress>   // { kind: RunKind, fraction: f32, muted: bool }
  pub(crate) fn tick(&mut self, actions: &mut Vec<NativeAction>, now: Instant)
  pub(crate) fn sync_from_engine_at(&mut self, incoming: Option<CardImage>, pointer_down: bool, now: Instant)
  pub fn program_change(&mut self, …) -> bool   // false (nothing sent) while a run is in progress
  ```
  `sync_from_engine(incoming, pointer_down)` stays and calls `sync_from_engine_at(.., Instant::now())`.

**Behaviour** (constants: `MUTE_LEAD` 50 ms, `SEND_PER_BYTE` 1 ms, `SEND_SLACK` 5 s, `STABLE_AFTER` 400 ms, `SETTLE_MAX` 2 s, `UNMUTE_AFTER` 150 ms):
- `start_roll_at`: ignored unless `can_roll()`. `target = roll(model, &local, amount, &mut Rng::new(seed))`; if `target == local`, nothing. Snapshot `local` as the undo image, set `local = target`, start a run (kind Roll, phase Muting) and set `restart_cap_due`.
- `start_undo_at`: ignored while running or with no snapshot; takes the snapshot (one level) as the target; same run start.
- The run's passes: on the VC-2, when any `type_offsets` byte differs between the base (`local` before the run) and the target, two passes; else one. Pass 1 of two: target = base with the target's type bytes. The final pass: for one pass, the target; for the second of two, the latest readback image (or the pass-1 target if none arrived) overwritten at the "final offsets" with the run target's bytes — for a roll the non-type `table` offsets, for an undo every block offset. `local` shows the pass target.
- `tick` per phase: `Muting` → when `audio_muted` or `MUTE_LEAD` elapsed: push `block_messages(base, pass_target)` then every `dump_requests(model)` message as `MidiRaw`, record message count and bytes → `Sending`. `Sending` → when `sysex_queued == 0` or `bytes × SEND_PER_BYTE + SEND_SLACK` elapsed → `Settling` (remember that time as "drained"). `Settling` → done when the latest readback equals the pass target on every block byte, or `STABLE_AFTER` has passed since the later of "drained" and the last image received, or `SETTLE_MAX` since Settling began; then the next pass (back to sending, without muting again) or `Unmuting`. `Unmuting` → after `UNMUTE_AFTER`: push `ReleaseMute`, end the run, set `engine_generation = 0`, `last_local_edit = None`, clear `last_sent` (so `local` re-reads the engine image). Every tick with a run in progress pushes `HoldMute`; `release_due`/`restart_cap_due` push `ReleaseMute`/`RestartMuteCap` once, as in `native_ui::random_run`.
- `progress().fraction`: messages handed (`total − sysex_queued`, clamped) over the pass's total; with two passes pass 1 maps to `0.0..0.5` and pass 2 to `0.5..1.0`; `Settling`/`Unmuting` of the last pass is `1.0`; `Muting` is `0.0`.
- `sync_from_engine_at` during a run: keep the image in the run (and the time it arrived), set `engine_generation`, return without touching `local`.
- `program_change`: while running, return `false` and send nothing; otherwise drop the undo snapshot, send as today, return `true`. The four call sites set `st.vc1.program` / `st.vc2.program` only when it returns `true`.
- `reset()` also drops the run and the snapshot (releasing the mute on the next tick when a run was dropped).
- `card::draw` calls `st.tick(&mut actions, Instant::now())` first and requests a repaint while a run is in progress.
- `editor.rs` `refresh_lcd`: after the card image sync, `state.card_ui.audio_muted = state.hub.mute_acknowledged(); state.card_ui.sysex_queued = state.hub.sysex_queued();`.

- [ ] **Step 1: Write the failing tests** (synthetic `sample_state`, fake clock `t0 + ms`; a helper feeds images via `sync_from_engine_at` and sets `sysex_queued`):
  - `a_roll_mutes_first_then_sends_block_messages_and_dump_requests` (no `MidiRaw` before 50 ms without the mute acknowledged; at acknowledgement the `MidiRaw`s are the block messages followed by the dump requests).
  - `a_vc1_roll_is_one_pass` and `a_vc2_roll_without_a_type_change_is_one_pass`.
  - `a_vc2_type_change_sends_types_first_then_values_on_the_readback` (pass 1 messages change only type bytes; after a readback image where some non-table bytes differ from the base, pass 2's messages carry the readback's bytes there and the rolled values at table offsets).
  - `settling_ends_on_a_matching_readback`, `settling_ends_400_ms_after_the_last_image`, `settling_ends_after_2_s`.
  - `the_run_unmutes_150_ms_after_settling_and_rereads_the_engine` (ReleaseMute once; `engine_generation == 0`; the next `sync_from_engine` takes the image).
  - `images_during_a_run_do_not_overwrite_local`.
  - `undo_restores_every_block_byte_of_the_snapshot` (including non-table bytes changed by a readback).
  - `a_program_change_during_a_run_sends_nothing_and_keeps_the_program`, `a_program_change_drops_the_undo_snapshot`.
  - `random_while_running_is_ignored`, `undo_needs_a_snapshot`.
  - `progress_goes_from_0_to_1_and_splits_two_passes_in_halves`.
- [ ] **Step 2:** `cargo test --lib card::random_run` — fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test --lib` — all pass; clippy as in Global Constraints.

### Task 4: HOME rows on both cards

**Files:**
- Modify: `crates/plugin/src/native_ui/card/vc1/page_home.rs` (`draw`: lanes `112.0`→`144.0`, `160.0`→`188.0`, crossfader `220.0`→`244.0`; the row)
- Modify: `crates/plugin/src/native_ui/card/vc2/page_home.rs` (the row)
- Modify: `crates/plugin/src/native_ui/card/vc1/mod.rs`, `card/vc2/mod.rs` (preview cases)

**Interfaces:** Consumes Task 1's `kit::random_controls` and Task 3's `CardUiState` API.

- [ ] **Step 1:** VC-1: `kit::random_controls(ui, "vc1_home", content.left() + 200.0, content.right(), content.top() + 104.0, &mut st.random.amount, &controls)`; VC-2: the same with `"vc2_home"`, `x = name_x` (`left + 232`), `cy = top + 96`. Caption: `"RANDOM"`, or `ROLLING · {pct}%` (pct = fraction × 100 rounded) for a roll, `UNDOING…` for an undo. RANDOM calls `st.start_roll_at(seed, Instant::now())` with a clock-nanosecond seed (as `page_home::roll_seed`); UNDO calls `st.start_undo_at(Instant::now())`.
- [ ] **Step 2:** Add preview cases to `render_vc1_previews` and `render_vc2_previews`: `vc1_home_rolling.png` / `vc2_home_rolling.png` (a roll in Sending at about 41 %, muted) and `vc1_home_undoing.png` / `vc2_home_undoing.png`. Write them with
  `NATIVE_UI_OUT=<scratch dir>/card-after cargo test --lib render_vc -- --ignored`.
  Check: no text overlaps (KEY MODE/REVERB line, MUTED tag, lanes, crossfader, the VC-2 signal path); report the file paths.
- [ ] **Step 3:** `cargo test --lib` — all pass.

### Task 5: Firmware test

**Files:**
- Modify: `crates/plugin/src/native_ui/card/random_run.rs` (tests module)

- [ ] **Step 1:** `firmware_vc1_roll_and_undo_read_back` and `firmware_vc2_roll_and_undo_read_back`, env-gated (see Global Constraints; doc comment says to run with `--release`). Boot with `Config { card, ..Config::new(zip, cache) }`, take the audio port and pull it at the real-time pace (as `native_ui::random_run` tests' `play_paced`), wait for a complete card image, feed it to a `CardUiState` via `sync_from_engine`. Drive the real path each ~10 ms: `sync_from_engine_at(engine.card_image(st.engine_generation), false, now)`, `st.sysex_queued = engine.sysex_queued()`, `st.tick(&mut actions, now)`, every `MidiRaw` to `engine.send_midi_raw`, until `!is_random_running()` (deadline 30 s). Three rolls at amount 1.0 (seeds 1, 2, 3), then one UNDO.
  - After each VC-1 roll: the engine image equals the roll target on every block byte.
  - After each VC-2 roll: the four type bytes equal the target; print every rolled value offset that does not read back, and assert each one lies in the ranges the card was seen to hold fixed: carrier OSC 1 `384 + 0x11..=384 + 0x17`, carrier OSC 2 `384 + 0x27..=384 + 0x29`, modulator `512..=526`.
  - After the UNDO: the engine image equals the snapshot taken before the first roll on every block byte (both cards).
  - `eprintln!` per run: messages, bytes, wall time from start to the end of the run.
- [ ] **Step 2:** Run both with the command in Global Constraints (`cargo test --release --lib firmware_vc -- --nocapture --test-threads=1`). Expected: pass; VC-1 runs about 1 s, VC-2 about 2 s. If a VC-2 assertion fails, report the offsets and values; do not loosen the assertion.
