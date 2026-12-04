//! MATRIX page: the eight modulation slots of the patch. Each slot routes one source to two
//! destinations, each with a signed sense. Rows follow the approved mockup (1000 × 750, scaled by
//! 0.64 onto the 640 × 480 canvas). The CONTROLLERS strip below the rows is drawn by a later section,
//! and [`STRIP_H`] keeps that space free.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "slot indices and 7-bit matrix values are small; geometry stays in screen points"
)]

use nih_plug_egui::egui::{self, Align2, Color32, Painter, Pos2, Rect, Sense, Stroke, Vec2};
use vxt_engine::synth_state::{
    MATRIX_SLOTS, MatrixField, MatrixSlot, SynthCatalog, addr_patch_common, dt1_biased, dt1_u7, matrix_pid,
};

use super::kit::{self, RingSize, RingSpec};
use super::matrix_labels::{self, Group};
use super::theme::{self, font_mono};
use super::{ActivePicker, NativeAction, NativeUiState};

/// Height kept free at the bottom of the page for the CONTROLLERS strip.
pub(super) const STRIP_H: f32 = 80.0;

/// Mockup units to screen points.
const K: f32 = 0.64;
/// The mockup's origin, in screen points from the top-left of the canvas to the page rect's
/// top-left corner: the rect starts 24 pt in from the left and 40 pt down (status line and padding).
const ORIGIN: Vec2 = Vec2::new(24.0, 40.0);

/// Highest source and destination value the firmware stores.
const SOURCE_MAX: i32 = 108;
const DEST_MAX: i32 = 78;
/// Sense range: signed, stored with an offset of 64.
const SENS_MAX: i32 = 63;
const SENS_BIAS: i32 = 64;

/// Centre line of the first row, and the distance between rows (mockup units).
const ROW0: f32 = 196.0;
const ROW_H: f32 = 48.0;
/// Centre x of each destination's sense ring; the value text sits beside it and the label after it.
const DEST_RING_X: [f32; 2] = [300.0, 640.0];
const VALUE_DX: f32 = 24.0;
const DEST_LABEL_DX: f32 = 80.0;
/// Widths the labels may take, in mockup units.
const SOURCE_X: f32 = 90.0;
const SOURCE_LABEL_W: f32 = 186.0;
const DEST_LABEL_W: f32 = 236.0;

/// Source groups in picker order, with their headings. `OFF` has no heading: its one entry says it.
const SOURCE_GROUPS: [(Group, &str); 5] = [
    (Group::Off, "OFF"),
    (Group::Cc, "MIDI CC"),
    (Group::BendAft, "BEND / AFT"),
    (Group::VeloKey, "VELO / KEY"),
    (Group::Controllers, "CONTROLLERS"),
];
/// Destination groups in picker order, with their headings.
const DEST_GROUPS: [(Group, &str); 7] = [
    (Group::Off, "OFF"),
    (Group::Osc1, "OSC 1"),
    (Group::Osc2, "OSC 2"),
    (Group::Cosm1, "COSM 1"),
    (Group::Cosm2, "COSM 2"),
    (Group::Amp, "AMP"),
    (Group::Fx, "FX"),
];

/// The painter of the rows (clipped above the strip) and the page rect, with the mockup's
/// coordinates mapped onto it.
struct Canvas {
    painter: Painter,
    rect: Rect,
}

impl Canvas {
    /// The screen point of mockup position `(x, y)`.
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.rect.min + (Vec2::new(x, y) * K - ORIGIN)
    }

    /// Text on the mockup baseline `base`, at mockup `x`, in mockup font size `size` and letter
    /// spacing `spacing`.
    fn text(&self, x: f32, base: f32, size: f32, spacing: f32, text: &str, color: Color32) {
        let pos = self.at(x, base - 0.36 * size);
        let _ = kit::spaced_label(&self.painter, pos, Align2::LEFT_CENTER, text, size * K, spacing * K, color);
    }

    /// `text` cut short with an ellipsis so that it, spaced as [`Canvas::text`] spaces it, fits
    /// `max_w` mockup units.
    fn fit(&self, text: &str, size: f32, spacing: f32, max_w: f32) -> String {
        let font = font_mono(&self.painter, size * K);
        let (max, sp) = (max_w * K, spacing * K);
        let width = |s: &str| kit::text_width(&self.painter, &font, s) + sp * s.chars().count().saturating_sub(1) as f32;
        if width(text) <= max {
            return text.to_owned();
        }
        let mut shown = text.to_owned();
        while !shown.is_empty() && width(&format!("{shown}…")) > max {
            shown.pop();
        }
        format!("{shown}…")
    }
}

