//! Optik im LFM-Stil: Dunkelblau #0A141E, Weiß, Akzent Neongrün #A0FF00.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, RichText,
    Stroke, TextStyle, Vec2,
};
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(0x0A, 0x14, 0x1E);
pub const BG_DEEP: Color32 = Color32::from_rgb(0x06, 0x0D, 0x14);
pub const CARD: Color32 = Color32::from_rgb(0x0F, 0x1C, 0x29);
pub const FIELD: Color32 = Color32::from_rgb(0x17, 0x28, 0x38);
pub const FIELD_HOVER: Color32 = Color32::from_rgb(0x1F, 0x35, 0x49);
pub const LINE: Color32 = Color32::from_rgb(0x24, 0x38, 0x4B);
pub const ACCENT: Color32 = Color32::from_rgb(0xA0, 0xFF, 0x00);
pub const ACCENT_DIM: Color32 = Color32::from_rgb(0x5C, 0x8F, 0x0A);
pub const TEXT: Color32 = Color32::WHITE;
pub const MUTED: Color32 = Color32::from_rgb(0x9C, 0xAD, 0xBE);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x6B, 0x5E);
pub const WARN: Color32 = Color32::from_rgb(0xFF, 0xC0, 0x4D);
pub const REC: Color32 = Color32::from_rgb(0xE5, 0x32, 0x2D);

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn install(ctx: &egui::Context) {
    // Schrift: Fira Sans (SIL Open Font License, siehe assets/FiraSans-OFL.txt)
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "fira".into(),
        Arc::new(FontData::from_static(include_bytes!("../assets/FiraSans-Regular.ttf"))),
    );
    fonts.font_data.insert(
        "fira-bold".into(),
        Arc::new(FontData::from_static(include_bytes!("../assets/FiraSans-ExtraBold.ttf"))),
    );
    fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "fira".into());
    let mut b = vec!["fira-bold".to_string()];
    b.extend(fonts.families[&FontFamily::Proportional].iter().skip(1).cloned());
    fonts.families.insert(bold(), b);
    ctx.set_fonts(fonts);

    ctx.style_mut(|s| {
        s.text_styles = [
            (TextStyle::Heading, FontId::new(22.0, bold())),
            (TextStyle::Body, FontId::new(15.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(15.0, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(13.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.5, FontFamily::Monospace)),
        ]
        .into();
        let sp = &mut s.spacing;
        sp.item_spacing = Vec2::new(10.0, 10.0);
        sp.button_padding = Vec2::new(14.0, 7.0);
        sp.interact_size = Vec2::new(40.0, 30.0);
        sp.combo_width = 260.0;
        sp.text_edit_width = 260.0;

        let v = &mut s.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0_f32, LINE);
        v.extreme_bg_color = BG_DEEP; // Textfelder
        v.faint_bg_color = CARD;
        v.code_bg_color = BG_DEEP;
        v.override_text_color = None;
        v.hyperlink_color = ACCENT;
        v.warn_fg_color = WARN;
        v.error_fg_color = DANGER;
        v.selection.bg_fill = ACCENT_DIM;
        v.selection.stroke = Stroke::new(1.5_f32, ACCENT);
        v.window_corner_radius = CornerRadius::same(6);
        v.menu_corner_radius = CornerRadius::same(6);

        let r = CornerRadius::same(4);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = CARD;
        w.noninteractive.weak_bg_fill = CARD;
        w.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        w.noninteractive.corner_radius = r;
        for (wv, fill, stroke) in [
            (&mut w.inactive, FIELD, Stroke::new(1.0_f32, LINE)),
            (&mut w.hovered, FIELD_HOVER, Stroke::new(1.0_f32, ACCENT_DIM)),
            (&mut w.active, FIELD_HOVER, Stroke::new(1.5_f32, ACCENT)),
            (&mut w.open, FIELD_HOVER, Stroke::new(1.0_f32, ACCENT_DIM)),
        ] {
            wv.bg_fill = fill;
            wv.weak_bg_fill = fill;
            wv.bg_stroke = stroke;
            wv.corner_radius = r;
            wv.fg_stroke = Stroke::new(1.5_f32, TEXT);
            wv.expansion = 0.0;
        }
    });
}

/// Abschnitt wie auf den LFM-Grafiken: dunkle Karte mit grüner Kontur und grünem Titel-Label.
pub fn section<R>(ui: &mut egui::Ui, step: &str, title: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, ACCENT_DIM))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin { left: 18, right: 18, top: 0, bottom: 16 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            tag(ui, step, title);
            ui.add_space(4.0);
            add(ui)
        })
        .inner
}

