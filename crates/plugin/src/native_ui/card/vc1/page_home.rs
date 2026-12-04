//! HOME: the program number huge with chevrons, the patch name, two signal lanes (UPPER and
//! LOWER: tone name, structure as two partial circles, mute by click), the tone-balance crossfader
//! and eight rings along the bottom.

use nih_plug_egui::egui::{self, Align2, Pos2, Rect, Sense, Stroke, Vec2};
use vxt_engine::card_sysex::d50_name;

use super::params::{self as p, PATCH_BASE};
use super::{band, caption, program_label, ROW_RING};
use crate::native_ui::card::{random_row, ring_row, CardUiState, Param};
use crate::native_ui::kit;
use crate::native_ui::page_amp;
use crate::native_ui::theme::{self, font_mono, font_ui_bold};
use crate::native_ui::NativeAction;

/// Per structure (raw 0..=6): whether partial 1 and partial 2 are PCM, and whether the pair is
/// ring-modulated.
pub(super) const P1_PCM: [bool; 7] = [false, false, true, true, false, true, true];
pub(super) const P2_PCM: [bool; 7] = [false, false, false, false, true, true, true];
pub(super) const RING_MOD: [bool; 7] = [false, true, false, true, true, false, true];

/// Draw HOME inside `content`.
pub fn draw(ui: &mut egui::Ui, content: Rect, st: &mut CardUiState, actions: &mut Vec<NativeAction>) {
    hero(ui, content, st, actions);
    random_row(ui, "vc1_home", content.left() + 200.0, content.right(), content.top() + 104.0, st);
    lane(ui, content, st, actions, 0, "UPPER", 144.0);
    lane(ui, content, st, actions, 1, "LOWER", 188.0);
    crossfader(ui, content, st, actions, 244.0);
    let items = [
        ("U CUTOFF", p::P_CUTOFF.at(p::partial_base(0, 0))),
        ("U RESO", p::P_RESO.at(p::partial_base(0, 0))),
        ("L CUTOFF", p::P_CUTOFF.at(p::partial_base(1, 0))),
        ("L RESO", p::P_RESO.at(p::partial_base(1, 0))),
        ("CHORUS", p::C_CHORUS_BALANCE.at(p::common_base(0))),
        ("REVERB", p::K_REVERB_BAL.at(PATCH_BASE)),
        ("BALANCE", p::K_TONE_BAL.at(PATCH_BASE)),
        ("VOLUME", p::K_TOTAL_VOL.at(PATCH_BASE)),
    ];
    ring_row(ui, "vc1_home", band(content, 292.0, ROW_RING.slot_height()), ROW_RING, st, actions, &items);
}

/// The program number (chevrons send program changes) and the patch name with its key mode and
/// reverb type.
fn hero(ui: &mut egui::Ui, content: Rect, st: &mut CardUiState, actions: &mut Vec<NativeAction>) {
    let painter = ui.painter().clone();
    let left = content.left();
    let top = content.top();
    let mid = top + 48.0;

    let number = program_label(st.vc1.program);
    let _ = kit::big_numeral(&painter, Pos2::new(left + 84.0, mid), Align2::CENTER_CENTER, &number, 72.0, theme::INK);

    for (dir, cx, step) in [(-1_i8, left + 6.0, 63_u8), (1, left + 166.0, 1)] {
        let rect = Rect::from_center_size(Pos2::new(cx, mid), Vec2::splat(26.0));
        let resp = ui.interact(rect, ui.id().with(("vc1_program", dir)), Sense::click());
        let color = if resp.hovered() { theme::INK } else { theme::INK_SEC };
        kit::draw_chevron(&painter, rect.center(), 12.0, dir, color);
        if resp.clicked() {
            let next = (st.vc1.program + step) % 64;
            if st.program_change(actions, None, next) {
                st.vc1.program = next;
            }
        }
    }

    let name = d50_name(st.bytes(PATCH_BASE, 18));
    let avail = content.width() - 200.0;
    let (shown, size) = kit::fit_name(&painter, &name, avail, 26.0, 18.0);
    painter.text(Pos2::new(left + 200.0, top + 36.0), Align2::LEFT_CENTER, shown, font_ui_bold(&painter, size), theme::INK);

    caption(ui, Pos2::new(left + 200.0, top + 74.0), "KEY MODE");
    let key = usize::from(st.value(&p::K_KEY_MODE.at(PATCH_BASE)));
    let word = p::KEY_MODE.get(key).copied().unwrap_or("");
    painter.text(Pos2::new(left + 272.0, top + 74.0), Align2::LEFT_CENTER, word, font_mono(&painter, 11.0), theme::INK);

    caption(ui, Pos2::new(left + 380.0, top + 74.0), "REVERB");
    let rev = i32::from(st.value(&p::K_REVERB_TYPE.at(PATCH_BASE)));
    let rev_text = p::K_REVERB_TYPE.show.text(rev);
    painter.text(Pos2::new(left + 440.0, top + 74.0), Align2::LEFT_CENTER, rev_text, font_mono(&painter, 11.0), theme::INK);
}