/// One row of the matrix as its cells see it.
#[derive(Clone, Copy, Debug)]
struct Row {
    /// Slot index, `0..MATRIX_SLOTS`.
    slot: usize,
    /// Centre line of the row, in mockup units.
    yc: f32,
    /// The source is OFF: the row is dimmed but stays editable.
    off: bool,
}

/// Draw the MATRIX page inside `rect` (the 640 × 400 content area, below the page's top padding).
pub fn draw(ui: &mut egui::Ui, rect: Rect, state: &mut NativeUiState, _catalog: Option<&SynthCatalog>, actions: &mut Vec<NativeAction>) {
    let rows_rect = Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.bottom() - STRIP_H));
    let cv = Canvas { painter: ui.painter().with_clip_rect(rows_rect), rect };

    cv.text(36.0, 98.0, 40.0, 6.0, "MATRIX", theme::INK);
    let used = in_use(&state.local.matrix);
    cv.text(38.0, 125.0, 16.0, 3.0, &format!("{used} OF {MATRIX_SLOTS} IN USE"), theme::INK_SEC);
    cv.text(SOURCE_X, 162.0, 15.0, 3.0, "SOURCE", theme::INK_MUTED);
    cv.text(284.0, 162.0, 15.0, 3.0, "DESTINATION 1 · SENS", theme::INK_MUTED);
    cv.text(624.0, 162.0, 15.0, 3.0, "DESTINATION 2 · SENS", theme::INK_MUTED);
    for k in 0..MATRIX_SLOTS {
        let y = 172.0 + ROW_H * k as f32;
        cv.painter.line_segment([cv.at(38.0, y), cv.at(962.0, y)], Stroke::new(1.0_f32, theme::HAIRLINE));
    }

    for (slot, m) in state.local.matrix.into_iter().enumerate() {
        let row = Row { slot, yc: ROW0 + ROW_H * slot as f32, off: is_off(m.source) };
        let number_color = if row.off { theme::INK_MUTED } else { theme::INK };
        cv.painter.text(cv.at(38.0, row.yc), Align2::LEFT_CENTER, (slot + 1).to_string(), font_mono(&cv.painter, 26.0 * K), number_color);

        source_cell(ui, &cv, state, row, m.source);
        for (d, (dest, sens)) in [(m.dest1, m.sens1), (m.dest2, m.sens2)].into_iter().enumerate() {
            sense_cell(ui, &cv, state, actions, row, d, sens);
            dest_cell(ui, &cv, state, row, d, dest);
        }
    }
}

/// The source's short label over its words. Clicking either opens the source picker.
fn source_cell(ui: &egui::Ui, cv: &Canvas, state: &mut NativeUiState, row: Row, source: u8) {
    let (short, words) = matrix_labels::source(source).map_or(("?", ""), |l| (l.short, l.words));
    let hit = Rect::from_min_max(cv.at(SOURCE_X - 6.0, row.yc - 22.0), cv.at(SOURCE_X + SOURCE_LABEL_W, row.yc + 22.0));
    let resp = ui.interact(hit, ui.id().with(("mx_source", row.slot)), Sense::click());
    let short_color = if row.off {
        theme::INK_MUTED
    } else if resp.hovered() {
        theme::ACCENT
    } else {
        theme::INK
    };
    cv.text(SOURCE_X, row.yc - 3.0, 19.0, 2.0, short, short_color);
    let words = cv.fit(words, 14.0, 2.0, SOURCE_LABEL_W);
    cv.text(SOURCE_X, row.yc + 15.0, 14.0, 2.0, &words, if row.off { theme::INK_MUTED } else { theme::INK_SEC });
    if resp.clicked() {
        state.picker_search.clear();
        state.picker = Some(ActivePicker::MatrixSource { slot: row.slot as u8 });
    }
}

/// The sense of destination `d` as a small signed ring, with its value beside it. A change is
/// written to the engine.
fn sense_cell(ui: &mut egui::Ui, cv: &Canvas, state: &mut NativeUiState, actions: &mut Vec<NativeAction>, row: Row, d: usize, sens: i8) {
    let cx = DEST_RING_X[d];
    let ring = Rect::from_center_size(cv.at(cx, row.yc), Vec2::splat(RingSize::Mini.diameter()));
    let spec = RingSpec { label: "", value: i32::from(sens), min: -SENS_MAX, max: SENS_MAX, default: 0, signed: true };
    let changed = kit::value_ring(ui, &format!("mx_sense{d}_{}", row.slot), ring, RingSize::Mini, &spec);
    if let Some(v) = changed {
        let field = if d == 0 { MatrixField::Sens1 } else { MatrixField::Sens2 };
        let bytes = write(state, row.slot, field, v);
        state.emit(actions, bytes);
    }
    let shown = changed.unwrap_or(i32::from(sens));
    let color = if row.off || shown == 0 { theme::INK_MUTED } else { theme::INK };
    cv.painter.text(cv.at(cx + VALUE_DX, row.yc), Align2::LEFT_CENTER, sens_text(shown), font_mono(&cv.painter, 17.0 * K), color);
}

