//! Choose what to hide, see exactly what the other person gets, and save it.

use super::theme::{self, Weight};
use crate::export::{self, Format};
use crate::model::{Field, InventoryReport, Sensitivity};
use crate::redact::{private_values, redacted, Hidden, Hide, Pseudonyms};
use eframe::egui::{
    self, text::LayoutJob, vec2, Align, Color32, FontId, Frame, Layout, Margin, ScrollArea, Stroke,
    TextFormat, Ui, WidgetInfo, WidgetType,
};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareAction {
    Back,
    Save,
    CopyText,
}

pub struct ShareState {
    pub hide: Hide,
    pub format: Format,
    /// The save window is open, so a second one must not be.
    pub saving: bool,
    names: Pseudonyms,
    preview: Option<Preview>,
    problem: Option<String>,
}

impl Default for ShareState {
    fn default() -> Self {
        Self {
            hide: Hide::default(),
            format: Format::WebPage,
            saving: false,
            names: Pseudonyms::new(),
            preview: None,
            problem: None,
        }
    }
}

/// Kept between frames, and remade when a choice changes.
struct Preview {
    hide: Hide,
    format: Format,
    report: InventoryReport,
    hidden: Vec<Hidden>,
    /// The file itself, for the formats that are shown as text.
    file: String,
    /// All of the words, for counting what was changed.
    text: String,
}

impl ShareState {
    /// Call when the screen opens: same choices, new stand-in names.
    pub fn reopen(&mut self) {
        self.names = Pseudonyms::new();
        self.preview = None;
        self.problem = None;
    }

    fn prepare(&mut self, report: &InventoryReport) {
        let fresh = |p: &Preview| p.hide == self.hide && p.format == self.format;
        if self.preview.as_ref().is_some_and(fresh) {
            return;
        }
        let (report, hidden) = redacted(report, &self.hide, &mut self.names);
        self.preview = Some(Preview {
            hide: self.hide,
            format: self.format,
            file: match self.format {
                Format::WebPage => String::new(),
                format => export::render(&report, format),
            },
            text: export::render(&report, Format::PlainText),
            report,
            hidden,
        });
    }

    /// What the preview shows, as the contents of a file.
    pub fn output(&self, report: &InventoryReport, format: Format) -> String {
        match &self.preview {
            Some(p) if p.hide == self.hide => export::render(&p.report, format),
            // Nothing shown yet, so hide by the same choices.
            _ => {
                let (copy, _) = redacted(report, &self.hide, &mut Pseudonyms::new());
                export::render(&copy, format)
            }
        }
    }

    /// Takes the result of [`save`]. Returns what to tell the person if it
    /// worked; a failure stays on the screen instead.
    pub fn save_finished(&mut self, result: Result<String, String>) -> Option<String> {
        self.saving = false;
        match result {
            Ok(message) => {
                self.problem = None;
                Some(message)
            }
            Err(problem) => {
                self.problem = Some(problem);
                None
            }
        }
    }
}

/// Never holds the computer's name: file names are easy to overlook.
pub fn suggested_name(report: &InventoryReport, format: Format) -> String {
    let date = match chrono::DateTime::parse_from_rfc3339(&report.generated_at) {
        Ok(time) => {
            let time = time.with_timezone(&chrono::Local);
            time.format("-%Y-%m-%d").to_string()
        }
        Err(_) => String::new(),
    };
    format!("hardware-report{date}.{}", format.extension())
}

pub fn save(path: &Path, content: &str) -> Result<String, String> {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let name = name.to_string_lossy();
    match export::save_atomic(path, content) {
        Ok(()) => Ok(format!("Saved {name}")),
        Err(e) => Err(format!(
            "Could not save {name}: {e} Try another folder or name."
        )),
    }
}

const TICK_BOX: f32 = 20.0;
const TICK_GAP: f32 = 12.0;
const SIDE_BY_SIDE: f32 = 760.0;

