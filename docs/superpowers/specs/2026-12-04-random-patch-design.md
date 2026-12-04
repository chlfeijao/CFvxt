# Random patch (HD editor) — research findings and proposed design

Read-only research. Paths are relative to `emu/crates/`. No repo files were changed.

## 1. What the HD editor exposes and how a write travels

All edits target `state.active_zone` (Z01..Z16) except patch-common and FX. Each page has a
`write*` function that updates the optimistic copy `state.local` and returns one DT1, which
`NativeUiState::emit` turns into `NativeAction::MidiRaw` (plugin/src/native_ui/mod.rs:209-215).

| Group | Params (range) | Writer |
|---|---|---|
| OSC 1/2 (per osc) | sw (on/off), type 0 Analog / 1 PCM / 2 Ext In (enum), analog wave 0..ANALOG_WAVES (enum, wraps), PCM wave 0..511 (stepped, catalog), coarse ±48, fine ±50, pitch ±63, level 0..127, PW ±63, fat 0..127, detune ±63, impact 0..40, sub lvl 0..127, sub oct 0..3, time ±63, formant ±63, 6 LFO/env depths ±63, LFO wave 0..7 (enum), rate 0..127, delay 0..127, key sync, pitch ADSR 0..127 ×4, PCM flags VariPhrase / Tempo Sync / Robot (on/off) | page_osc.rs:84-111 (specs), 167-330 (writers), 359-382 (env), 654-666 (flags) |
| MOD | mod sw, mod type 0..4, structure 0..2, orig level, env-ring attack/release 0..127 | page_osc.rs:402-477, 709-748 |
| Patch common (on MOD page and status line) | mono/poly, legato, porta sw, arp hold, arp sw, octave ±3, coarse ±48, fine ±50, porta time, bend up/down 0..48, tempo 20.0..250.0 BPM | page_osc.rs:452-475, 757-793; mod.rs:315-389, 516-522 |
| COSM 1/2 | sw, type 0..16 (enum), 8 params with per-type specs (TVF/DTVF, TB, Dual, OD/DS, Comp/Lim known; all other types are generic "PARAM n 0..127"), COSM env ADSR, COSM LFO wave + rate | page_filter.rs:36-150, 245-389 |
| AMP (TVA) | TVA sw, level 0..127, pan 0..127, MFX/CHO/REV sends 0..127, TVA ADSR (UI 0..127), TVA LFO wave/rate/delay/key sync, level LFO depth ±63 | page_amp.rs:105-170, 348-456 |
| FX | MFX sw/type (0..41)/level/cho send/rev send + params 0..5; Chorus sw/type/level/rev send + params 0..3; Reverb sw/type/level + params 0..4 — all params shown as 0..127 with no per-type meaning | page_fx.rs:50-116, 140-180 |
| HOME E1–E8 | aliases of OSC time/PW, formant/fat and the two primary COSM params | page_home.rs:60-158 |

DT1 encoders: `dt1_u7`, `dt1_biased`, `dt1_nib2` (0..144 values), `dt1_nib4_u16`, `dt1_nib4_biased` (engine/src/synth_state.rs:755-808). Address helpers `addr_zone/addr_env/addr_lfo` (synth_state.rs:821-839), `addr_cosm` in the same file.

Path: `editor::dispatch` → `Hub::send_midi_raw` (plugin/src/editor.rs:484-495, plugin/src/hub.rs:378) → engine `send_midi_raw` on an unbounded mpsc channel (engine/src/engine.rs:258, 396-398) → worker `CardSync::midi_raw`: every message starting `F0` goes into `SysexOutbox` (engine/src/worker.rs:651-657); a Program Change goes straight to MIDI IN.

Range mismatch to respect: env A/D/R and LFO rate are read as 0..144 (synth_state.rs:437-448) but every HD control limits them to 0..127 (page_amp.rs:381, 427; page_osc.rs:638).

## 2. Readback

The worker reads the live temporary patch from `xt_ram` (`SynthState::read_from_machine`, synth_state.rs:518-621) and publishes a new generation whenever any parameter differs (worker.rs:387-410). The editor pulls it every frame (editor.rs:309-311) into `NativeUiState::sync_from_engine`, which replaces `local` unless the pointer is down or the last local edit is under 350 ms old (mod.rs:189-206).

So the randomiser can start from `state.local` (the current patch, including unsaved edits).

