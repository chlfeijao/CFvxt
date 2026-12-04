//! FX page: MFX, CHORUS and REVERB as three columns. Each shows its type as a big number between
//! chevrons (the chevrons and the wheel step it), its on/off switch, the level as a large ring and
//! the sends as small rings. The per-type parameters stay on the firmware LCD for now.

use nih_plug_egui::egui::{self, Align2, Pos2, Rect, Stroke, Vec2};

use super::params;
use crate::native_ui::card::{self, CardUiState, Param};
use crate::native_ui::kit::{self, RingSize};
use crate::native_ui::theme::{self, font_mono};
use crate::native_ui::NativeAction;

/// One effect column: its name, switch, type, level and sends.
struct Column {
    name: &'static str,
    switch: Param,
    kind: Param,
    level: Param,
    sends: &'static [(&'static str, Param)],
}

const COLUMNS: [Column; 3] = [
    Column {
        name: "MFX",
        switch: params::MFX_SW,
        kind: params::MFX_TYPE,
        level: params::MFX_LEVEL,
        sends: &[("CHORUS SEND", params::MFX_CHO_SEND), ("REVERB SEND", params::MFX_REV_SEND)],
    },
    Column {
        name: "CHORUS",
        switch: params::CHO_SW,
        kind: params::CHO_TYPE,
        level: params::CHO_LEVEL,
        sends: &[("REVERB SEND", params::CHO_REV_SEND)],
    },
    Column {
        name: "REVERB",
        switch: params::REV_SW,
        kind: params::REV_TYPE,
        level: params::REV_LEVEL,
        sends: &[],
    },
];

/// Draw the FX page inside `rect`.
pub(super) fn draw(ui: &mut egui::Ui, rect: Rect, st: &mut CardUiState, actions: &mut Vec<NativeAction>) {
    let painter = ui.painter().clone();
    let (left, top) = (rect.left(), rect.top());
    let col_w = rect.width() / COLUMNS.len() as f32;

    for (i, col) in COLUMNS.iter().enumerate() {
        let x0 = left + col_w * i as f32;
        if i > 0 {
            painter.line_segment([Pos2::new(x0, top), Pos2::new(x0, rect.bottom())], Stroke::new(1.0_f32, theme::HAIRLINE));
        }
        let inner_x = x0 + 16.0;
        let inner_w = col_w - 32.0;

        let _ = kit::spaced_label(&painter, Pos2::new(inner_x, top + 4.0), Align2::LEFT_CENTER, col.name, 8.0, 1.6, theme::INK);
        let _ = kit::spaced_label(&painter, Pos2::new(inner_x, top + 52.0), Align2::LEFT_CENTER, "TYPE", 7.5, 1.2, theme::INK_SEC);
        type_stepper(ui, col.name, Pos2::new(inner_x, top + 104.0), st, actions, &col.kind);

        let sw = Rect::from_min_size(Pos2::new(inner_x, top + 146.0), Vec2::new(64.0, 16.0));
        card::switch(ui, &format!("fx_sw_{i}"), sw, "ON", st, actions, &col.switch);

        let level = [("LEVEL", col.level)];
        super::ring_grid(ui, &format!("fx_level_{i}"), Pos2::new(inner_x, top + 192.0), inner_w, 1, RingSize::Large, st, actions, &level);
        if !col.sends.is_empty() {
            super::ring_grid(
                ui,
                &format!("fx_sends_{i}"),
                Pos2::new(inner_x, top + 300.0),
                inner_w,
                col.sends.len(),
                RingSize::Small,
                st,
                actions,
                col.sends,
            );
        }
    }
}

/// A type number between two chevrons: a click on either steps it, and so does the wheel over it.
fn type_stepper(ui: &mut egui::Ui, id: &str, pos: Pos2, st: &mut CardUiState, actions: &mut Vec<NativeAction>, p: &Param) {
    let painter = ui.painter().clone();
    let font = font_mono(&painter, 40.0);
    let text = p.show.text(i32::from(st.value(p)));
    let w = kit::text_width(&painter, &font, &text);
    let num_x = pos.x + 22.0;
    let dec = Rect::from_center_size(Pos2::new(pos.x + 8.0, pos.y), Vec2::new(20.0, 36.0));
    let inc = Rect::from_center_size(Pos2::new(num_x + w + 14.0, pos.y), Vec2::new(20.0, 36.0));
    let num_hit = Rect::from_min_max(Pos2::new(num_x - 4.0, pos.y - 24.0), Pos2::new(num_x + w + 4.0, pos.y + 24.0));

    let dec_resp = ui.interact(dec, ui.id().with(("vc2_fx_dec", id)), egui::Sense::click());
    let inc_resp = ui.interact(inc, ui.id().with(("vc2_fx_inc", id)), egui::Sense::click());
    let num_resp = ui.interact(num_hit, ui.id().with(("vc2_fx_num", id)), egui::Sense::hover());

    let col = |hot: bool| if hot { theme::INK } else { theme::INK_SEC };
    kit::draw_chevron(&painter, dec.center(), 9.0, -1, col(dec_resp.hovered()));
    kit::draw_chevron(&painter, inc.center(), 9.0, 1, col(inc_resp.hovered()));
    painter.text(Pos2::new(num_x, pos.y), Align2::LEFT_CENTER, text, font, theme::INK);

    if dec_resp.clicked() {
        super::step_param(st, actions, p, -1);
    } else if inc_resp.clicked() {
        super::step_param(st, actions, p, 1);
    } else if num_resp.hovered() || dec_resp.hovered() || inc_resp.hovered() {
        let s = super::scroll_step(ui);
        if s != 0 {
            super::step_param(st, actions, p, s);
        }
    }
}