pub fn show(ui: &mut Ui, state: &mut ShareState, report: &InventoryReport) -> Option<ShareAction> {
    state.prepare(report);
    let full = ui.available_rect_before_wrap();
    if full.width() < SIDE_BY_SIDE {
        return ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let action = options(ui, state, report);
                preview(ui, state, None);
                action
            })
            .inner;
    }
    let split = full.left() + (full.width() * 0.4).max(320.0);
    let (left, right) = full.split_left_right_at_x(split);
    let child = |rect| egui::UiBuilder::new().max_rect(rect);
    let action = ui
        .scope_builder(child(left), |ui| {
            ScrollArea::vertical()
                .id_salt("options")
                .auto_shrink(false)
                .show(ui, |ui| options(ui, state, report))
                .inner
        })
        .inner;
    ui.scope_builder(child(right), |ui| {
        preview(ui, state, Some(full.height()));
    });
    action
}

fn options(ui: &mut Ui, state: &mut ShareState, report: &InventoryReport) -> Option<ShareAction> {
    let p = theme::palette(ui);
    let mut action = None;
    let side = super::summary::margin(ui);
    Frame::new()
        .inner_margin(Margin::symmetric(side, 24))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if theme::button(ui, "Back to summary", false).clicked() {
                    action = Some(ShareAction::Back);
                }
                if report.platform.backend == crate::demo::BACKEND {
                    super::summary::demo_tag(ui);
                }
            });
            ui.add_space(20.0);
            ui.label(theme::text("Share report", 32.0, Weight::SemiBold, p.ink));
            ui.add_space(6.0);
            let words = "Choose what to hide. The preview is exactly what the other person gets.";
            ui.label(theme::text(words, 16.0, Weight::Regular, p.soft));
            ui.add_space(18.0);

            let private = private_values(report);
            let hidden = state.preview.as_ref().map_or(&[][..], |p| &p.hidden);
            use Sensitivity::{ComputerName, IpAddress, MacAddress, Serial};
            let hide = &mut state.hide;
            let mut group = |label: &str, on: &mut bool, kinds: &[Sensitivity]| {
                super::summary::rule(ui);
                ui.add_space(12.0);
                let label = theme::text(label, 16.0, Weight::SemiBold, p.ink);
                let response = ui
                    .scope(|ui| {
                        ui.spacing_mut().icon_width = TICK_BOX;
                        ui.spacing_mut().icon_width_inner = TICK_BOX * 0.6;
                        ui.spacing_mut().icon_spacing = TICK_GAP;
                        let widgets = &mut ui.visuals_mut().widgets;
                        for w in [
                            &mut widgets.inactive,
                            &mut widgets.hovered,
                            &mut widgets.active,
                        ] {
                            w.corner_radius = 4.into();
                            w.bg_stroke.color = p.soft;
                            w.fg_stroke = Stroke::new(2.5_f32, p.blue);
                        }
                        ui.checkbox(on, label)
                    })
                    .inner;
                theme::focus_ring(ui, &response);
                let mut found = private.iter().filter(|(k, _)| kinds.contains(k)).peekable();
                let mut lines = Vec::new();
                if found.peek().is_none() {
                    lines.push("None in this report".to_string());
                }
                for (_, value) in found {
                    let stand_in = hidden
                        .iter()
                        .find(|h| h.original.eq_ignore_ascii_case(value));
                    lines.push(match stand_in {
                        Some(h) => format!("{value} becomes {}", h.replacement),
                        None => format!("{value} will be visible"),
                    });
                }
                for line in lines {
                    ui.horizontal(|ui| {
                        ui.add_space(TICK_BOX + TICK_GAP);
                        let line = theme::text(line, 14.0, Weight::Regular, p.soft);
                        ui.add(egui::Label::new(line).wrap());
                    });
                }
                ui.add_space(12.0);
            };
            group(
                "Hide computer name",
                &mut hide.computer_name,
                &[ComputerName],
            );
            group("Hide serial numbers", &mut hide.serials, &[Serial]);
            let network = [MacAddress, IpAddress];
            group("Hide network addresses", &mut hide.network, &network);

            super::summary::rule(ui);
            ui.add_space(12.0);
            let words = "Device names can contain a person's name. \
                         Check the preview before you send it.";
            ui.label(theme::text(words, 14.0, Weight::Regular, p.soft));
            ui.add_space(12.0);
            super::summary::rule(ui);
            ui.add_space(16.0);
            ui.label(theme::text("Format", 16.0, Weight::SemiBold, p.ink));
            ui.add_space(8.0);
            format_list(ui, &mut state.format);
            if let Some(warning) = warning(&state.hide) {
                ui.add_space(16.0);
                ui.label(theme::text(warning, 16.0, Weight::Regular, p.warn));
            }
            if let Some(problem) = &state.problem {
                ui.add_space(16.0);
                ui.label(theme::text(problem, 16.0, Weight::Regular, p.warn));
            }
            ui.add_space(20.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                let save = ui.add_enabled_ui(!state.saving, |ui| {
                    theme::button(ui, "Save report", true).clicked()
                });
                if save.inner {
                    action = Some(ShareAction::Save);
                }
                if theme::button(ui, "Copy as text", false).clicked() {
                    action = Some(ShareAction::CopyText);
                }
            });
        });
    action
}