Pitfall: a full randomise takes seconds to drain (see 5). After 350 ms the next engine state (with only some writes applied) overwrites `local`, so the UI would snap back and then catch up. The feature needs its own hold: skip `sync_from_engine` (except on patch change) until the queue is expected to have drained, or until the incoming state matches the target.

## 3. Exclusions / special handling (defaults)

Never touched: patch name and category (the HD editor never writes them), zone splits, zone selection, tempo, octave shift, patch coarse/fine tune, bend range, ARP switch and ARP HOLD (hold latches notes), legato and portamento switches.

Kept safe: the TVA switch stays on; at least one of OSC1/OSC2 stays on; OSC type never becomes 2 (Ext In is silent without input); TVA level, OSC level, MFX/chorus/reverb levels and COSM "LEVEL" params get a floor (e.g. ≥ 64); TVF/TB cutoff gets a floor (~20) and resonance a cap (~100) in low-pass modes; TVA attack is capped (~100) so short notes still sound.

Off by default (opt-in "wild" class): OSC type, analog/PCM wave (PCM only among `catalog.waves` indices, since empty user slots are silent), COSM type, MFX/chorus/reverb type, MOD type, zone structure, mono/poly.

Skipped because the range is unknown: COSM params of types that only have generic "PARAM n" specs (page_filter.rs:107-117) and MFX/chorus/reverb params (page_fx.rs:154-174 shows all as 0..127 with no per-type meaning). Option: the engine already reads min/max/default per param id from the live firmware descriptor table at run time (synth_state.rs:364-409). Exposing that range at run time would give true ranges without putting any Roland data in the repo.

Write order: switches and types first, then the values that depend on them (a type change may reset its params in the firmware).

## 4. What "percentage" means

(a) Move every value p% of the way to a uniform random target. Smooth and intuitive for knobs, and 100% means fully random. But it changes nearly every param (always ~110 writes) and doesn't work for enums or switches.
(b) Re-roll each param with probability p. Cheap at low p, but each param it touches jumps across the whole range, so even 10% can wreck a patch.
(c) Hybrid (recommended): continuous params `new = cur + p·(U − cur)`, U uniform over the safe range, rounded; stepped/enum/switch params re-rolled with probability p/2 (opt-in classes only); a param is skipped when its rounded value didn't change. Low p gives gentle variation and 100% gives a new patch.

Use a small seeded PRNG in the module (xorshift or SplitMix; the repo already hand-rolls an LCG in plugin/src/skin/chassis.rs:39) so tests are deterministic. No new dependency.

## 5. Throughput

`SysexOutbox` sends one message at a time, each taking `len × 320 µs + 30 ms gap` (engine/src/card_sysex.rs:23-27, 586-618). A 13-byte `dt1_u7` ≈ 34.2 ms, `dt1_nib2` ≈ 34.5 ms, `dt1_nib4_*` ≈ 35.1 ms, so about 29 writes/s.

Eligible params in the active zone plus FX at the default exclusions ≈ 110 (≈ 130 with all classes), so a full randomise takes ≈ 3.8–4.5 s. Under the hybrid, most continuous params still move a little at any p, so even a 25% roll takes roughly 3 s.

The outbox replaces a waiting DT1 to the same address and length (card_sysex.rs:563-574), so a second roll while the first is still draining updates the pending values in place without building a backlog.

Bulk: `sysex_dt1` already takes a data slice (synth_state.rs:755). Roland DT1 normally accepts a contiguous run of addresses, e.g. MFX params from 10 00 02 04 or the OSC block 10 00 1z 14..3E. That could cut ~110 messages to ~15 (under 1 s). Not verified on V-Synth OS 2.02: nothing in the repo sends a multi-byte DT1 to the V-Synth. Only runs of addresses that the HD state fully models can be packed, since unmodelled bytes in a run would be overwritten. Needs a spike before relying on it.

Risk: a Program Change sent while the queue drains (patch step on HOME/PATCHES) skips the queue, so the remaining DT1s land on the newly loaded patch (worker.rs:659-664 only holds the outbox for card models). While a roll is pending, either block patch/zone changes or add an outbox clear.

UI meanwhile: the RANDOM button shows progress ("ROLLING 37/112") with a thin ACCENT bar. Progress = number of target params already equal in the incoming engine state (real readback), with an expected-time fallback.

## 6. Undo

Nothing in the plugin or engine undoes, compares or snapshots patch state (a grep for undo/compare finds nothing relevant). `SynthState` is `Clone + PartialEq` (`same_params`, synth_state.rs:625).

