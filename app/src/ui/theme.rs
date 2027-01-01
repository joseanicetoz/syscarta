//! Colours, fonts and the few shared controls.

use eframe::egui::{
    self, epaint::StrokeKind, pos2, vec2, Align2, Color32, FontData, FontDefinitions, FontFamily,
    FontId, Pos2, Rect, Response, RichText, Stroke, Theme, Ui, WidgetInfo, WidgetType,
};
use std::sync::Arc;

pub struct Palette {
    pub bg: Color32,
    pub ink: Color32,
    pub soft: Color32,
    /// For what cannot be used or read on this computer.
    pub off: Color32,
    pub line: Color32,
    pub tint: Color32,
    pub blue: Color32,
    pub on_blue: Color32,
    pub board: Color32,
    pub bar: Color32,
    pub copper: Color32,
    pub warn: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const LIGHT: Palette = Palette {
    bg: rgb(0xffffff),
    ink: rgb(0x0f1b2d),
    soft: rgb(0x526075),
    off: rgb(0x9aa6b8),
    line: rgb(0xd9dfe8),
    tint: rgb(0xeef3fb),
    blue: rgb(0x14458c),
    on_blue: rgb(0xffffff),
    board: rgb(0x14458c),
    bar: rgb(0x14458c),
    copper: rgb(0xf0a672),
    warn: rgb(0x96410c),
};

pub const DARK: Palette = Palette {
    bg: rgb(0x0d1522),
    ink: rgb(0xeef3fa),
    soft: rgb(0xa3b1c6),
    off: rgb(0x5d6c84),
    line: rgb(0x27344a),
    tint: rgb(0x17243a),
    blue: rgb(0x8db8f5),
    on_blue: rgb(0x0d1522),
    board: rgb(0x112f60),
    bar: rgb(0x5d8fd8),
    copper: rgb(0xf0a672),
    warn: rgb(0xf0a672),
};

pub fn palette(ui: &Ui) -> &'static Palette {
    if ui.visuals().dark_mode {
        &DARK
    } else {
        &LIGHT
    }
}

#[derive(Clone, Copy)]
pub enum Weight {
    Regular,
    Medium,
    SemiBold,
}

pub fn font(size: f32, weight: Weight) -> FontId {
    let family = match weight {
        Weight::Regular => FontFamily::Proportional,
        Weight::Medium => FontFamily::Name("medium".into()),
        Weight::SemiBold => FontFamily::Name("semibold".into()),
    };
    FontId::new(size, family)
}

pub fn text(text: impl Into<String>, size: f32, weight: Weight, color: Color32) -> RichText {
    RichText::new(text).font(font(size, weight)).color(color)
}

/// Sets fonts, colours and sizes. Call once, before the first frame.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let files: [(&str, FontFamily, &'static [u8]); 3] = [
        (
            "barlow",
            FontFamily::Proportional,
            include_bytes!("../../assets/fonts/Barlow-Regular.ttf"),
        ),
        (
            "barlow-medium",
            FontFamily::Name("medium".into()),
            include_bytes!("../../assets/fonts/Barlow-Medium.ttf"),
        ),
        (
            "barlow-semibold",
            FontFamily::Name("semibold".into()),
            include_bytes!("../../assets/fonts/Barlow-SemiBold.ttf"),
        ),
    ];
    for (name, family, bytes) in files {
        let data = Arc::new(FontData::from_static(bytes));
        fonts.font_data.insert(name.into(), data);
        // egui's own fonts stay behind it, for letters Barlow does not have.
        let list = std::iter::once(name.to_string()).chain(fallback.clone());
        fonts.families.insert(family, list.collect());
    }
    ctx.set_fonts(fonts);

    for (theme, p) in [(Theme::Light, &LIGHT), (Theme::Dark, &DARK)] {
        let mut v = theme.default_visuals();
        v.panel_fill = p.bg;
        v.window_fill = p.bg;
        v.extreme_bg_color = p.bg;
        v.text_edit_bg_color = Some(p.bg);
        v.override_text_color = Some(p.ink);
        v.weak_text_color = Some(p.soft);
        v.hyperlink_color = p.blue;
        v.selection.bg_fill = p.blue.gamma_multiply(0.35);
        v.selection.stroke = Stroke::new(2.0_f32, p.copper);
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.bg_fill = p.bg;
            w.weak_bg_fill = p.bg;
            w.bg_stroke = Stroke::new(1.0_f32, p.soft);
            w.fg_stroke = Stroke::new(1.5_f32, p.ink);
            w.corner_radius = 6.into();
            w.expansion = 0.0;
        }
        v.widgets.inactive.bg_stroke.color = p.line;
        v.widgets.hovered.weak_bg_fill = p.tint;
        v.widgets.active.weak_bg_fill = p.tint;
        ctx.set_visuals_of(theme, v);
    }
    ctx.all_styles_mut(|s| {
        use egui::TextStyle::{Body, Button, Heading, Small};
        s.text_styles.insert(Body, font(16.0, Weight::Regular));
        s.text_styles.insert(Button, font(16.0, Weight::Medium));
        s.text_styles.insert(Heading, font(22.0, Weight::SemiBold));
        s.text_styles.insert(Small, font(14.0, Weight::Regular));
        s.spacing.item_spacing = vec2(12.0, 0.0);
        s.spacing.button_padding = vec2(18.0, 8.0);
        s.spacing.interact_size.y = 28.0;
        // Labels must not swallow clicks meant for the row they sit in.
        s.interaction.selectable_labels = false;
    });
}