fn format_name(format: Format) -> &'static str {
    match format {
        Format::WebPage => "Web page",
        Format::PlainText => "Plain text",
        Format::Json => "JSON",
    }
}

fn format_list(ui: &mut Ui, chosen: &mut Format) {
    let p = theme::palette(ui);
    let words = |format| theme::text(format_name(format), 16.0, Weight::Regular, p.ink);
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().interact_size.y = 44.0;
            ui.spacing_mut().button_padding.x = 14.0;
            ui.visuals_mut().widgets.inactive.bg_stroke.color = p.soft;
            egui::ComboBox::from_id_salt("format")
                .width(220.0)
                .selected_text(words(*chosen))
                .show_ui(ui, |ui| {
                    for format in [Format::WebPage, Format::PlainText, Format::Json] {
                        ui.selectable_value(chosen, format, words(format));
                    }
                })
                .response
        })
        .inner;
    theme::focus_ring(ui, &response);
    response.widget_info(|| WidgetInfo {
        current_text_value: Some(format_name(*chosen).into()),
        ..WidgetInfo::labeled(WidgetType::ComboBox, true, "Format")
    });
}

fn warning(hide: &Hide) -> Option<String> {
    let visible: Vec<&str> = [
        (hide.computer_name, "computer name"),
        (hide.serials, "serial numbers"),
        (hide.network, "network addresses"),
    ]
    .into_iter()
    .filter_map(|(hidden, name)| (!hidden).then_some(name))
    .collect();
    let (last, others) = visible.split_last()?;
    let list = if others.is_empty() {
        last.to_string()
    } else {
        format!("{} and {last}", others.join(", "))
    };
    Some(format!("Anyone with this report will see your {list}."))
}

/// The page is white in both themes, because the saved one is.
const PAPER: &theme::Palette = &theme::LIGHT;

fn preview(ui: &mut Ui, state: &ShareState, height: Option<f32>) {
    let Some(preview) = &state.preview else {
        return;
    };
    let side = super::summary::margin(ui);
    Frame::new()
        .fill(theme::palette(ui).board)
        .inner_margin(Margin::symmetric(side, 28))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(height) = height {
                ui.set_min_height(height - 56.0);
            }
            // An account name is always looked for, but seldom there.
            let changed = |h: &&Hidden| {
                h.sensitivity != Sensitivity::AlwaysHidden || preview.text.contains(&h.replacement)
            };
            let count = match preview.hidden.iter().filter(changed).count() {
                0 => "Nothing is hidden".to_string(),
                1 => "1 private detail hidden".to_string(),
                n => format!("{n} private details hidden"),
            };
            ui.vertical_centered(|ui| {
                ui.set_max_width(ui.available_width().min(700.0));
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.label(theme::text(count, 16.0, Weight::Regular, Color32::WHITE));
                    ui.add_space(14.0);
                    Frame::new()
                        .fill(PAPER.bg)
                        .corner_radius(2)
                        .inner_margin(Margin::symmetric(side.min(32), 28))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let Some(height) = height else {
                                return paper(ui, preview);
                            };
                            ScrollArea::vertical()
                                .id_salt(("paper", preview.format.extension()))
                                .auto_shrink([false, true])
                                .max_height(height - 160.0)
                                .show(ui, |ui| paper(ui, preview));
                        });
                });
            });
        });
}

