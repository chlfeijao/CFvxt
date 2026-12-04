//! Colour and layout of the HD editor's floating picker: a scrim over the body with a list of PCM
//! waveforms or MFX types to choose from.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "picker rows are small indices into the wave and effect tables"
)]

use nih_plug_egui::egui::{self, Align2, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use vxt_engine::synth_state::{MFX_TYPES, SynthCatalog, addr_zone, dt1_nib4_u16, dt1_u7};

use super::theme::{self, font_mono, font_ui_bold, with_alpha};
use super::{ActivePicker, NativeAction, NativeUiState};

/// Crisp obsidian overlay picker for PCM waveforms or 42 MFX types.
///
/// The overlay is drawn on the foreground layer, above the page. Its scrim senses drags as well as clicks,
/// so while the picker is open no pointer event over the body reaches the page controls underneath. The
/// picker closes on the close button or on a click on the scrim outside the dialog.
pub fn draw_picker_overlay(
    ui: &mut egui::Ui,
    body_rect: Rect,
    state: &mut NativeUiState,
    catalog: Option<&SynthCatalog>,
    picker: ActivePicker,
    actions: &mut Vec<NativeAction>,
) {
    let mut close = false;
    let mut chosen: Option<u16> = None;
    egui::Area::new(ui.id().with("picker_layer"))
        .order(egui::Order::Foreground)
        .fixed_pos(body_rect.min)
        .movable(false)
        .show(ui.ctx(), |ui| {
            let mut layer = ui.new_child(egui::UiBuilder::new().max_rect(body_rect));
            layer.set_clip_rect(body_rect);
            picker_layer(&mut layer, body_rect, state, catalog, picker, &mut close, &mut chosen);
        });
    if close {
        state.picker = None;
    }
    if let Some(val) = chosen {
        commit(state, actions, picker, val);
    }
}

/// Paint and handle the picker inside its layer. Sets `close` or `chosen` instead of changing the state.
fn picker_layer(
    ui: &mut egui::Ui,
    body_rect: Rect,
    state: &mut NativeUiState,
    catalog: Option<&SynthCatalog>,
    picker: ActivePicker,
    close: &mut bool,
    chosen: &mut Option<u16>,
) {
    // Scrim backdrop: it takes drags and clicks over the whole body. Registered before the dialog's own
    // widgets, so those win on the dialog's area.
    let scrim = ui.interact(body_rect, ui.id().with("picker_scrim"), Sense::click_and_drag());
    ui.painter().rect_filled(body_rect, CornerRadius::ZERO, with_alpha(theme::VOID, 220));

    let modal = body_rect.shrink2(Vec2::new(48.0, 26.0));
    ui.painter().rect_filled(modal, CornerRadius::same(4), theme::CARD);
    ui.painter().rect_stroke(modal, CornerRadius::same(2), Stroke::new(1.0_f32, theme::HAIRLINE_HI), StrokeKind::Inside);

    let hdr = Rect::from_min_size(modal.min, Vec2::new(modal.width(), 28.0));
    ui.painter().rect_filled(hdr, CornerRadius::same(3), theme::CARD_HEADER);
    let title = match picker {
        ActivePicker::PcmWave { osc2 } => if osc2 { "SELECT OSC 2 PCM WAVEFORM" } else { "SELECT OSC 1 PCM WAVEFORM" },
        ActivePicker::MfxType => "SELECT MFX TYPE (42 EFFECTS)",
    };
    ui.painter().text(Pos2::new(hdr.left() + 10.0, hdr.center().y), Align2::LEFT_CENTER, title, font_ui_bold(ui.painter(), 11.5), theme::INK);

    let close_r = Rect::from_min_size(Pos2::new(hdr.right() - 28.0, hdr.top() + 3.0), Vec2::new(24.0, 22.0));
    let close_resp = ui.interact(close_r, ui.id().with("picker_close"), Sense::click());
    ui.painter().text(close_r.center(), Align2::CENTER_CENTER, "×", font_ui_bold(ui.painter(), 14.0), theme::INK_SEC);
    let click_in_dialog = scrim.interact_pointer_pos().is_some_and(|p| modal.contains(p));
    if close_resp.clicked() || (scrim.clicked() && !click_in_dialog) {
        *close = true;
        return;
    }

    let search_r = Rect::from_min_size(Pos2::new(modal.left() + 8.0, hdr.bottom() + 6.0), Vec2::new(modal.width() - 16.0, 24.0));
    ui.painter().rect_filled(search_r, CornerRadius::same(2), theme::TELEMETRY);
    ui.painter().rect_stroke(search_r, CornerRadius::same(2), Stroke::new(1.0_f32, theme::HAIRLINE), StrokeKind::Inside);
    let mut s_ui = ui.new_child(egui::UiBuilder::new().max_rect(search_r.shrink2(Vec2::new(6.0, 2.0))));
    s_ui.add(egui::TextEdit::singleline(&mut state.picker_search).frame(false).hint_text("Filter…").text_color(theme::INK).desired_width(search_r.width() - 12.0));

    let q = state.picker_search.trim().to_ascii_lowercase();
    let list_r = Rect::from_min_max(Pos2::new(modal.left() + 8.0, search_r.bottom() + 6.0), Pos2::new(modal.right() - 8.0, modal.bottom() - 8.0));
    let mut l_ui = ui.new_child(egui::UiBuilder::new().max_rect(list_r));
    l_ui.set_clip_rect(list_r);

    let items = picker_items(picker, catalog, &q);

    let current = match picker {
        ActivePicker::PcmWave { osc2 } => {
            let zs = &state.local.zones[usize::from(state.active_zone)];
            if osc2 { zs.osc2.wave_num } else { zs.osc1.wave_num }
        }
        ActivePicker::MfxType => u16::from(state.local.mfx_type),
    };

    let row_h = 22.0;
    let col_w = (list_r.width() - 16.0) * 0.5;
    let rows = items.len().div_ceil(2);
    egui::ScrollArea::vertical().id_salt("vxt_picker_scroll").max_height(list_r.height()).show_rows(&mut l_ui, row_h, rows, |ui, range| {
        for r in range {
            let (rr, _) = ui.allocate_exact_size(Vec2::new(list_r.width() - 10.0, row_h), Sense::hover());
            for c in 0..2 {
                let Some((val, lbl)) = items.get(r * 2 + c) else { continue };
                let cell = Rect::from_min_size(Pos2::new(rr.left() + c as f32 * (col_w + 4.0), rr.top() + 1.0), Vec2::new(col_w, row_h - 2.0));
                let resp = ui.interact(cell, ui.id().with(("pick_it", *val)), Sense::click());
                let sel = *val == current;
                if resp.hovered() || sel {
                    ui.painter().rect_filled(cell, CornerRadius::same(2), if sel { theme::ELEVATED } else { theme::HOVER });
                }
                if sel {
                    ui.painter().rect_stroke(cell, CornerRadius::same(2), Stroke::new(1.0_f32, theme::ACCENT), StrokeKind::Inside);
                }
                ui.painter().with_clip_rect(cell.shrink2(Vec2::new(4.0, 0.0))).text(
                    Pos2::new(cell.left() + 6.0, cell.center().y),
                    Align2::LEFT_CENTER,
                    lbl,
                    font_mono(ui.painter(), 9.5),
                    theme::INK,
                );
                if resp.clicked() {
                    *chosen = Some(*val);
                }
            }
        }
    });

}

/// The rows of the picker for `picker`: PCM waves (with OFF) or MFX types, filtered by the lower-case
/// query `q`. Each row is its value and its label.
fn picker_items(picker: ActivePicker, catalog: Option<&SynthCatalog>, q: &str) -> Vec<(u16, String)> {
    match picker {
        ActivePicker::PcmWave { .. } => {
            let mut v = vec![(0u16, "000: OFF".to_owned())];
            if let Some(cat) = catalog {
                for w in &cat.waves {
                    let s = format!("{:03}: {}", w.index, w.name);
                    if q.is_empty() || s.to_ascii_lowercase().contains(q) {
                        v.push((w.index, s));
                    }
                }
            }
            v
        }
        ActivePicker::MfxType => MFX_TYPES
            .iter()
            .enumerate()
            .filter_map(|(i, &name)| {
                let s = format!("{i:02}: {name}");
                (q.is_empty() || s.to_ascii_lowercase().contains(q)).then_some((i as u16, s))
            })
            .collect(),
    }
}

/// Apply a choice made in the picker: the PCM wave of an oscillator or the MFX type, sent as `SysEx`.
fn commit(state: &mut NativeUiState, actions: &mut Vec<NativeAction>, picker: ActivePicker, val: u16) {
    let z = state.active_zone;
    match picker {
        ActivePicker::PcmWave { osc2 } => {
            let dd = if osc2 { 0x34 } else { 0x00 };
            if osc2 {
                state.local.zones[usize::from(z)].osc2.wave_num = val;
            } else {
                state.local.zones[usize::from(z)].osc1.wave_num = val;
            }
            state.emit(actions, dt1_nib4_u16(addr_zone(z, 0x28 + dd), val));
        }
        ActivePicker::MfxType => {
            state.local.mfx_type = val as u8;
            state.emit(actions, dt1_u7([0x10, 0x00, 0x02, 0x00], val as u8));
        }
    }
    state.picker = None;
}
