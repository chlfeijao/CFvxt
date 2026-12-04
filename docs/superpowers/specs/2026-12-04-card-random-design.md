# Random patch for the VC-1 and VC-2 card editors

## Why

The V-Synth editor's HOME page has RANDOM, an AMOUNT slider and UNDO
([random patch design](2026-12-04-random-patch-design.md)). The VC-1 (D-50) and VC-2 (Vocal Designer)
editors have none, and the user noticed. The goal is the same tool on both card HOME pages, working
the same way, and fast: a roll should land in about a second, as on the V-Synth.

## Goals

- RANDOM, AMOUNT and UNDO on the VC-1 and VC-2 HOME pages, looking and behaving like the V-Synth ones
  (outlined buttons, 2 px ACCENT progress along RANDOM, `ROLLING · 41%` / `UNDOING…`, `MUTED` tag).
- The output is muted during a roll or an undo, using the existing mute (fade, deadline, 30 s cap).
- About 1 s per roll on the VC-1 and about 2 s on the VC-2.
- One level of undo, which puts back the whole card image as it was before the first roll.

## Non-goals

- No new engine pacing: the cards keep cable speed with a 30 ms gap (fast enough, see below).
- No MFX/chorus/reverb *parameter* rolling (their meaning depends on the type and is not modelled),
  as on the V-Synth.
- No saved amount: it resets each session (default 25 %), as on the V-Synth.

## Anti-goals

- A roll must never leave the card silent or out of tune: names, key mode, split, octave shifts, fine
  tune, bend range, porta and hold modes, chase switch, total volume, partial mutes and the TVA end
  level are never touched, and levels have floors.
- No Roland data in the repo: tests use synthetic images; the firmware test needs the user's OS ZIP.

## What the firmware test showed (2026-12-04, VC-1/VC-2 firmware from OS 2.02)

A throwaway test rolled every table parameter and sent the changes as one DT1 per run of at most
128 bytes per block (bytes between changed ones resent unchanged), then requested a dump.

- **VC-1:** 303 parameters in 7 messages (~380 bytes); drained in 0.4–0.9 s; every byte read back,
  structure changes included. One stage is enough.
- **VC-2:** ~340 bytes in 5 messages, drained in ~0.3 s.
  - A **type change** (algorithm `00`, MFX type, chorus type, reverb type) loads that type's
    defaults over the bytes after it, even those sent in the same message. So types go first, the
    card is read back, and the values are written on top of what it reports.
  - Some values **never stick** whatever way they are sent (one byte per message gives the same
    result): OSC 1 offsets `0x11..=0x17` of the carrier, OSC 2 `0x27..=0x29`, the whole modulator.
    Probably the algorithm does not use them; not verified per algorithm.
  - **Vocoder TONE** (`05 0D`) read back values that were never sent (36 and 56 for 75 and 45).
    Unexplained, so it is left out of the roll.

## Approaches considered

1. **One DT1 per parameter, as the card pages send today.** Simple, but ~12 s per VC-2 roll at the
   card's 30 ms gap. Rejected: too slow.
2. **Block writes in one stage on both cards.** Works on the VC-1; on the VC-2 every type change
   wipes the values sent with it. Rejected for the VC-2.
3. **Block writes; on the VC-2 two stages: types, read back, then values (chosen).** ~1 s on the
   VC-1, ~2 s on the VC-2, and the values land on what the card really holds after the type change.

Reuse: the V-Synth's run state machine is tied to `SynthState`, zones and per-zone progress, so the
cards get their own, smaller one with the same phases and the same mute actions. The PRNG, the amount
default, the roll formula and the HOME controls' drawing are shared.

## Design

### The roll

Each card has a table of rollable entries over its existing `Param`s (absolute offsets), each with a
kind and a stage:

- **Cont { lo, hi }** — `new = cur + amount·(U − cur)`, `U` uniform over `lo..=hi`, rounded and
  clamped to `lo..=hi` (so a value outside the safe range is pulled into it even at low amounts).
- **Choice** — with probability `amount / 2`, a uniform pick over the param's `min..=max`.
- **Stage** — `Type` for the VC-2 algorithm, MFX, chorus and reverb types; `Value` for everything
  else. The VC-1 has only `Value` (structure and reverb type included: one stage works there).

`amount == 0` rolls nothing. The roll is deterministic for a seed (tests). The safe ranges and
exclusions are listed in the plan (Task 2), chosen so a roll keeps the card audible and in tune.

### The messages

From a base image to a target image: per block, the bytes from the first to the last changed byte, cut
into DT1s of at most 128 data bytes, with the unchanged bytes in between taken from the target (they
equal the base). After the writes, the run queues the card's dump requests (`card_sysex::dump_requests`)
so the readback arrives at once instead of after the engine's 1.5 s idle refresh.

### The run

A state machine on `CardUiState`, ticked once per frame from `card::draw`:

`Muting` (until the output is acknowledged muted, or 50 ms) → `Sending` (writes + dump requests
handed over; ends when the engine's queue is empty, or after `bytes × 1 ms + 5 s`) → `Settling` (ends
when the readback equals the target on every block byte, or when no newer image has arrived for 400 ms
since the queue emptied, or after 2 s) → `Unmuting` (150 ms) → done.

On the VC-2, when the roll (or the undo) changes a type: a first `Sending`/`Settling` pass writes only
the type bytes, then the value pass is built on the readback image (the rolled values written over it)
and sent. Progress shows the first pass as 0–50 % and the second as 50–100 %; one pass is 0–100 %.

While a run is in progress, engine images go to the run (for settling and rebasing), not into
`local`; `local` shows the target. When the run ends, `local` re-reads the engine's image, so values
the card held fixed show what the card really has. Program changes (chevrons, wheel, PATCHES) are
ignored while a run is in progress; a program change drops the undo snapshot. RANDOM pressed while a
run is in progress is ignored (a card run takes 1–2 s, so the V-Synth's "replace the pending roll" is
not needed).

UNDO writes the snapshot image back with the same message builder over every block byte (so MFX,
chorus and reverb parameters reset by a type change come back too), in two passes on the VC-2 when a
type differs.

### The screens

The controls row (`AMOUNT` slider, RANDOM 112 px, UNDO 48 px, ending at the content's right edge) sits
in the name column:

- **VC-1:** row centred at `top + 104` from `left + 200`; the UPPER/LOWER lanes move from `top + 112`
  and `top + 160` to `top + 144` and `top + 188`, the crossfader from `top + 220` to `top + 244`.
- **VC-2:** row centred at `top + 96` from the name's x (`left + 232`); nothing else moves.
- `MUTED` sits 20 px above RANDOM while the output is muted.

The drawing is shared with the V-Synth HOME row (one helper in `kit`), so the three look the same.

## Left to the builder

Names of private helpers, the exact test split, and how the shared drawing helper is parameterised.