fn paper(ui: &mut Ui, preview: &Preview) {
    if preview.format != Format::WebPage {
        let font = FontId::monospace(13.0);
        let file = preview.file.trim_end();
        ui.label(marked(file, &preview.hidden, font, PAPER.ink));
        return;
    }
    let report = &preview.report;
    let say = |ui: &mut Ui, words: &str, size, weight, color| {
        let font = theme::font(size, weight);
        ui.label(marked(words, &preview.hidden, font, color));
    };
    say(ui, "Hardware report", 26.0, Weight::SemiBold, PAPER.ink);
    let name = &report.identity.hostname;
    say(ui, name, 16.0, Weight::Regular, PAPER.soft);
    let scanned = format!("Scanned {}", export::scan_time(report));
    say(ui, &scanned, 16.0, Weight::Regular, PAPER.soft);
    for section in &report.sections {
        ui.add_space(20.0);
        let heading = export::heading(section);
        say(ui, &heading, 17.0, Weight::SemiBold, PAPER.ink);
        if let Some(detail) = &section.detail {
            say(ui, detail, 15.0, Weight::Regular, PAPER.soft);
        }
        for gap in &section.gaps {
            say(ui, gap, 15.0, Weight::Regular, PAPER.warn);
        }
        for item in &section.items {
            if let Some(title) = export::item_heading(section, &item.title) {
                ui.add_space(10.0);
                say(ui, title, 15.0, Weight::SemiBold, PAPER.ink);
            }
            table(ui, &item.fields, &preview.hidden);
        }
    }
    if !report.live_status.is_empty() {
        ui.add_space(20.0);
        let heading = export::load_heading(report);
        say(ui, &heading, 17.0, Weight::SemiBold, PAPER.ink);
        table(ui, &report.live_status, &preview.hidden);
    }
    for warning in &report.warnings {
        ui.add_space(10.0);
        say(ui, warning, 15.0, Weight::Regular, PAPER.soft);
    }
}

fn table(ui: &mut Ui, fields: &[Field], hidden: &[Hidden]) {
    let full = ui.available_width();
    let widths = [0.32, 0.42, 0.26].map(|share| share * full);
    for f in fields {
        let top = ui.cursor().min + vec2(0.0, 3.0);
        let mut left = 0.0;
        let mut bottom = top.y;
        let shown = f.shown();
        for (n, words) in [&f.label, &shown, &f.source].into_iter().enumerate() {
            let mut cell = theme::column(ui, top + vec2(left, 0.0), widths[n] - 10.0);
            let size = if n == 2 { 13.0 } else { 15.0 };
            let color = if n == 1 { PAPER.ink } else { PAPER.soft };
            let font = theme::font(size, Weight::Regular);
            cell.label(marked(words, hidden, font, color));
            bottom = bottom.max(cell.min_rect().bottom());
            left += widths[n];
        }
        let end = egui::pos2(top.x + full, bottom + 3.0);
        ui.advance_cursor_after_rect(egui::Rect::from_min_max(top, end));
        let line = Stroke::new(1.0_f32, PAPER.line);
        ui.painter().hline(top.x..=end.x, end.y, line);
    }
}

/// Text with each stand-in blacked out, the way it is done on paper.
fn marked(words: &str, hidden: &[Hidden], font: FontId, color: Color32) -> LayoutJob {
    let plain = TextFormat::simple(font.clone(), color);
    let mark = TextFormat {
        background: PAPER.ink,
        ..TextFormat::simple(font, PAPER.bg)
    };
    let mut job = LayoutJob::default();
    let mut rest = words;
    loop {
        let next = hidden
            .iter()
            .filter_map(|h| Some((rest.find(&h.replacement)?, h.replacement.len())))
            .min();
        let Some((at, length)) = next else {
            job.append(rest, 0.0, plain);
            return job;
        };
        if at > 0 {
            job.append(&rest[..at], 0.0, plain.clone());
        }
        job.append(&rest[at..at + length], 0.0, mark.clone());
        rest = &rest[at + length..];
    }
}
