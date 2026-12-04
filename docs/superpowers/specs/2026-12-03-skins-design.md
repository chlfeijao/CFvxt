# Skins: HD instrument face and LCD hardware copy

## Intent

Two ways to see the same emulated synth.

- **HD** is a modern instrument face for people who want to edit sounds comfortably: a dark,
  matte, industrial device with one large screen, very few controls, thin white line graphics and a
  single orange accent. The screen is the editor (the native synth UI), not the firmware's LCD.
- **LCD** is a control-for-control copy of the hardware front panel around the firmware's own
  320×240 screen, for people who want the original experience.

## Decisions

- No Roland logo and no "V-Synth XT" lettering anywhere (both are trademarks). Control labels
  (MODE, EXIT, E1…E8 and so on) are fine.
- Everything is drawn in code: no images of the hardware or of the references ship. Static parts
  are rasterized once with `skin::chassis::Canvas` and cached; moving parts (dial and knob
  rotation, pressed buttons, lit lenses, the screen) are painted with egui each frame.
- Each skin owns one file in `crates/plugin/src/panels/` (`hd.rs`, `xt.rs`) with its layout,
  painting and input, and draws the screen with `editor::screen_area(ui, state, snap, rect)`.
  Shared input helpers live in `editor.rs`: `sync_switch`, `turn_dial`, `turn_knob`,
  `update_pen` (any rect size), `draw_lcd`, `readouts`, `set_skin_mode`, `hit`.