/// The destination's short label over its words. Clicking either opens the destination picker.
fn dest_cell(ui: &egui::Ui, cv: &Canvas, state: &mut NativeUiState, row: Row, d: usize, dest: u8) {
    let label = matrix_labels::dest(dest);
    let (short, words) = label.map_or(("?", ""), |l| (l.short, l.words));
    let off = row.off || label.is_some_and(|l| l.group == Group::Off);
    let x = DEST_RING_X[d] + DEST_LABEL_DX;
    let hit = Rect::from_min_max(cv.at(x - 6.0, row.yc - 22.0), cv.at(x + DEST_LABEL_W, row.yc + 22.0));
    let resp = ui.interact(hit, ui.id().with(("mx_dest", row.slot, d)), Sense::click());
    let short_color = if off {
        theme::INK_MUTED
    } else if resp.hovered() {
        theme::ACCENT
    } else {
        theme::INK
    };
    cv.text(x, row.yc - 3.0, 17.0, 1.0, short, short_color);
    let words = cv.fit(words, 14.0, 2.0, DEST_LABEL_W);
    cv.text(x, row.yc + 15.0, 14.0, 2.0, &words, if off { theme::INK_MUTED } else { theme::INK_SEC });
    if resp.clicked() {
        state.picker_search.clear();
        state.picker = Some(ActivePicker::MatrixDest { slot: row.slot as u8, second: d == 1 });
    }
}

/// Signed text of a sense: `+40`, `-12`, `0`.
fn sens_text(v: i32) -> String {
    if v > 0 { format!("+{v}") } else { v.to_string() }
}

/// Whether a source value is OFF: the label is OFF (value 0, or the hole at 32). Unknown values
/// are not OFF.
fn is_off(source: u8) -> bool {
    matrix_labels::source(source).is_some_and(|l| l.group == Group::Off)
}

/// The number of slots whose source is not OFF.
pub(super) fn in_use(m: &[MatrixSlot; MATRIX_SLOTS]) -> usize {
    m.iter().filter(|s| !is_off(s.source)).count()
}

/// Set one field of `slot` in the local copy and return its `SysEx` `DT1`: a source or destination
/// is a 7-bit value, a sense is biased by 64. Returns no bytes for a slot past the end.
pub(super) fn write(state: &mut NativeUiState, slot: usize, field: MatrixField, v: i32) -> Vec<u8> {
    let Some(m) = state.local.matrix.get_mut(slot) else {
        return Vec::new();
    };
    let addr = addr_patch_common(matrix_pid(slot, field));
    match field {
        MatrixField::Source => {
            m.source = v.clamp(0, SOURCE_MAX) as u8;
            dt1_u7(addr, m.source)
        }
        MatrixField::Dest1 => {
            m.dest1 = v.clamp(0, DEST_MAX) as u8;
            dt1_u7(addr, m.dest1)
        }
        MatrixField::Dest2 => {
            m.dest2 = v.clamp(0, DEST_MAX) as u8;
            dt1_u7(addr, m.dest2)
        }
        MatrixField::Sens1 => {
            m.sens1 = v.clamp(-SENS_MAX, SENS_MAX) as i8;
            dt1_biased(addr, i32::from(m.sens1), SENS_BIAS)
        }
        MatrixField::Sens2 => {
            m.sens2 = v.clamp(-SENS_MAX, SENS_MAX) as i8;
            dt1_biased(addr, i32::from(m.sens2), SENS_BIAS)
        }
    }
}

/// One group of a picker: its heading (none for OFF) and its entries as `(value, caption)`.
pub(super) struct Section {
    pub heading: Option<&'static str>,
    pub items: Vec<(u16, String)>,
}

/// The source picker's sections, in picker order, filtered by the lower-case query `q`.
pub(super) fn source_sections(q: &str) -> Vec<Section> {
    sections(&matrix_labels::SOURCES, &SOURCE_GROUPS, q, source_caption)
}

/// The destination picker's sections, in picker order, filtered by the lower-case query `q`.
pub(super) fn dest_sections(q: &str) -> Vec<Section> {
    sections(&matrix_labels::DESTS, &DEST_GROUPS, q, dest_caption)
}

