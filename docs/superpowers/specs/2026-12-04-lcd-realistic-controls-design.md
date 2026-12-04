# LCD skin: realistic controls

## Intent

The LCD skin copies the hardware front panel. Its controls read as flat placeholders: oversized
grey knobs with sparse ticks, flat key caps, plain circles for jacks. The goal is that each control
looks like the part in the reference photo, at a glance and at 2x.

## Goals

- Edit knobs E1–E8 and INPUT/VOLUME sized and shaped like the photo's: dense tick ring, black
  ribbed skirt with a white index, domed silver cap with a dark notch.
- VALUE dial: black knurled rubber knob in a thin dark-chrome ring.
- Keys: dark caps in bright metal surrounds; number and BANK keys carry a red lens bar that glows
  when lit; caps sink when pressed.
- Hardware details: MIC combo jack (latch, screw), nickel PHONES jack, metal USB-B port, chrome LED
  bezels, PC CARD slot lip, Hi-Z slide, POWER rocker in a frame.

## Non-goals and anti-goals

- No change to click areas, input behaviour, encoder travel (±135°) or the screen position.
- No bitmap taken from the photo, no logo or product lettering.
- No per-frame cost worth noticing: everything heavy is rasterised once.

## Approaches

1. **Static parts in the chassis, moving parts in egui (chosen).** Everything rotationally
   symmetric or fixed (tick rings, skirts, spun caps, surrounds, jacks) goes into the Canvas
   chassis, lit from a fixed top-left light. Only the cap notch and the skirt index rotate, painted
   in egui. Key caps are pre-rendered sprites (up, down, lens lit) drawn by egui as images.
2. Everything in egui meshes: flexible but gradients and soft shadows are poor and costly per frame.
3. Bitmaps cut from the photo: rejected, the repo carries no Roland images.

## Design

- **Knob (E1–E8, INPUT, VOLUME)**, radii as fractions of the control's `r`: ticks 0.88–1.06 r,
  21 ticks from −135° to +135°, alternating long/thick and short/thin, the 0° tick longest;
  ribbed black skirt to 0.70 r with a soft drop shadow; top of the body to 0.58 r; spun silver cap
  0.44 r with concentric rings and a fixed specular highlight. Per frame: a dark V notch at the cap
  edge and a white index on the skirt (0.62–0.80 r), both at the knob's angle.
- **VALUE dial**: dark-chrome ring 0.98 r, black rubber body with a knurled edge (fine teeth) and a
  matte top; the dimple stays a per-frame concave dot.
- **Keys**: the surround (light grey ring, top-left bright) in the chassis; the cap is a sprite
  per cap size and state: up, down (one px lower, darker, smaller highlight), and for lens caps
  the red lens off (dark maroon bar) and lit (soft red glow ellipse).
- **Jacks and the rest** as in the goals, drawn in the chassis.
- **Preview**: a test renders the whole panel (chassis plus moving parts) to PNG, compared with
  the photo before installing.

## Left to the builder

Exact colours and blur sizes, sprite sheet layout, and the order of drawing inside each control.