- Window size per skin: HD stays 1040×606; LCD is wider (about 1560×572, the hardware's 2.73:1).
  Switching skins asks the host to resize (nih_plug_egui is vendored to expose that).

## HD

References: the images in `/Users/nikitagriaznov/Downloads/vsynth/*.jpg` except
`v_synthxt_front_gal.jpg` (not shipped, not copied into the repo).

- **Look:** graphite body (#2B2B2E → #232326) with fine grain, a soft edge highlight and four small
  hex screws in the corners. Labels are tiny, grey, uppercase, letter-spaced. One accent colour:
  orange #FF5A1F. Dotted grids and bold geometric shapes as quiet decoration.
- **Screen:** the native UI's 640×480 area at (40,40), in a black recessed bezel with rounded
  corners and a thin light edge line.
- **Right column (x 720…1016):** a small mark "VXT" and a four-dot indicator at the top; one
  large main dial (about 200 px): dark ring well with fine ticks, flat graphite cap crossed by a
  diagonal bar that is light grey with an orange tip, rotating with the dial; soft orange glow ring
  while hovered or turning. It is the VALUE dial (patch up/down). Below it: a −/+ capsule pair
  (DEC / INC), a round orange PANIC button and a small round SETUP button.
- **Status:** one quiet line under the screen (state, speed, drop-outs, latency) with a dot LED.
- **No** E1–E8 knobs, number keys, arrows, MODE/MENU/EXIT in HD: the screen edits directly.
- **Screen restyle (native UI):** black background, white 1 px line art, grey secondary text,
  orange only for the selected or active thing. Big numerals for the patch number and name,
  envelopes and LFOs as white polylines, on-screen knobs as thin circles with a tick, values in the
  mono font, dotted-grid backgrounds in graph wells. Replace the cobalt, mint, amber, cyan and
  violet accents with white, greys and the one orange.
- **VC-1 and VC-2 cards (phase 2):** until they have native editors, HD shows the card's firmware
  LCD scaled into the same bezel. Phase 2 adds native editors for them, reading parameters back
  with SysEx RQ1 requests (the firmware's MIDI output is already captured in `sci_out`) and writing
  them with DT1, using the D-50 and VC-2 MIDI implementations.

## LCD (hardware copy)

Reference: `/Users/nikitagriaznov/Downloads/vsynth/v_synthxt_front_gal.jpg` (1680×616, not
shipped). The panel is that layout at about 0.93 scale, with the firmware LCD at exactly 320×240
logical points (crisp on 2× displays).

- **Working controls:** V-CARD (`Switch::Transform`), PREVIEW, KEY PAD (`KeyFunc`), 1–10,
  BANK−/BANK+ (red lenses that light while pressed), MODE, CTRL, EXIT, DEC, INC, the four arrows,
  SHIFT, the VALUE dial (turn = dial steps, click = ENTER), E1–E8 (edit knobs 0–7), LCD touch and
  scroll-to-dial.
- **Decorative:** rack ears with slots and silver handles, INPUT and VOLUME knobs, MIC jack and
  Hi-Z switch, PEAK/MIDI/USB LEDs, USB and PHONES jacks, LCD CONT knob, PC CARD slot, POWER rocker.
- **Plugin extras, kept discreet:** SETUP, PANIC and the status line sit small on the left rack
  ear.

## Left to the builders

Exact coordinates, shading recipes and hover hints, within the above.

## HD editor, redesigned (2026-12-03, second pass)

The HD editor does not follow the firmware LCD's page layout. It follows the references: one big
thing per screen (a huge numeral, a waveform, a curve, a circle with a dot), tiny grey uppercase
labels, lots of black, orange only for the one active thing. The data it edits and the SysEx it
sends stay as they are (`NativeUiState`, `SynthState`, the existing `dt1_*` emitters).

**Frame (640×480):** a 24 px status line at the top (tiny grey caps: zone, structure, mono/poly,
tempo, octave; values in mono, clickable where they were before), a 40 px navigation line at the
bottom, the page in between with 24 px side margins on an 8 px grid. No boxes around groups:
whitespace and 1 px hairlines separate them.

**Navigation:** six pages, mono caps words spread across the bottom line: HOME, PATCHES, OSC,
FILTER, AMP, FX. The active one is ink with a small orange dot above it, the rest grey.

**Kit (shared widgets):**
- *Value ring*: a 1 px circle with a solid white dot riding the ring at the value's angle
  (−135°…+135°, like the circle-and-dot reference), the value in mono numerals in the middle and a
  tiny label under it. Drag up/down or scroll to change, double-click to reset. While dragged the
  dot and the arc from the start angle to the dot turn orange. Two sizes (about 64 and 44 px).
- *Big numeral*: mono, 64–96 px, white; an optional tiny grey unit or label beside it.
- *Spaced label*: tiny uppercase grey text with letter spacing drawn per character.
- *Segment selector*: words or numerals in a row ("1  2  MOD"), the active one orange.
- *Toggle*: a small outline capsule; on = ink with a dot, off = muted.
- *Line graph well*: a dotted grid with a white 1.5 px polyline and optional draggable nodes
  (white dots, orange while dragged).

**Pages:**
- *HOME:* the patch number huge (about 96 px) top left with thin prev/next chevrons, the name
  (about 28 px) and category beside it. Under it the signal path as one line of hairline circles
  with labels (OSC 1 and OSC 2 stacked, MOD, COSM 1, COSM 2, AMP, FX): white when on, muted when
  off; clicking one opens its page. Along the bottom the eight E1–E8 controls of the patch (the
  ones numbered 1–8 on the old play page) as value rings.
- *PATCHES:* the patch numbers as a grid of mono numerals (8 columns × 8 rows per page, like the
  numeral-grid reference), the current patch orange, the hovered one white with its name shown big
  in the header. Small page tabs for each block of 64 and the search field top right. A click loads
  the patch.
- *OSC:* a segment selector "1  2  MOD" top left, the type and wave name big beside it (the wave
  name opens the existing picker). The hero is a large line-art waveform across the page on a dotted
  grid (analog: the shape drawn from the wave, pulse width and fat; PCM: a symmetric stylised
  audio wave). Under it the oscillator's parameters as value rings (pitch, fine, level, then the
  type's own: PW, fat, detune, sub or time, formant), and a quieter row for LFO/ENV depths. MOD
  shows the mode name big and its rings.
- *FILTER:* a segment selector "1  2" for COSM 1/2, the type name big. For filter types the hero
  is a frequency-response curve you drag directly (left/right = cutoff, up/down = resonance); for
  other types the hero is the type name with its main two parameters as large rings. Under it the
  remaining parameters as rings, the envelope as a small line graph and the LFO rate.
- *AMP:* the hero is the TVA envelope full width with draggable nodes (attack and decay times,
  sustain level, release time), A D S R as big numerals under it, LEVEL and PAN rings, the LFO.
- *FX:* three columns, MFX, CHORUS, REVERB: type name (MFX opens the existing picker), an on/off
  toggle, the level as a big numeral over a thin bar, and the sends.

**VC-1 and VC-2 (phase 2):** their native editors follow this same kit and frame. See below.

## VC-1 (D-50) and VC-2 (Vocal Designer) editors (2026-12-03)

**Data path.** Both cards answer Roland RQ1 with DT1 and accept DT1 writes (checked on the cached
VC-1 snapshot: a DT1 to the upper tone's name read back changed on the next RQ1). The engine keeps
a byte image of the card's temporary area, filled from the DT1s the firmware sends on MIDI OUT
(`sci_out`), re-requested after the card boots and after every program change, and published like
`SynthState` with a generation counter (`EngineHandle::card_image`). Outgoing SysEx is paced, one
message at a time (two messages in one burst lost the write). The UI reads parameters from that
image and writes single-byte DT1s, with the same optimistic local copy and 350 ms echo hold as the
V-Synth editor. Addresses come from the cards' published MIDI implementations; no firmware or
patch data is copied.

- VC-1: model 14H, 3-byte addresses; temporary area 00 00 00 to 00 03 3F as seven 64-byte blocks
  (upper partial 1, upper partial 2, upper common, lower partial 1, lower partial 2, lower common,
  patch). Names use the D-50's 64-character set.
- VC-2: model 00 00 0DH, 4-byte addresses; temporary patch at 10 00 00 00 with common, carrier,
  modulator and vocoder blocks.

**Shared shape.** Same 640×480 frame, kit and rules as the V-Synth editor: status line on top, six
words in the nav line, one hero per page, value rings, big numerals, orange for the one active
thing. Each parameter is a row in a descriptor table (block, offset, range, how to show it: plain,
signed with a centre, note name, list of words); the pages place rings and segments from the table,
so the pages hold layout, not byte arithmetic. In HD with a VC card the native editor replaces the
firmware LCD once the first image is in; the LCD / UTIL button still switches to the firmware LCD.

**VC-1 (D-50).** A D-50 patch is two tones (upper and lower); each tone is a common block and two
partials; the structure (1–7) says which partials are synth (S) or PCM (P) and whether they are
ring-modulated.
- *Status line:* TONE `U L` (orange is the tone being edited), PARTIAL `1 2`, KEY MODE readout,
  LCD / UTIL.
- *Nav:* HOME, TONE, WG, TVF, TVA, PATCH.
- *HOME:* the patch number huge (D-50 style 11–88, with prev/next chevrons sending program
  changes), the patch name (18 characters) beside it with the key mode under it. Under that, two
  signal lanes, UPPER and LOWER: tone name, then the structure drawn as two partial circles marked
  S or P joined by `+` or a ring-mod `×`, a partial circle muted when its partial is off (click to
  toggle the mute), then CHORUS and REVERB. A horizontal crossfader between the lanes is the tone
  balance. Along the bottom eight rings: U CUTOFF, U RESO, L CUTOFF, L RESO (partial 1 of each
  tone), CHORUS, REVERB, BALANCE, VOLUME.
- *TONE (common of the selected tone):* a selector `P-ENV  LFO  EQ·CHORUS`. P-ENV: the pitch
  envelope as a line graph around a centre line (L0, T1/L1, T2/L2, T3/sustain, T4/end), draggable,
  with velocity and time keyfollow rings. LFO: three rows, LFO 1–3, each a wave segment
  `TRI SAW SQU RND`, rate and delay rings and the sync segment; the pitch-mod depths (LFO, lever,
  aftertouch) as rings. EQ·CHORUS: low freq / gain, high freq / Q / gain, then chorus type 1–8,
  rate, depth, balance. The structure is picked here too, as seven small glyphs in a row.
- *WG (selected partial):* for a synth partial a segment `SQU SAW` and the hero waveform drawn from
  it and the pulse width; for a PCM partial the wave number huge (1–128). Rings: COARSE (note
  name), FINE, KEYFOLLOW, PW, PW VELO, PW AFT, PW LFO and its depth; the three modulation modes
  (LFO, P-ENV, BENDER) as small segments.
- *TVF:* the hero is the 5-time envelope (T1–T5, L1–L3, sustain, end) with draggable nodes; under
  it CUTOFF and RESO as big numerals, then rings: KEYF, BIAS POINT, BIAS LEVEL, ENV DEPTH, ENV VELO,
  DEPTH KF, TIME KF, LFO and its depth, AFT.
- *TVA:* same layout as TVF for the amplitude envelope; LEVEL big, then VELO, BIAS POINT, BIAS
  LEVEL, VELO FOLLOW, TIME KF, LFO and its depth, AFT.
- *PATCH:* key mode as a segment of nine words, the split point on a small drawn keyboard (drag
  the marker), upper / lower key shift and fine, bender range, aftertouch bend, portamento
  (switch, mode, time), hold mode, output mode, reverb type (number 1–32) and balance, total
  volume, tone balance, chase (switch, mode, level, time).

**VC-2 (Vocal Designer).**
- *Status line:* ALGO number, MONO / POLY, BPM, LCD / UTIL.
- *Nav:* HOME, CARRIER, MOD, VOCODER, EQ, FX.
- *HOME:* the patch number huge with chevrons (program changes) and the name (12 characters).
  The signal path as hairline circles: MIC → VOCODER, with CARRIER (OSC 1, OSC 2 stacked, GROWL)
  feeding it, then MFX, CHORUS, REVERB; white when switched on. Eight rings along the bottom:
  OSC 1 FORMANT, OSC 2 FORMANT, VOCODER, NATURAL, ATTACK, RELEASE, MFX, REVERB.
- *CARRIER:* selector `OSC 1  OSC 2  GROWL`. An oscillator shows its formant style big (FLAT,
  OPERA, CELESTL, AMEN, CLASSIC, GIRLS, CHILDREN, WIDE, BLUES, MANHATTN, IMPROV; click steps or
  opens a list), then rings: FORMANT, FORMANT KF, DETUNE, PW, SUB (segment OFF −2 −1 0) and SUB
  LEVEL, LEVEL, PAN, VIBRATO DEPTH; OSC 2 adds its switch, COARSE and FINE. GROWL: switch,
  intensity, speed and their mod depths. Portamento, glide and bender as a quieter bottom row.
- *MOD (modulator):* key mode segment `NORMAL  ALWAYS-ON`, the oscillator's pitch, time and formant
  as big rings, tempo sync toggle, level, and each one's control depth.
- *VOCODER:* the formant type big (16 names: FLAT, HARD, MEDIUM, SOFT, SPEAK, FAT, CLEAR, HUSKY,
  CHILD, MALE1, MALE2, STMALE1–3, STFEM1–2), an attack/release graph as the hero, then NATURAL
  LEVEL, NATURAL REVERB SEND, VOCODER LEVEL, UNVOICE DETECT, UNVOICE LEVEL, TONE, HOLD, and the
  AUTO NOTE ON toggle.
- *EQ:* the carrier's two parametric bands drawn as one response curve (drag the two nodes:
  left/right = frequency, up/down = gain; scroll = Q), with the values as rings under it.
- *FX:* the V-Synth editor's three columns (MFX, CHORUS, REVERB): type number, switch, level and
  sends. Their per-type parameters stay on the firmware LCD for now.

**Not in this pass:** patch lists for the cards (their stored patches need their own requests),
system settings, writing patches to memory (the firmware LCD does these).


## HD panel without the value wheel (2026-12-03)

The HD editor edits every value on its own screen, so the HD panel no longer carries the right
column: the VALUE wheel, DEC and INC, the four LEDs and the VXT mark are gone, and so is the dotted
grid. The panel is 720 x 606 (it was 1040 x 606). SETUP and PANIC are the only controls left, in
the bottom row right of the status well: the status well spans x 40 to 552, SETUP sits at x 585 and
PANIC at x 636, and their labels are centred under them.

Mouse-wheel over the firmware LCD still turns the value dial, so the LCD skin keeps its hardware
wheel and its INC and DEC keys. Only the HD face drops them.


## HD screen fills the window (2026-12-03)

The HD skin has no frame: no chassis body, bezel, status well or PANIC and SETUP button textures.
The window is the 640 × 480 screen at 100 %. It opens at 125 % (800 × 600), and the corner grip
scales it.

The LCD, SETUP and PANIC keys form one group at the right end of each native editor's status
line. SETUP's gear hub is the engine light; its tooltip carries the state, speed, drop-outs and
latency.

While the loading view or the firmware's LCD fills the screen, the same keys float in the top-right
corner on a dark backing.