/// The non-empty sections of `labels`: one per group, in the order of `groups`.
fn sections(labels: &[matrix_labels::Label], groups: &[(Group, &'static str)], q: &str, caption: fn(&matrix_labels::Label) -> String) -> Vec<Section> {
    groups
        .iter()
        .filter_map(|&(group, head)| {
            let items = group_items(labels, group, q, caption);
            (!items.is_empty()).then(|| Section { heading: (group != Group::Off).then_some(head), items })
        })
        .collect()
}

/// The entries of `group` in `labels` whose caption matches `q`. Only index 0 is OFF: the hole at
/// 32 is not offered.
fn group_items(labels: &[matrix_labels::Label], group: Group, q: &str, caption: fn(&matrix_labels::Label) -> String) -> Vec<(u16, String)> {
    labels
        .iter()
        .enumerate()
        .filter(|(i, l)| l.group == group && !(group == Group::Off && *i != 0))
        .map(|(i, l)| (i as u16, caption(l)))
        .filter(|(_, s)| q.is_empty() || s.to_ascii_lowercase().contains(q))
        .collect()
}

/// A source's picker caption: `CC01 · MOD WHEEL`.
fn source_caption(l: &matrix_labels::Label) -> String {
    if l.words.is_empty() { l.short.to_owned() } else { format!("{} · {}", l.short, l.words) }
}

/// A destination's picker caption: its words, under the group heading.
fn dest_caption(l: &matrix_labels::Label) -> String {
    if l.words.is_empty() { l.short.to_owned() } else { l.words.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_ui::NativeUiState;
    use crate::native_ui::tests::{Atlas, render_screen};
    use vxt_engine::synth_state::{dt1_biased, dt1_u7};

    #[test]
    fn writing_a_source_sends_its_dt1_and_updates_local() {
        let mut st = NativeUiState::default();
        assert_eq!(write(&mut st, 0, MatrixField::Source, 104), dt1_u7([0x10, 0, 0, 0x4A], 104));
        assert_eq!(st.local.matrix[0].source, 104);
    }

    #[test]
    fn writing_a_sense_biases_by_64() {
        let mut st = NativeUiState::default();
        assert_eq!(write(&mut st, 7, MatrixField::Sens2, -63), dt1_biased([0x10, 0, 0, 0x71], -63, 64));
        assert_eq!(st.local.matrix[7].sens2, -63);
    }

    #[test]
    fn an_off_row_still_writes() {
        let mut st = NativeUiState::default();
        assert_eq!(st.local.matrix[0].source, 0);
        let bytes = write(&mut st, 0, MatrixField::Dest1, 5);
        assert!(!bytes.is_empty());
        assert_eq!(st.local.matrix[0].dest1, 5);
    }

    #[test]
    fn a_slot_past_the_end_writes_nothing() {
        let mut st = NativeUiState::default();
        assert!(write(&mut st, MATRIX_SLOTS, MatrixField::Source, 1).is_empty());
    }

    #[test]
    fn in_use_counts_sources_that_are_not_off() {
        let mut m = [MatrixSlot::default(); MATRIX_SLOTS];
        for (slot, source) in m.iter_mut().zip([107, 1, 97, 96, 108, 105]) {
            slot.source = source;
        }
        assert_eq!(in_use(&m), 6);
    }

    #[test]
    fn the_hole_at_32_is_off_and_unknown_values_are_in_use() {
        let mut m = [MatrixSlot::default(); MATRIX_SLOTS];
        m[0].source = 32;
        assert_eq!(in_use(&m), 0);
        m[1].source = 120;
        assert_eq!(in_use(&m), 1);
    }

    #[test]
    fn the_source_picker_lists_off_then_the_groups_without_the_hole() {
        let sections = source_sections("");
        let all: Vec<u16> = sections.iter().flat_map(|s| s.items.iter().map(|(v, _)| *v)).collect();
        assert_eq!(all.len(), 108, "every source but the hole at 32");
        assert!(!all.contains(&32));
        assert_eq!(sections[0].heading, None);
        assert_eq!(sections[0].items, vec![(0, "OFF".to_owned())]);
        assert_eq!(sections[1].heading, Some("MIDI CC"));
    }

    #[test]
    fn unknown_values_render_without_panicking() {
        let ctx = nih_plug_egui::egui::Context::default();
        ctx.set_fonts(crate::skin::fonts());
        let mut st = NativeUiState::default();
        st.local.matrix[0] = MatrixSlot { source: 120, dest1: 90, sens1: 5, dest2: 78, sens2: -3 };
        let mut atlas = Atlas::default();
        let _ = render_screen(&ctx, &mut atlas, &mut |ui, rect| draw(ui, rect, &mut st, None, &mut Vec::new()));
    }
}
