//! Current processor and memory load. No history and no judgement: the
//! gauge has one colour at every level.

use super::theme::{self, Weight};
use crate::model::Field;
use eframe::egui::{
    pos2, vec2, Color32, Frame, Margin, Pos2, Response, Sense, Shape, Stroke, Ui, WidgetInfo,
    WidgetType,
};

pub fn show(ui: &mut Ui, fields: &[Field]) {
    let p = theme::palette(ui);
    let find = |key: &str| fields.iter().find(|f| f.key == key);
    let amount = |key: &str| Some(find(key)?.quantity?.amount);
    let words = |key: &str| match find(key) {
        Some(f) => f.shown(),
        None => "Reading".into(),
    };
    let share = amount("memory_used")
        .zip(amount("memory_usable").filter(|total| *total > 0.0))
        .map(|(used, total)| used / total);
    let memory = match (
        find("memory_used").and_then(|f| f.value.as_deref()),
        find("memory_usable").and_then(|f| f.value.as_deref()),
    ) {
        (Some(used), Some(total)) => of(used, total),
        _ => words("memory_used"),
    };
    Frame::new()
        .fill(p.tint)
        .inner_margin(Margin::symmetric(super::summary::margin(ui), 18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(40.0, 14.0);
            ui.horizontal_wrapped(|ui| {
                let load = amount("cpu_load").map(|v| v / 100.0);
                meter(ui, "Processor load", &words("cpu_load"), Gauge::Dial(load));
                meter(ui, "Memory in use", &memory, Gauge::Dial(share));
                let missing = find("cpu_temperature").is_some_and(|f| f.value.is_none());
                let heat = if missing {
                    "Not available".into()
                } else {
                    words("cpu_temperature")
                };
                let gauge = if missing {
                    Gauge::NoThermometer
                } else {
                    Gauge::Thermometer(amount("cpu_temperature"))
                };
                let heat = meter(ui, "Processor temperature", &heat, gauge);
                if missing {
                    heat.on_hover_text(
                        "This computer does not let ordinary programs read its processor temperature.",
                    );
                }
            });
        });
}

/// `11.8 GB` and `31 GB` as `11.8 of 31 GB`.
fn of(used: &str, total: &str) -> String {
    match (used.rsplit_once(' '), total.rsplit_once(' ')) {
        (Some((amount, a)), Some((_, b))) if a == b => format!("{amount} of {total}"),
        _ => format!("{used} of {total}"),
    }
}

/// What is drawn beside a number. Each is empty until there is a reading.
#[derive(Clone, Copy)]
enum Gauge {
    /// The share in use, from 0 to 1.
    Dial(Option<f64>),
    /// Degrees Celsius.
    Thermometer(Option<f64>),
    /// Greyed out with its words: this computer has no reading to give.
    NoThermometer,
}

fn meter(ui: &mut Ui, label: &str, value: &str, gauge: Gauge) -> Response {
    let p = theme::palette(ui);
    let (ink, soft) = match gauge {
        Gauge::NoThermometer => (p.off, p.off),
        _ => (p.ink, p.soft),
    };
    let big = ui.fonts(|f| f.layout_no_wrap(value.into(), theme::font(22.0, Weight::Medium), ink));
    let small =
        ui.fonts(|f| f.layout_no_wrap(label.into(), theme::font(15.0, Weight::Regular), soft));
    let left = match gauge {
        Gauge::Dial(_) => 90.0,
        _ => 42.0,
    };
    // A steady width, so the next gauge does not move as numbers change.
    let width = left + big.size().x.max(small.size().x).max(120.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 48.0), Sense::hover());
    match gauge {
        Gauge::Dial(share) => dial(ui, rect.min, share),
        Gauge::Thermometer(celsius) => thermometer(ui, rect.min, celsius, p.soft, p.bar),
        Gauge::NoThermometer => thermometer(ui, rect.min, None, p.off, p.off),
    }
    let at = rect.min + vec2(left, 0.0);
    let below = at + vec2(0.0, big.size().y - 1.0);
    ui.painter().galley(at, big, ink);
    ui.painter().galley(below, small, soft);
    let spoken = format!("{label}, {value}");
    response.widget_info(|| WidgetInfo::labeled(WidgetType::ProgressIndicator, true, &spoken));
    response
}

fn dial(ui: &Ui, at: Pos2, share: Option<f64>) {
    let p = theme::palette(ui);
    let center = at + vec2(38.0, 43.0);
    let arc = |share: f32| bow(center, 32.0, 180.0, 180.0 + 180.0 * share);
    let painter = ui.painter();
    painter.add(Shape::line(arc(1.0), Stroke::new(9.0_f32, p.line)));
    if let Some(share) = share.filter(|s| *s > 0.0) {
        let filled = arc(share.min(1.0) as f32);
        painter.add(Shape::line(filled, Stroke::new(9.0_f32, p.bar)));
    }
}

/// Part of a circle, in degrees clockwise from the right.
fn bow(center: Pos2, radius: f32, from: f32, to: f32) -> Vec<Pos2> {
    let point = |i: i32| {
        let angle = (from + (to - from) * i as f32 / 40.0).to_radians();
        center + radius * vec2(angle.cos(), angle.sin())
    };
    (0..=40).map(point).collect()
}

/// The glass runs from 0 to 100 °C and marks no safe limit, since that
/// differs between processors.
fn thermometer(ui: &Ui, at: Pos2, celsius: Option<f64>, glass: Color32, fill: Color32) {
    let top = at + vec2(13.0, 8.0);
    let bulb = at + vec2(13.0, 36.0);
    let painter = ui.painter();
    // Around the top of the tube, then around the bulb from where they meet.
    let mut outline = bow(top, 6.0, 180.0, 360.0);
    outline.extend(bow(bulb, 10.0, -53.0, 233.0));
    painter.add(Shape::closed_line(outline, Stroke::new(2.0_f32, glass)));
    for mark in [10.0, 16.0, 22.0] {
        let y = at.y + mark;
        painter.hline(at.x + 24.0..=at.x + 29.0, y, Stroke::new(2.0_f32, glass));
    }
    painter.circle_filled(bulb, 6.0, fill);
    if let Some(celsius) = celsius {
        let level = (celsius / 100.0).clamp(0.0, 1.0) as f32;
        let (low, high) = (bulb.y - 8.0, top.y - 2.0);
        let surface = pos2(bulb.x, low + (high - low) * level);
        painter.line_segment([bulb, surface], Stroke::new(5.0_f32, fill));
    }
}