/// Grünes Label mit dunkler Schrift (oben links an einer Karte).
pub fn tag(ui: &mut egui::Ui, step: &str, title: &str) {
    Frame::new()
        .fill(ACCENT)
        .inner_margin(Margin { left: 8, right: 10, top: 3, bottom: 3 })
        .show(ui, |ui| {
            ui.spacing_mut().interact_size.y = 0.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let font = FontId::new(12.0, bold());
                if !step.is_empty() {
                    ui.label(RichText::new(step).font(font.clone()).color(BG));
                }
                ui.label(RichText::new(title.to_uppercase()).font(font).color(BG));
            });
        });
}

/// Kleine Überschrift innerhalb einer Karte.
pub fn subhead(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text.to_uppercase()).font(FontId::new(13.0, bold())).color(ACCENT));
}

/// Erklärender Text in gedämpfter Farbe, bricht immer um.
pub fn hint(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.add(egui::Label::new(RichText::new(text.into()).color(MUTED).size(13.5)).wrap());
}

/// Fehlermeldung/Hinweis in einer Farbe, bricht um.
pub fn note(ui: &mut egui::Ui, color: Color32, text: impl Into<String>) {
    ui.add(egui::Label::new(RichText::new(text.into()).color(color)).wrap());
}

/// Rückmeldung beim Klick: der Knopf „atmet“ kurz (Leuchtrahmen, der sich ausdehnt und verblasst).
pub trait Pulse {
    fn pulse(self) -> Self;
    fn pulse_with(self, color: Color32) -> Self;
}

impl Pulse for egui::Response {
    fn pulse(self) -> Self {
        self.pulse_with(ACCENT)
    }

    fn pulse_with(self, color: Color32) -> Self {
        const DUR: f32 = 0.7;
        let key = self.id.with("lfmrr_pulse");
        let now = self.ctx.input(|i| i.time);
        if self.clicked() {
            self.ctx.data_mut(|d| d.insert_temp(key, now));
        }
        if let Some(start) = self.ctx.data(|d| d.get_temp::<f64>(key)) {
            let t = ((now - start) as f32 / DUR).clamp(0.0, 1.0);
            if t < 1.0 {
                // Ein Atemzug: schnell hell, dann langsam ausklingen
                let a = (t * std::f32::consts::PI).sin();
                let grow = 1.0 + 6.0 * t;
                let painter = self.ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, key));
                let r = self.rect;
                painter.rect_filled(r, CornerRadius::same(4), Color32::from_white_alpha((a * 45.0) as u8));
                painter.rect_stroke(
                    r.expand(grow),
                    CornerRadius::same(6),
                    Stroke::new(2.0 + 1.5 * (1.0 - t), color.gamma_multiply(a)),
                    egui::StrokeKind::Outside,
                );
                self.ctx.request_repaint();
            } else {
                self.ctx.data_mut(|d| d.remove::<f64>(key));
            }
        }
        self
    }
}

/// Großer Hauptknopf: grün mit dunkler Schrift.
pub fn primary_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
    let (fill, fg) = if enabled { (ACCENT, BG) } else { (FIELD, MUTED) };
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text.to_uppercase()).font(FontId::new(17.0, bold())).color(fg))
            .fill(fill)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(4))
            .min_size(Vec2::new(240.0, 46.0)),
    )
    .pulse_with(TEXT)
}

/// Knopf für Abbruch/Gefahr.
pub fn danger_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text.to_uppercase()).font(FontId::new(17.0, bold())).color(TEXT))
            .fill(REC)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(4))
            .min_size(Vec2::new(200.0, 46.0)),
    )
    .pulse_with(REC)
}

/// Statusanzeige als Pille: farbiger Punkt + Text.
pub fn status_pill(ui: &mut egui::Ui, ok: bool, text: &str) -> egui::Response {
    let color = if ok { ACCENT } else { DANGER };
    Frame::new()
        .fill(FIELD)
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin { left: 10, right: 12, top: 4, bottom: 4 })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::new(9.0, 9.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.5, color);
                ui.label(RichText::new(text).size(13.5).color(TEXT));
            });
        })
        .response
}

/// Feld-Beschriftung über einem Eingabeelement.
pub fn field_label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(13.0).color(MUTED));
}