/// Structure glyph and mute toggles for one tone. Partial circles: click toggles the partial's
/// bit in the common block's partial mute (bit set means the partial sounds).
fn lane(ui: &mut egui::Ui, content: Rect, st: &mut CardUiState, actions: &mut Vec<NativeAction>, tone: usize, label: &str, top: f32) {
    let painter = ui.painter().clone();
    let left = content.left();
    let cy = content.top() + top;
    caption(ui, Pos2::new(left, cy), label);

    let common = p::common_base(tone);
    let name = d50_name(st.bytes(common, 10));
    painter.text(Pos2::new(left + 96.0, cy), Align2::LEFT_CENTER, name, font_mono(&painter, 13.0), theme::INK);

    let s = usize::from(st.value(&p::C_STRUCTURE.at(common)).min(6));
    let x0 = left + 240.0;
    let mute = st.get(common + 0x2E);
    for (k, pcm) in [P1_PCM[s], P2_PCM[s]].into_iter().enumerate() {
        let c = Pos2::new(x0 + 56.0 * k as f32, cy);
        let sounds = mute & (1 << k) != 0;
        let resp = ui.interact(Rect::from_center_size(c, Vec2::splat(26.0)), ui.id().with(("vc1_mute", tone, k)), Sense::click());
        if resp.clicked() {
            st.set(actions, common + 0x2E, mute ^ (1 << k));
        }
        let ring = if resp.hovered() {
            theme::INK_SEC
        } else if sounds {
            theme::INK
        } else {
            theme::HAIRLINE_HI
        };
        painter.circle_stroke(c, 11.0, Stroke::new(1.0_f32, ring));
        let letter = if pcm { "P" } else { "S" };
        painter.text(c, Align2::CENTER_CENTER, letter, font_mono(&painter, 9.0), if sounds { theme::INK } else { theme::INK_MUTED });
    }
    let joiner = if RING_MOD[s] { "×" } else { "+" };
    painter.text(Pos2::new(x0 + 28.0, cy), Align2::CENTER_CENTER, joiner, font_mono(&painter, 13.0), theme::INK_SEC);

    let chorus = i32::from(st.value(&p::C_CHORUS_TYPE.at(common)));
    caption(ui, Pos2::new(x0 + 150.0, cy), "CHORUS");
    painter.text(Pos2::new(x0 + 210.0, cy), Align2::LEFT_CENTER, p::C_CHORUS_TYPE.show.text(chorus), font_mono(&painter, 11.0), theme::INK);
}

/// Tone balance as a horizontal crossfader: left is the upper tone, right the lower.
fn crossfader(ui: &mut egui::Ui, content: Rect, st: &mut CardUiState, actions: &mut Vec<NativeAction>, top: f32) {
    let painter = ui.painter().clone();
    let cy = content.top() + top;
    let x_lo = content.left() + 96.0;
    let x_hi = content.right() - 96.0;
    caption(ui, Pos2::new(content.left(), cy), "UPPER");
    let _ = kit::spaced_label(&painter, Pos2::new(content.right(), cy), Align2::RIGHT_CENTER, "LOWER", 7.5, 1.2, theme::INK_SEC);

    let param: Param = p::K_TONE_BAL.at(PATCH_BASE);
    let v = i32::from(st.value(&param));
    let hit = Rect::from_min_max(Pos2::new(x_lo, cy - 10.0), Pos2::new(x_hi, cy + 10.0));
    let d = page_amp::drag_value(ui, "vc1_crossfader", hit, v, 0, 100, 50);
    if let Some(nv) = d.value {
        st.set(actions, param.offset, nv as u8);
    }
    let shown = d.value.unwrap_or(v);
    painter.line_segment([Pos2::new(x_lo, cy), Pos2::new(x_hi, cy)], Stroke::new(1.0_f32, theme::HAIRLINE_HI));
    let x = x_lo + (x_hi - x_lo) * shown as f32 / 100.0;
    painter.circle_filled(Pos2::new(x, cy), 4.0, if d.dragging { theme::ACCENT } else { theme::INK });
}