/// A visible outline for whoever moves through the window by keyboard.
pub fn focus_ring(ui: &Ui, response: &Response) {
    // Keyboard focus can land outside the part of the page on screen.
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if response.has_focus() {
        let stroke = Stroke::new(3.0_f32, palette(ui).copper);
        let rect = response.rect.expand(2.0);
        ui.painter()
            .rect_stroke(rect, 6.0, stroke, StrokeKind::Middle);
    }
}

pub fn button(ui: &mut Ui, label: &str, main: bool) -> Response {
    let p = palette(ui);
    let color = if main { p.on_blue } else { p.ink };
    let mut b =
        egui::Button::new(text(label, 16.0, Weight::Medium, color)).min_size(vec2(0.0, 44.0));
    if main {
        b = b.fill(p.blue).stroke(Stroke::new(1.0_f32, p.blue));
    }
    let response = ui.add(b);
    focus_ring(ui, &response);
    response
}

/// The computer's name and the name of each part.
pub const NAME_SIZE: f32 = 22.0;

#[derive(Clone, Copy)]
pub enum Icon {
    Rescan,
    Share,
}

/// A square button with a picture. `name` is its tooltip, and is read aloud.
pub fn icon_button(ui: &mut Ui, icon: Icon, name: &str, main: bool) -> Response {
    let p = palette(ui);
    let mut b = egui::Button::new("").min_size(vec2(44.0, 44.0));
    if main {
        b = b.fill(p.blue).stroke(Stroke::new(1.0_f32, p.blue));
    }
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().button_padding = vec2(0.0, 0.0);
            ui.add(b)
        })
        .inner;
    let color = if main { p.on_blue } else { p.ink };
    draw_icon(ui, icon, response.rect.center(), color);
    focus_ring(ui, &response);
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, name));
    response.on_hover_text(name).on_disabled_hover_text(name)
}

fn draw_icon(ui: &Ui, icon: Icon, center: Pos2, color: Color32) {
    let stroke = Stroke::new(2.0_f32, color);
    let painter = ui.painter();
    match icon {
        // A circle left open at the top right, ending in an arrowhead.
        Icon::Rescan => {
            let point = |degrees: f32| {
                let angle = degrees.to_radians();
                center + 8.0 * vec2(angle.cos(), angle.sin())
            };
            let arc = (0..=30).map(|i| point(10.0 + i as f32 * 10.0)).collect();
            painter.add(egui::Shape::line(arc, stroke));
            let tip = center + vec2(8.0, -3.0);
            let head = vec![tip - vec2(0.0, 6.0), tip, tip - vec2(6.0, 0.0)];
            painter.add(egui::Shape::line(head, stroke));
        }
        // One point joined to two others.
        Icon::Share => {
            let from = center + vec2(-6.0, 0.0);
            for to in [center + vec2(6.0, -7.0), center + vec2(6.0, 7.0)] {
                painter.line_segment([from, to], stroke);
                painter.circle_filled(to, 3.2, color);
            }
            painter.circle_filled(from, 3.2, color);
        }
    }
}

/// A single line of text, shortened with "…" to fit.
pub fn line(ui: &Ui, at: Pos2, width: f32, words: &str, size: f32, color: Color32) {
    let mut job = egui::text::LayoutJob::single_section(
        words.into(),
        egui::TextFormat::simple(font(size, Weight::Regular), color),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let galley = ui.fonts(|f| f.layout_job(job));
    ui.painter().galley(at, galley, color);
}

/// A short message near the bottom of the window.
pub fn toast(ctx: &egui::Context, message: &str) {
    egui::Area::new("toast".into())
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
        .order(egui::Order::Foreground)
        .interactable(false)
        .show(ctx, |ui| {
            let p = palette(ui);
            egui::Frame::new()
                .fill(p.ink)
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(20, 12))
                .show(ui, |ui| {
                    ui.set_max_width(ctx.screen_rect().width() - 72.0);
                    ui.label(text(message, 16.0, Weight::Regular, p.bg));
                });
        });
}

/// The arrow at the end of a row, pointing up when it is open.
pub fn chevron(ui: &Ui, center: Pos2, open: bool) {
    let y = if open { -3.0 } else { 3.0 };
    let points = vec![
        pos2(center.x - 6.0, center.y - y),
        pos2(center.x, center.y + y),
        pos2(center.x + 6.0, center.y - y),
    ];
    let stroke = Stroke::new(2.0_f32, palette(ui).soft);
    ui.painter().add(egui::Shape::line(points, stroke));
}

/// A column inside `ui` that starts at `at` and wraps at `width`.
pub fn column(ui: &mut Ui, at: Pos2, width: f32) -> Ui {
    let rect = Rect::from_min_size(at, vec2(width, f32::INFINITY));
    ui.new_child(egui::UiBuilder::new().max_rect(rect))
}