One-level undo: before rolling, keep `(patch_num, zone, state.local.clone())`. UNDO diffs the current `local` against the snapshot and sends the difference through the same diff writer (same cost and same progress UI). Drop the snapshot on patch change.

Second option, "revert to stored": re-send `midi_select_patch(current)` (mod.rs:218-227 always sends it). It's instant but also throws away manual edits, and whether OS 2.02 reloads on a Program Change to the patch that's already loaded is unverified.

## 7. Placement

The status line is full (mod.rs:299-392, plus the system keys at 396-468). HOME has room in the name column under the patch name: the column spans x = left+272..right, the name sits at top+40, the category at top+72, and the signal path starts at top+112 (page_home.rs:207-237, 259-260):

```
 ‹ 001 ›   Patch Name
           CATEGORY              AMOUNT ━━━━●━━━━ 25%  [ RANDOM ] [ UNDO ]
 ── signal path ──────────────────────────────────────────────────────────
```

Widgets: outlined `kit::toggle`-style buttons (kit.rs:275), labels with `kit::spaced_label` 7.5 pt INK_SEC, the value in `font_mono` 9.5. kit has no slider, so add `kit::amount_slider` drawn like the FX level bar (2 px TRACK with an ACCENT fill, as in page_fx.rs `draw_column`), with drag and scroll like the BPM readout (mod.rs:333-366) and double-click to reset to the default. If it doesn't fit next to a long category word, give it its own row at top+92 and move the signal path band down a little. Check the fit with the existing preview test `render_native_ui_previews` (mod.rs:772).

## 8. Cards

`SynthState::read_from_machine` returns None unless V-Synth OS 2.02 is running (synth_state.rs:411-428, 518-520), and `native_ui::draw` is only used for `CardMode::VSynth` (editor.rs:472-475).

VC-1 and VC-2 have their own editor working on a byte image (`CardUiState`, native_ui/card/mod.rs:129-227). It has a uniform `Param { offset, min, max, default }` table (card/mod.rs:86-118) and sends one-byte DT1 writes through the same outbox; its readback re-requests dumps when the outbox is idle (worker.rs:635-641). Randomising the cards is mechanically easier but needs its own exclusion lists (D-50 structure, key mode, partial mutes, names).

Recommendation: V-Synth 2.0 only for v1. The card editors can follow later, reusing the same percentage logic over `Param`.

## 9. User decisions (2026-12-04) and what they change

- **Scope: all 16 zones**, plus the patch-wide settings and the three effects. The undo copy is the whole `SynthState`, so it already covers every zone.
- **Types on by default**: oscillator type (Analog/PCM only, never Ext In), analog/PCM wave (PCM only from `catalog.waves`), COSM type, MOD type, structure, MFX/chorus/reverb type and mono/poly are in the roll at default settings. The "never touched" list and the safety limits in section 3 still apply. Params whose range is unknown for the newly rolled type are still skipped.
- **Amount resets each session**: it lives in `NativeUiState` only (default 25%) and is not saved in the plugin state.
- **Slow sending is acceptable, but needs a visible animation** (see below).
- **One undo level** (section 6), covering all zones.

### Throughput with all zones

Per zone, about 102 writes at full scope: 2 × 25 oscillator, 6 MOD/structure, 2 × 16 COSM, 14 amp (TVA switch excluded). That makes 16 × 102 ≈ 1630, plus ~13 patch-wide and FX writes ≈ **1645 messages ≈ 57 s** at the current pacing (about 29 per second). Even a 25% roll moves almost every knob a little, so it still sends ~1400 messages (≈ 48 s). An undo costs the same.

That is much slower than the ~4 s estimated for one zone. Ways to bring it down, in the order I'd try them:
1. **Active zone first**: send the zone being edited first, then the others in order, so what the user is playing changes within ~4 s.
2. **Only zones that can sound**: a zone whose key range is empty never plays. The 15 split points are already read (`zone_splits`, synth_state.rs:548-551), but what an empty range looks like in that data hasn't been checked. Needs a check against real patches before relying on it.
3. **Spike: faster sending to the V-Synth**. The 30 ms pause between messages (`SYSEX_GAP_CYCLES`, card_sysex.rs:27) applies to every card, but no evidence in the repo shows the V-Synth OS needs that long. At 5 ms a roll takes ~15 s.
4. **Spike: multi-byte DT1** for runs of neighbouring settings (section 5). Unverified on the V-Synth.

### Animation while a roll is being sent

