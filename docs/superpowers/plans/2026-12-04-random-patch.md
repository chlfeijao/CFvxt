# Random Patch (HD editor) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A RANDOM button, an AMOUNT slider and a one-level UNDO on the HD editor's HOME page that randomise the V-Synth 2.0 patch (all 16 zones, patch-wide settings and the three effects), with the output muted and a progress animation while the writes are sent.

**Architecture:** A pure module `native_ui/random.rs` holds the parameter table, a seeded PRNG, `roll()` and a diff writer that reuses the pages' existing `write*` functions (switching `active_zone` per zone). A small state machine in `native_ui` stages a roll: request mute → wait for the audio thread's acknowledgement → hand all messages to the engine → wait for the engine's outbox to drain and the readback to match → unmute. The engine sends V-Synth SysEx with a 5 ms gap (cards keep 30 ms) and publishes its outbox length. The audio thread applies a click-free gain ramp after popping frames.

**Tech Stack:** Rust 2024, nih-plug, egui 0.31.1. Plugin crate `crates/plugin` is its own cargo workspace (run cargo there); engine tests from the `emu` root with `-p vxt-engine`.

**Spec:** `docs/superpowers/specs/2026-12-04-random-patch-design.md` (sections 9 and 10 are the user's decisions and override earlier sections).

## Global Constraints

- Never put Roland firmware data, captured bytes or factory patch names in the repo; tests use synthetic `SynthState`s. Firmware tests read the user's package via `VSYNTH_XT_ZIP` and print names only to stderr.
- No AI/Claude attribution anywhere. Do not commit unless the task says so (the controller commits).
- Scope: V-Synth 2.0 card only (`CardMode::VSynth`); VC-1/VC-2 untouched.
- Roll covers all 16 zones + patch-wide + MFX/chorus/reverb. Amount default 25 %, range 0..=100, not saved in plugin state.
- Percentage rule (hybrid): continuous `new = round(cur + p·(U − cur))`, `U` uniform over the safe range; switch/enum params re-rolled with probability `p/2`, uniformly over their allowed set; unchanged values are not sent.
- Never touched: patch name, category, zone splits, tempo, octave shift, patch coarse/fine tune, bend up/down, ARP switch, ARP hold, legato, portamento switch, portamento time, TVA switch.
- Safety: at least one of OSC1/OSC2 on; OSC type only 0 (Analog) or 1 (PCM), never 2; PCM wave only from `catalog.waves` indices; TVA level, OSC level and MFX/chorus/reverb level ≥ 64; TVF/TB cutoff ≥ 20, resonance ≤ 100; TVA attack ≤ 100; env/LFO-rate values 0..=127.
- Types are in the roll by default: OSC type, analog/PCM wave, COSM type, MOD type, structure, MFX/chorus/reverb type, mono/poly. COSM params are rolled only for types with a real spec on the FILTER page; MFX/chorus/reverb params are never rolled.
- Write order: switches and types first, then values; zones 0..15 in order, patch-wide and FX last.
- V-Synth SysEx gap 5 ms (fallback 10 ms if the burst test fails); VC-1/VC-2 keep 30 ms.
- Mute: fade out 10 ms, fade in 30 ms; editor extends a deadline by 500 ms per frame; one mute never lasts more than 30 s; queue the roll once muted (acknowledged) or after 50 ms; unmute 150 ms after the patch settles. No allocation or blocking in `process` (`assert_process_allocs`).
- UI copy: `AMOUNT`, `RANDOM`, `UNDO`, `ROLLING Z03 · 41%`, `UNDOING…`, `MUTED` (7.5 pt, ACCENT).

## Review Focus

- Pressing RANDOM again (or UNDO) while a roll is still sending: the new request replaces the pending one cleanly; mute stays on; no double queue. → Task 3 test `a_second_roll_while_pending_replaces_the_first`.
- Editor window closed mid-roll: sound must come back by itself within ~0.5 s. → Task 4 test `an_expired_deadline_unmutes`.
- Host transport stopped (no `process` calls): the roll must still start after 50 ms and finish. → Task 3 test `the_roll_starts_after_50_ms_without_an_acknowledgement`.
- Patch changed from the host/MIDI during a roll: the undo copy must be dropped and the pending roll abandoned, not applied to the new patch. → Task 3 test `a_patch_change_from_the_engine_abandons_the_roll`.
- Amount 0 %: nothing is sent and no mute happens. → Task 2 test `zero_amount_changes_nothing` and Task 3 test `zero_amount_sends_nothing_and_does_not_mute`.

---

### Task 1: Engine — 5 ms V-Synth SysEx gap and published outbox length

**Files:**
- Modify: `crates/engine/src/card_sysex.rs` (`SysexOutbox`, `send_cycles`, `SYSEX_GAP_CYCLES`)
- Modify: `crates/engine/src/worker.rs` (`CardSync::new`, `pump`, `reply_until`)
- Modify: `crates/engine/src/shared.rs`, `crates/engine/src/engine.rs`
- Test: `crates/engine/src/card_sysex.rs` tests, `crates/engine/tests/engine.rs`

**Interfaces:**
- Produces: `pub const VSYNTH_SYSEX_GAP_CYCLES: u64 = CPU_HZ / 1000 * 5;` `SysexOutbox::with_gap(gap_cycles: u64) -> SysexOutbox`; `SysexOutbox::len(&self) -> usize`; `pub const fn send_cycles_with(len: usize, gap_cycles: u64) -> u64` (`send_cycles(len)` stays = 30 ms gap); `Shared::sysex_queued: AtomicU64`; `EngineHandle::sysex_queued(&self) -> u64` (messages waiting in the worker's outbox).

- [ ] **Step 1: Failing unit tests** in `card_sysex.rs`: `a_short_gap_outbox_sends_the_next_message_after_its_own_gap` (with_gap(VSYNTH_SYSEX_GAP_CYCLES): second `due()` is `None` at `now + send_cycles_with(13, VSYNTH_SYSEX_GAP_CYCLES) - 1` and `Some` at `now + send_cycles_with(13, VSYNTH_SYSEX_GAP_CYCLES)`); `the_default_outbox_keeps_the_30_ms_gap` (Default uses SYSEX_GAP_CYCLES).
- [ ] **Step 2:** `cargo test -p vxt-engine card_sysex` → FAIL (items missing).
- [ ] **Step 3: Implement.** `SysexOutbox` gets a `gap_cycles` field (Default = `SYSEX_GAP_CYCLES`); `due()` uses it. `CardSync::new`: V-Synth (no readback model) uses `with_gap(VSYNTH_SYSEX_GAP_CYCLES)`, cards keep default. `reply_until` uses the outbox's gap. After every `pump`, the worker stores `outbox.len()` into `Shared::sysex_queued` (Relaxed). Expose via `EngineHandle::sysex_queued`.
- [ ] **Step 4:** `cargo test -p vxt-engine` (debug) → PASS.
- [ ] **Step 5: Firmware burst test** `xt_vsynth_applies_a_burst_of_writes_at_the_short_gap` in `tests/engine.rs` (skips like the others when `VSYNTH_XT_ZIP` is unset): boot V-Synth, wait for a synth state, then for every zone 0..16 send synthetic writes with the same helpers the plugin uses (`dt1_u7(addr_zone(z, 0x1B), v)` OSC1 level, `dt1_u7(addr_zone(z, 0x1B + 0x34), v)` OSC2 level, TVA pan — find its address in `crates/plugin/src/native_ui/page_amp.rs` — with values derived from `z`, e.g. `40 + z*5`), ≥ 48 messages; pull audio with `play_paced` while waiting until `sysex_queued() == 0` plus 500 ms; read `synth_state(0)` and assert every written field equals its value. Print elapsed time to stderr.
- [ ] **Step 6:** Run `VSYNTH_XT_ZIP=/Users/nikitagriaznov/Downloads/vsynth/xt-download/VSYNTHXTv202.zip VSYNTH_XT_CACHE=/private/tmp/claude-502/s/411482763361/scratchpad/vxtcache cargo test --release -p vxt-engine --test engine xt_vsynth_applies -- --test-threads=1` → PASS. If writes are lost, change the constant to `CPU_HZ / 1000 * 10`, rerun, and report which gap passed. Then run the whole firmware suite (`--test engine -- --test-threads=1`, 15 tests) → PASS.

### Task 2: Plugin — parameter table, PRNG, `roll` and the diff writer

**Files:**
- Create: `crates/plugin/src/native_ui/random.rs`
- Modify: `crates/plugin/src/native_ui/mod.rs` (add `mod random;`), and visibility only (`fn` → `pub(super) fn`) of the private writers it needs in `page_osc.rs`, `page_filter.rs`, `page_amp.rs`, `page_fx.rs`

**Interfaces:**
- Consumes: page writers `page_osc::write(state, osc2, Param, v)`, `lfo_wave_write`, `lfo_sync_write`, `type_write`, `switch_write`, the pitch-env/MOD/structure/mono-poly writers on the OSC page, `page_filter::write_cosm_param/_type/_sw` and its env/LFO writers, `page_amp::write_env/write_lfo` and the TVA level/pan/sends writers, `page_fx::write_fx`; the FILTER page's per-type param specs; `SynthCatalog::waves`; type tables `MOD_TYPES`, `COSM_TYPES`, `MFX_TYPES`, `CHORUS_TYPES`, `REVERB_TYPES`, `ANALOG_WAVES`, `LFO_WAVES` from `vxt_engine::synth_state`.
- Produces:
  - `pub(crate) struct Rng(u64)` — SplitMix64; `Rng::new(seed: u64)`, `next_u64(&mut self) -> u64`, `unit(&mut self) -> f32` in `[0,1)`, `pick(&mut self, n: usize) -> usize`.
  - `pub(crate) fn roll(current: &SynthState, amount: f32, rng: &mut Rng, waves: &[u16]) -> SynthState` (`amount` in `0.0..=1.0`).
  - `pub(crate) struct Write { pub zone: Option<u8>, pub bytes: Vec<u8> }` (`None` = patch-wide/FX).
  - `pub(crate) fn diff_writes(state: &mut NativeUiState, target: &SynthState) -> Vec<Write>` — for each table entry whose value in `state.local` differs from `target`, sets `state.active_zone`, calls the page writer with the target value (which updates `state.local`), collects bytes; restores `active_zone`. Order per Global Constraints. After it returns, `state.local` equals `target` on every table field.

- [ ] **Step 1: Failing tests** (synthetic state built with `SynthState::default()` plus a few fields set; catalog waves `[0, 3, 7]`):
  - `the_same_seed_gives_the_same_roll` — two `roll` with `Rng::new(42)` equal.
  - `zero_amount_changes_nothing` — `roll(s, 0.0, …) == s`.
  - `never_touched_fields_stay` — at 1.0 over 50 seeds: patch_name, category, zone_splits, octave_shift, coarse/fine tune, bend, arp_sw, arp_hold, legato, porta_sw, porta_time, every zone's `tva_sw` unchanged.
  - `safety_limits_hold` — at 1.0 over 200 seeds, every zone: `osc1.sw || osc2.sw`; `osc_type <= 1`; PCM `wave_num` ∈ waves when type is 1; `tva_level >= 64`, osc levels ≥ 64, fx levels ≥ 64, `tva_env.attack <= 100`, all env/LFO rates ≤ 127.
  - `a_low_amount_moves_knobs_a_little` — at 0.1, every continuous field moves by at most `ceil(0.1·range)+1`.
  - `diff_writes_sends_only_changes_and_reaches_the_target` — change 3 fields in zone 5 and 1 FX type; expect exactly 4 writes, zone tags `Some(5)`×3 and `None`×1, the FX type write after zone writes, and `state.local == target`, `active_zone` restored.
  - `types_are_written_before_values` — change `cosm1.cosm_type` and a cosm param in one zone: type write comes first.
- [ ] **Step 2:** `cargo test --release --lib random` → FAIL.
- [ ] **Step 3: Implement** the table as a `static` slice of entries `{ get: fn(&SynthState, u8) -> i32, set: fn(&mut NativeUiState, i32) -> Vec<u8>, kind: Kind (Continuous{lo,hi} | Choice{n} | Switch), scope: Zone | Patch, stage: Stage (Switch, Type, Value) }`, built from the pages' existing specs/ranges (do not invent ranges; read them from the page code). Safety limits are applied in `roll` after drawing.
- [ ] **Step 4:** tests PASS; `cargo clippy --release --lib --tests` clean in new code.

### Task 3: Plugin — roll/undo state machine, mute request and progress

**Files:**
- Modify: `crates/plugin/src/native_ui/mod.rs` (`NativeUiState`, `NativeAction`, `sync_from_engine`, `select_patch`, zone stepping)
- Modify: `crates/plugin/src/editor.rs` (`dispatch`, `refresh_lcd`)
- Modify: `crates/plugin/src/hub.rs` (passthrough `sysex_queued`)

**Interfaces:**
- Consumes: Task 1 `EngineHandle::sysex_queued`; Task 2 `roll`, `diff_writes`, `Rng`, `Write`; Task 4 `Hub::extend_mute(&self, by: Duration)`, `Hub::mute_acknowledged(&self) -> bool`.
- Produces:
  - `NativeAction::HoldMute` — editor maps it to `hub.extend_mute(Duration::from_millis(500))`.
  - `NativeUiState` fields: `pub random_amount: f32` (0.25), `pub audio_muted: bool`, `pub sysex_queued: u64` (both set by the editor each frame before `draw`), `random: RandomRun` (private).
  - `pub(crate) enum RunKind { Roll, Undo }`; `pub(crate) struct Progress { pub kind: RunKind, pub fraction: f32, pub zone: Option<u8>, pub zones_done: [bool; 16], pub muted: bool }`.
  - `NativeUiState::start_roll(&mut self, catalog: Option<&SynthCatalog>, seed: u64)`, `start_undo(&mut self)`, `can_undo(&self) -> bool`, `progress(&self) -> Option<Progress>`, `tick(&mut self, actions: &mut Vec<NativeAction>, now: Instant)` (called once per frame from `draw`).
- Phases: `Muting{since}` → (ack or 50 ms) → `Sending{writes, sent_total, zone_ends}` pushes all `MidiRaw` at once → `Settling{since}` when `sysex_queued == 0`; done when `incoming` matches the target on every table field or 2 s → `Unmuting{since}` holds 150 ms → idle. `HoldMute` is emitted every frame from Muting through Unmuting. `undo` snapshot `(patch_num, local.clone())` is taken when a roll starts; UNDO targets it. While running: `sync_from_engine` keeps `local` (it still records patch changes); `select_patch` and zone stepping are ignored. An incoming state with a different `patch_num` abandons the run and drops the snapshot. Starting a roll while one runs: recompute from the current target and restart at Muting (mute already held). Progress: `sent = total − sysex_queued` (clamped), `fraction = sent/total`, `zone` = zone of the next unsent write, `zones_done[z] = sent ≥ zone_end[z]`.

- [ ] **Step 1: Failing tests** (drive `tick` with a fake clock and set `audio_muted`/`sysex_queued` by hand): `zero_amount_sends_nothing_and_does_not_mute`, `the_roll_waits_for_the_mute`, `the_roll_starts_after_50_ms_without_an_acknowledgement`, `progress_counts_sent_writes_and_finished_zones`, `undo_restores_the_snapshot`, `a_second_roll_while_pending_replaces_the_first`, `a_patch_change_from_the_engine_abandons_the_roll`, `patch_and_zone_changes_are_ignored_while_running`, `hold_mute_is_emitted_until_150_ms_after_settling`.
- [ ] **Step 2:** FAIL. **Step 3:** implement; editor `refresh_lcd` sets `audio_muted`/`sysex_queued` from the hub before drawing; `dispatch` handles `HoldMute`. **Step 4:** `cargo test --release --lib` PASS, clippy clean.

### Task 4: Plugin — output mute with click-free ramps

**Files:**
- Create: `crates/plugin/src/mute.rs`
- Modify: `crates/plugin/src/hub.rs`, `crates/plugin/src/lib.rs` (`process`, after the pop/render match, before copying to the host buffer)

**Interfaces:**
- Produces: `pub struct OutputMute` with `new(sample_rate: f32)`, `set_sample_rate`, `apply(&mut self, frames: &mut [[f32; 2]], muted: bool) -> bool` (returns true when the gain is 0 at the end of the block); gain moves linearly: 1→0 in 10 ms, 0→1 in 30 ms. `Hub::extend_mute(&self, by: Duration)` (deadline = max(deadline, now+by), but never beyond 30 s after the mute began; a mute "begins" when the deadline was in the past), `Hub::mute_wanted(&self) -> bool`, `Hub::set_mute_acknowledged(&self, on: bool)`, `Hub::mute_acknowledged(&self) -> bool`. Deadline stored as `AtomicU64` ns since a hub epoch `Instant`.

- [ ] **Step 1: Failing tests:** `the_gain_reaches_zero_within_10_ms_and_never_jumps` (48 kHz, constant 1.0 input, step between samples ≤ 1/480+ε), `the_gain_returns_within_30_ms`, `an_expired_deadline_unmutes`, `a_mute_never_lasts_more_than_30_s` (make the clock injectable via `extend_mute_at(now)`/`mute_wanted_at(now)` helpers used by the public fns), `frames_are_still_processed_while_muted` (apply on a muted block returns zeros of the same length).
- [ ] **Step 2:** FAIL. **Step 3:** implement; `process` calls `apply(&mut self.scratch[..n], self.hub.mute_wanted())` and stores the result with `set_mute_acknowledged`. PANIC still works. **Step 4:** tests PASS; no allocation in `process`.

### Task 5: Plugin — HOME controls and animation

**Files:**
- Modify: `crates/plugin/src/native_ui/kit.rs` (new `amount_slider`), `page_home.rs`, `mod.rs` (zone dots under the status line's zone indicator)

**Interfaces:**
- Consumes: Task 3 `random_amount`, `start_roll`, `start_undo`, `can_undo`, `progress`.
- Produces: `pub(crate) fn amount_slider(ui: &mut egui::Ui, id: egui::Id, rect: egui::Rect, value: &mut f32, default: f32) -> bool` — 2 px TRACK line with ACCENT fill like the FX level bar, drag and scroll like the BPM readout (accumulate remainder), double-click resets to `default`, value text `25%` in mono 9.5 pt.

- [ ] **Step 1:** On HOME's category line (spec §7 sketch): `AMOUNT` label (spaced 7.5 pt INK_SEC), slider, `%`, outlined `RANDOM` and `UNDO` buttons (UNDO disabled when `!can_undo()`). If it does not fit next to a long category name, put it on its own row at `top+92` and move the signal path band down.
- [ ] **Step 2:** While `progress()` is `Some`: RANDOM shows a 2 px ACCENT bar along its bottom edge growing with `fraction`, label `ROLLING Z03 · 41%` (or `UNDOING…`), plus `MUTED` (ACCENT 7.5 pt) beside it while `muted`; 16 dots under the zone indicator fill ACCENT per `zones_done`; the signal-path node (OSC, COSM, AMP, FX) whose block is being written pulses (alpha by `ctx.input(|i| i.time)`); request repaint every frame while running. Seed for `start_roll`: time-based (`SystemTime` nanos).
- [ ] **Step 3:** Extend the ignored preview test `render_native_ui_previews` to also render HOME mid-roll (set a fake progress) and check the PNGs by eye for overlap at 800×600.
- [ ] **Step 4:** `cargo test --release --lib` PASS, clippy clean, `cargo xtask bundle vxt-plugin --release` builds.

Out of scope (v1): animating rings from old to new values; multi-byte DT1 bulk writes; VC-1/VC-2 randomisation.