The editor repaints every frame while a roll is pending, so these can be driven by the progress count:
- **The RANDOM button** turns into a progress bar: a 2 px ACCENT fill grows along its bottom edge, and the label reads `ROLLING Z03 · 41%`. It shows `UNDOING…` during an undo.
- **A row of 16 dots** under the status line's zone indicator (`ZONE ‹ Z01 ›`, mod.rs:307-313) fills in ACCENT as each zone completes. The zone being edited does not change.
- **Rings and graphs** on the open page move smoothly from the old value to the new one when the readback confirms each change, instead of jumping.
- **The HOME signal path** nodes (OSC, COSM, AMP, FX) pulse in ACCENT while their block is being written.

Progress comes from the readback: the share of target values already present in the latest engine state, with an expected-time fallback so the bar never stalls. Patch and zone changes are blocked until the roll finishes. RANDOM can still be pressed again; the new values replace the waiting ones in the outbox (card_sysex.rs:563-574).

## 10. User decisions, round 2: ~15 s target and muting the output

### Getting to ~15 s

The user accepts about 15 s. That needs a shorter pause between messages, for the V-Synth only:
- Message time is `len × 320 µs + gap` (card_sysex.rs:23-27, 632). With a 5 ms gap, a 13–16-byte DT1 takes 9.2–10.1 ms, so ~1645 messages take **≈ 15.5 s**.
- The gap must become per model: the VC-1/VC-2 keep 30 ms (their readback and name requests were tuned against it). `SysexOutbox::due` (card_sysex.rs:586-594) would take the gap from the model, or the outbox gets a gap field set in `CardSync::new` (worker.rs:573-581).
- **Spike first (unverified):** run a manual test against the user's own OS package (an `#[ignore]` test, so the repo still holds no firmware) that sends a roll at 5 ms and then checks that the readback `SynthState` equals the target. If writes get lost, try 10 ms (≈ 23 s) before going further. Multi-byte DT1 (section 5) stays a later option.
- With the output muted, the "active zone first" ordering is no longer needed; send in table order.

### Muting the output during a roll (and an undo)

Where the audio goes out: `VxtEmulator::process` pops the engine's frames into `self.scratch` and copies them to the host buffer (plugin/src/lib.rs:358-382). The standalone build uses the same `process` (main.rs:8-9).

Design:
- **Keep the engine running.** Mute after `pop_frames`/`render` (lib.rs:359-370) by scaling `scratch`; never skip the pop. The machine has to keep running to apply the queued DT1s, and the worker relies on the ring being drained to know the host is pulling audio (worker.rs:48-50).
- **Click-free fades:** a per-sample gain moving towards its target, 10 ms to fade out, 30 ms to fade back in. Atomics and arithmetic only, no allocation (the plugin is built with `assert_process_allocs`, plugin/Cargo.toml).
- **Signal from the editor:** follow the existing editor-to-audio pattern of PANIC (`all_notes_off` AtomicBool, hub.rs:83, 346-352; read in lib.rs:314). But use a **deadline**, not a bool: the editor stores "muted until" (nanoseconds since a hub epoch) in an `AtomicU64` and pushes it forward by ~500 ms every frame while a roll is pending. If the editor window closes mid-roll, the deadline lapses and the sound comes back by itself within half a second. Cap any single extension so a stuck roll cannot mute for more than ~30 s.
- **Mute before the first write:** the audio thread sets an acknowledgement flag once the gain has reached 0. The editor queues the roll's messages on the first frame after that flag is set, or after 50 ms if no audio block arrives (the host may be stopped). This avoids hearing the first changes before the fade-out.
- **Unmute after the patch settles:** once the readback matches the target (or the expected time plus a margin has passed), wait ~150 ms for the firmware to apply its new DSP settings, then fade in.
- **Held notes stay held.** Notes keep playing silently and come back with the new sound on fade-in, which lets the user hear the result straight away. PANIC still works during a roll.
- **Animation:** while muted, a small "MUTED" tag (ACCENT, 7.5 pt) sits next to the progress label on the RANDOM button, so silence is not mistaken for a fault.
- **Better progress (optional engine change):** have the worker publish the outbox length in `Shared` (engine/src/shared.rs) so the editor shows the exact number sent. The readback still confirms the values were applied.

Tests (synthetic, no firmware): the gain ramp reaches 0 within the fade length and never jumps; an expired deadline unmutes; frames are still popped while muted; the mute is acknowledged before any roll message is queued.
