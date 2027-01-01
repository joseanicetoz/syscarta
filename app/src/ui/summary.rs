//! One row for each part of the computer. A row opens to every value read.

use super::load;
use super::theme::{self, Icon, Weight};
use crate::model::{Field, InventoryReport, Item, Section, SECTIONS};
use crate::normalize::{drive_size, volume_size};
use eframe::egui::{
    self, epaint::StrokeKind, pos2, vec2, Align, Frame, Id, Layout, Margin, Pos2, Rect, Sense,
    Shape, Stroke, TextEdit, Ui, WidgetInfo, WidgetType,
};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default)]
pub struct SummaryState {
    pub search: String,
    /// IDs of the open rows.
    pub open: BTreeSet<String>,
    /// Rows the search opened and the person closed again, and that search.
    pub closed: (String, BTreeSet<String>),
    /// Sections not in the report yet are on their way.
    pub scanning: bool,
    pub demo: bool,
    /// The newest load reading; the report's own is used until there is one.
    pub load: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SummaryAction {
    Share,
    Rescan,
    Copy(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlotView {
    pub name: String,
    /// The module's size, or `None` for an empty slot.
    pub module: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DriveView {
    /// Compared with the largest drive, from 0 to 1.
    pub width: f32,
    /// The part of the drive in use, or `None` when that is not known.
    pub fill: Option<f32>,
    pub caption: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Match {
    None,
    Heading,
    /// Only these values, as `item/field`.
    Fields(Vec<String>),
}

/// A filled slot whose module does not give its size.
const IN_USE: &str = "In use";

pub fn slots(section: &Section) -> Vec<SlotView> {
    section
        .items
        .iter()
        .filter(|i| i.key.starts_with("slot-"))
        .map(|i| {
            let value = |key| i.field(key).and_then(|f| f.value.clone());
            SlotView {
                name: value("locator").unwrap_or_else(|| i.title.clone()),
                module: i
                    .field("capacity")
                    .map(|f| f.value.clone().unwrap_or_else(|| IN_USE.into())),
            }
        })
        .collect()
}

pub fn drives(section: &Section) -> Vec<DriveView> {
    struct Sizes<'a> {
        drive: &'a Item,
        size: f64,
        used: Option<f64>,
        space: String,
    }
    let found: Vec<Sizes> = section
        .items
        .iter()
        .filter(|i| i.key.starts_with("drive-"))
        .map(|drive| {
            let volumes: Vec<&Item> = section
                .items
                .iter()
                .filter(|i| i.parent.as_deref() == Some(&drive.key))
                .collect();
            // Total and used, for volumes that report both.
            let known: Vec<(f64, f64, &str)> = volumes
                .iter()
                .filter_map(|v| {
                    let total = v.amount("total")?;
                    let mount = v.title.trim_start_matches("Volume ");
                    Some((total, total - v.amount("free")?, mount))
                })
                .collect();
            let used_on = |used: f64, place: &str| {
                format!("{} used on {place}", volume_size(used.max(0.0) as u64))
            };
            let used: f64 = known.iter().map(|k| k.1).sum();
            let space = match (&known[..], volumes.len()) {
                ([], 0) if drive.field("volumes").is_some() => "Volumes could not be read".into(),
                ([], 0) => "No volumes found".into(),
                ([], _) => "Space in use not reported".into(),
                ([(_, used, mount)], _) => used_on(*used, mount),
                (many, _) => used_on(used, &format!("{} volumes", many.len())),
            };
            let total = known.iter().map(|k| k.0).sum();
            Sizes {
                drive,
                size: drive.amount("size").unwrap_or(total),
                used: (!known.is_empty()).then_some(used),
                space,
            }
        })
        .collect();
    let largest = found.iter().map(|d| d.size).fold(0.0, f64::max);
    found
        .into_iter()
        .map(|d| {
            let size = d.drive.amount("size").map(|s| drive_size(s as u64));
            let name = [Some(d.drive.title.clone()), size];
            let name: Vec<String> = name.into_iter().flatten().collect();
            let share = |part: f64, whole: f64| {
                if whole > 0.0 {
                    (part / whole).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                }
            };
            DriveView {
                width: share(d.size, largest),
                fill: d.used.map(|used| share(used, d.size)),
                caption: format!("{}. {}", name.join(", "), d.space),
            }
        })
        .collect()
}

pub fn matches(section: &Section, query: &str) -> Match {
    let query = query.trim().to_lowercase();
    let has = |text: &str| text.to_lowercase().contains(&query);
    if has(&section.title) || has(&section.headline) || section.detail.as_deref().is_some_and(has) {
        return Match::Heading;
    }
    let mut found = Vec::new();
    for item in &section.items {
        let whole = has(&item.title);
        for f in &item.fields {
            if whole || has(&f.label) || f.value.as_deref().is_some_and(has) {
                found.push(format!("{}/{}", item.key, f.key));
            }
        }
    }
    if found.is_empty() {
        Match::None
    } else {
        Match::Fields(found)
    }
}

/// Room for a part's name beside its picture.
const WIDE: f32 = 900.0;
/// Below this, the part's title sits above its name.
const STACKED: f32 = 660.0;
const LABEL: f32 = 104.0;

pub fn show(
    ui: &mut Ui,
    state: &mut SummaryState,
    report: &InventoryReport,
) -> Option<SummaryAction> {
    let mut action = header(ui, state, report);
    rule(ui);
    load::show(
        ui,
        if state.load.is_empty() {
            &report.live_status
        } else {
            &state.load
        },
    );
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin {
                    left: margin(ui),
                    right: margin(ui),
                    top: 8,
                    bottom: 28,
                })
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(1184.0));
                    action = rows(ui, state, report).or(action.take());
                });
        });
    action
}

pub(super) fn margin(ui: &Ui) -> i8 {
    if ui.ctx().screen_rect().width() < STACKED {
        16
    } else {
        28
    }
}

pub(super) fn rule(ui: &mut Ui) {
    let color = theme::palette(ui).line;
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, color);
}

/// `Windows 11 Pro. Scanned today at 09:42.`
fn subtitle(state: &SummaryState, report: &InventoryReport) -> String {
    let os = report.sections.iter().find(|s| s.id == "os");
    let os = os.map(|s| format!("{}. ", s.headline)).unwrap_or_default();
    if state.scanning {
        return format!("{os}Scanning this computer.");
    }
    let scanned = match chrono::DateTime::parse_from_rfc3339(&report.generated_at) {
        Ok(time) => {
            let time = time.with_timezone(&chrono::Local);
            if time.date_naive() == chrono::Local::now().date_naive() {
                time.format("Scanned today at %H:%M.").to_string()
            } else {
                time.format("Scanned %-d %B at %H:%M.").to_string()
            }
        }
        Err(_) => String::new(),
    };
    format!("{os}{scanned}")
}

pub(super) fn computer_name(report: &InventoryReport) -> &str {
    match report.identity.hostname.as_str() {
        "" => "This computer",
        name => name,
    }
}

pub(super) fn demo_tag(ui: &mut Ui) {
    let p = theme::palette(ui);
    Frame::new()
        .stroke(Stroke::new(1.0_f32, p.warn))
        .corner_radius(3)
        .inner_margin(Margin::symmetric(8, 1))
        .show(ui, |ui| {
            ui.label(theme::text("Demo data", 14.0, Weight::Medium, p.warn));
        });
}

fn header(
    ui: &mut Ui,
    state: &mut SummaryState,
    report: &InventoryReport,
) -> Option<SummaryAction> {
    let mut action = None;
    let one_line = ui.ctx().screen_rect().width() >= 860.0;
    Frame::new()
        .inner_margin(Margin::symmetric(margin(ui), 16))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let buttons = if one_line { 450.0 } else { 120.0 };
                let width = (ui.available_width() - buttons).max(100.0);
                ui.allocate_ui_with_layout(vec2(width, 44.0), Layout::top_down(Align::Min), |ui| {
                    let p = theme::palette(ui);
                    ui.set_width(width);
                    let tag_beside = state.demo && one_line;
                    ui.horizontal(|ui| {
                        let name = computer_name(report);
                        let name = theme::text(name, theme::NAME_SIZE, Weight::SemiBold, p.ink);
                        let room = width - if tag_beside { 100.0 } else { 0.0 };
                        ui.scope(|ui| {
                            ui.set_max_width(room);
                            ui.add(egui::Label::new(name).truncate());
                        });
                        if tag_beside {
                            demo_tag(ui);
                        }
                    });
                    let line = subtitle(state, report);
                    ui.label(theme::text(line, 14.0, Weight::Regular, p.soft));
                    if state.demo && !one_line {
                        ui.add_space(4.0);
                        demo_tag(ui);
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // A half-finished report is not worth sending.
                    let share = ui.add_enabled_ui(!state.scanning, |ui| {
                        theme::icon_button(ui, Icon::Share, "Share report", true).clicked()
                    });
                    if share.inner {
                        action = Some(SummaryAction::Share);
                    }
                    let scan = ui.add_enabled_ui(!state.scanning, |ui| {
                        theme::icon_button(ui, Icon::Rescan, "Rescan", false).clicked()
                    });
                    if scan.inner {
                        action = Some(SummaryAction::Rescan);
                    }
                    if one_line {
                        search(ui, &mut state.search, 320.0);
                    }
                });
            });
            if !one_line {
                ui.add_space(12.0);
                let width = ui.available_width();
                search(ui, &mut state.search, width);
            }
        });
    action
}

fn search(ui: &mut Ui, text: &mut String, width: f32) {
    let hint = "Search parts, drivers, serials";
    let soft = theme::palette(ui).soft;
    let response = ui.add_sized(
        [width, 44.0],
        TextEdit::singleline(text)
            .id_salt("search")
            .margin(Margin::symmetric(14, 0))
            .vertical_align(Align::Center)
            .hint_text(theme::text(hint, 16.0, Weight::Regular, soft)),
    );
    theme::focus_ring(ui, &response);
}

fn rows(ui: &mut Ui, state: &mut SummaryState, report: &InventoryReport) -> Option<SummaryAction> {
    let mut action = None;
    let searching = !state.search.trim().is_empty();
    if state.closed.0 != state.search {
        state.closed = (state.search.clone(), BTreeSet::new());
    }
    let mut shown = 0;
    for (id, title) in SECTIONS {
        let section = report.sections.iter().find(|s| s.id == id);
        let found = match section {
            Some(s) => matches(s, &state.search),
            None if searching => Match::None,
            None => Match::Heading,
        };
        if found == Match::None {
            continue;
        }
        shown += 1;
        let Some(section) = section else {
            waiting(ui, title, state.scanning);
            continue;
        };
        // A row the search opened closes for that search only.
        let by_search = matches!(found, Match::Fields(_));
        let (rows, open) = if by_search {
            let closed = &mut state.closed.1;
            let open = !closed.contains(id);
            (closed, open)
        } else {
            let open = state.open.contains(id);
            (&mut state.open, open)
        };
        if heading(ui, section, open) && !rows.remove(id) {
            rows.insert(id.into());
        }
        if open {
            action = details(ui, section, &found).or(action);
        }
        ui.add_space(14.0);
        rule(ui);
    }
    if shown == 0 {
        ui.add_space(40.0);
        let p = theme::palette(ui);
        let words = "Nothing matches that search. Try a part name, a driver or a slot.";
        ui.label(theme::text(words, 16.0, Weight::Regular, p.ink));
    }
    action
}

/// Where a row's name starts, and how far down.
fn name_position(ui: &Ui, top: Pos2) -> Pos2 {
    if ui.ctx().screen_rect().width() < STACKED {
        top + vec2(0.0, 22.0)
    } else {
        top + vec2(LABEL, 0.0)
    }
}

fn waiting(ui: &mut Ui, title: &str, scanning: bool) {
    let p = theme::palette(ui);
    ui.add_space(14.0);
    let top = ui.cursor().min;
    let full = ui.available_width();
    theme::column(ui, top + vec2(0.0, 5.0), LABEL - 8.0).label(theme::text(
        title,
        15.0,
        Weight::Regular,
        p.soft,
    ));
    let words = if scanning { "Scanning" } else { "Not scanned" };
    let at = name_position(ui, top);
    theme::column(ui, at, full - LABEL).label(theme::text(
        words,
        theme::NAME_SIZE,
        Weight::Medium,
        p.soft,
    ));
    let height = at.y - top.y + 54.0;
    ui.advance_cursor_after_rect(Rect::from_min_size(top, vec2(full, height)));
    ui.add_space(14.0);
    rule(ui);
}

/// The closed part of a row. Returns whether it was clicked.
fn heading(ui: &mut Ui, section: &Section, open: bool) -> bool {
    let p = theme::palette(ui);
    let id = Id::new(("row", &section.id));
    ui.add_space(14.0);
    let top = ui.cursor().min;
    let full = ui.available_width();
    let wide = ui.ctx().screen_rect().width() >= WIDE;
    let half = full / 2.0;
    let at = name_position(ui, top);
    let indent = at.x - top.x;

    let mut title = theme::column(
        ui,
        top + vec2(0.0, if indent > 0.0 { 5.0 } else { 0.0 }),
        LABEL.max(full / 4.0) - 8.0,
    );
    if indent > 0.0 {
        title.set_max_width(LABEL - 8.0);
    }
    title.label(theme::text(&section.title, 15.0, Weight::Regular, p.soft));

    let hovered = ui
        .ctx()
        .read_response(id)
        .is_some_and(|r| r.hovered() || r.has_focus());
    let color = if hovered { p.blue } else { p.ink };
    let name_width = if wide { half - 24.0 } else { full - 32.0 } - indent;
    let mut name = theme::column(ui, at, name_width);
    name.label(theme::text(
        &section.headline,
        theme::NAME_SIZE,
        Weight::Medium,
        color,
    ));
    if let Some(detail) = &section.detail {
        name.label(theme::text(detail, 15.0, Weight::Regular, p.soft));
    }

    let name_bottom = name.min_rect().bottom();
    let mut extra = if wide {
        theme::column(ui, top + vec2(half, 4.0), half - 48.0)
    } else {
        theme::column(ui, pos2(at.x, name_bottom + 8.0), full - indent)
    };
    let used = extras(&mut extra, section);
    let bottom = title.min_rect().bottom().max(name_bottom).max(if used {
        extra.min_rect().bottom()
    } else {
        f32::NEG_INFINITY
    });

    let rect = Rect::from_min_max(top, pos2(top.x + full, bottom));
    ui.advance_cursor_after_rect(rect);
    let response = ui.interact(rect, id, Sense::click());
    theme::focus_ring(ui, &response);
    theme::chevron(ui, pos2(rect.right() - 12.0, at.y + 14.0), open);
    let spoken = format!("{}: {}", section.title, section.headline);
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::CollapsingHeader, true, open, &spoken));
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// Slots, drive bars and what is missing. Returns whether there was any.
fn extras(ui: &mut Ui, section: &Section) -> bool {
    let p = theme::palette(ui);
    let slots = slots(section);
    let drives = drives(section);
    if slots.len() > MOST_DRAWN {
        ui.label(theme::text(
            slot_totals(&slots),
            15.0,
            Weight::Regular,
            p.soft,
        ));
    } else if !slots.is_empty() {
        draw_slots(ui, &slots);
    }
    for d in &drives {
        draw_drive(ui, d);
    }
    for gap in &section.gaps {
        ui.add_space(4.0);
        ui.label(theme::text(gap, 15.0, Weight::Regular, p.warn));
    }
    !(slots.is_empty() && drives.is_empty() && section.gaps.is_empty())
}

/// Servers can have over a hundred slots, too many to draw one by one.
const MOST_DRAWN: usize = 16;

/// `96 with 64 GB, 32 empty`, in the order first seen.
fn slot_totals(slots: &[SlotView]) -> String {
    let mut totals: Vec<(&Option<String>, usize)> = Vec::new();
    for slot in slots {
        match totals
            .iter_mut()
            .find(|(module, _)| *module == &slot.module)
        {
            Some((_, count)) => *count += 1,
            None => totals.push((&slot.module, 1)),
        }
    }
    let words: Vec<String> = totals
        .into_iter()
        .map(|(module, count)| match module {
            Some(size) if size == IN_USE => format!("{count} in use"),
            Some(size) => format!("{count} with {size}"),
            None => format!("{count} empty"),
        })
        .collect();
    words.join(", ")
}

fn draw_slots(ui: &mut Ui, slots: &[SlotView]) {
    const GAP: f32 = 6.0;
    const HEIGHT: f32 = 50.0;
    let p = theme::palette(ui);
    let columns = slots.len().clamp(2, 4);
    let width = ui.available_width().min(560.0);
    let cell = (width - GAP * (columns - 1) as f32) / columns as f32;
    for line in slots.chunks(columns) {
        let (row, _) = ui.allocate_exact_size(vec2(width, HEIGHT + GAP), Sense::hover());
        for (n, slot) in line.iter().enumerate() {
            let left = row.left() + n as f32 * (cell + GAP);
            let rect = Rect::from_min_size(pos2(left, row.top()), vec2(cell, HEIGHT));
            let painter = ui.painter();
            let (color, words) = match &slot.module {
                Some(size) => {
                    painter.rect_filled(rect, 3.0, p.board);
                    let edge = rect.with_min_y(rect.bottom() - 4.0);
                    painter.rect_filled(edge, 0.0, p.copper);
                    (egui::Color32::WHITE, size.as_str())
                }
                None => {
                    let r = rect.shrink(0.5);
                    let corners = [
                        r.left_top(),
                        r.right_top(),
                        r.right_bottom(),
                        r.left_bottom(),
                        r.left_top(),
                    ];
                    let stroke = Stroke::new(1.0_f32, p.soft);
                    painter.extend(Shape::dashed_line(&corners, stroke, 4.0, 3.0));
                    (p.soft, "Empty")
                }
            };
            let at = rect.min + vec2(9.0, 4.0);
            theme::line(ui, at, cell - 14.0, &slot.name, 14.0, color);
            theme::line(ui, at + vec2(0.0, 19.0), cell - 14.0, words, 14.0, color);
            let spoken = format!("Slot {}, {words}", slot.name);
            ui.interact(
                rect,
                ui.id().with(("slot", left as i32, row.top() as i32)),
                Sense::hover(),
            )
            .widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, &spoken));
        }
    }
}

fn draw_drive(ui: &mut Ui, drive: &DriveView) {
    let p = theme::palette(ui);
    let full = ui.available_width();
    if drive.width > 0.0 {
        let (row, _) = ui.allocate_exact_size(vec2(full, 14.0), Sense::hover());
        // A small drive beside a huge one still needs to be seen.
        let outer = row.with_max_x(row.left() + (full * drive.width).max(14.0));
        ui.painter().rect_filled(outer, 3.0, p.line);
        match drive.fill {
            Some(fill) => {
                let used = outer.with_max_x(outer.left() + outer.width() * fill);
                ui.painter()
                    .with_clip_rect(used)
                    .rect_filled(outer, 3.0, p.bar);
            }
            None => {
                let stroke = Stroke::new(1.0_f32, p.soft);
                ui.painter()
                    .rect_stroke(outer, 3.0, stroke, StrokeKind::Inside);
            }
        }
    }
    ui.label(theme::text(&drive.caption, 14.0, Weight::Regular, p.soft));
    ui.add_space(8.0);
}

/// Every value in an open row. Returns a value to copy.
fn details(ui: &mut Ui, section: &Section, found: &Match) -> Option<SummaryAction> {
    let mut action = None;
    let p = theme::palette(ui);
    let visible = |item: &Item, f: &Field| match found {
        Match::Fields(keys) => keys.contains(&format!("{}/{}", item.key, f.key)),
        _ => true,
    };
    let indent = name_position(ui, Pos2::ZERO).x;
    ui.add_space(12.0);
    for (n, item) in section.items.iter().enumerate() {
        let fields: Vec<&Field> = item.fields.iter().filter(|f| visible(item, f)).collect();
        if fields.is_empty() {
            continue;
        }
        if section.items.len() > 1 {
            let at = ui.cursor().min + vec2(indent, 6.0);
            let width = ui.available_width() - indent;
            let mut head = theme::column(ui, at, width);
            head.label(theme::text(&item.title, 16.0, Weight::SemiBold, p.ink));
            let bottom = head.min_rect().bottom() + 2.0;
            let start = ui.cursor().min;
            let rect = Rect::from_min_max(start, pos2(start.x + indent + width, bottom));
            ui.advance_cursor_after_rect(rect);
        }
        for f in fields {
            if let Some(value) = detail(ui, indent, Id::new(("value", &section.id, n, &f.key)), f) {
                action = Some(SummaryAction::Copy(value));
            }
        }
    }
    action
}

fn detail(ui: &mut Ui, indent: f32, id: Id, f: &Field) -> Option<String> {
    let p = theme::palette(ui);
    let start = ui.cursor().min;
    let left = start.x + indent;
    let width = ui.available_width() - indent;
    let narrow = ui.ctx().screen_rect().width() < 700.0;
    let (label_w, source_w) = if narrow { (110.0, 0.0) } else { (170.0, 210.0) };
    let value_w = width - label_w - source_w;

    let mut label = theme::column(ui, pos2(left, start.y + 4.0), label_w - 12.0);
    label.label(theme::text(&f.label, 15.0, Weight::Regular, p.soft));

    let words = f.shown();
    let color = if f.value.is_some() { p.ink } else { p.soft };
    let galley = ui.fonts(|fonts| {
        let font = theme::font(16.0, Weight::Regular);
        fonts.layout(words.clone(), font, color, value_w - 12.0)
    });
    let at = pos2(left + label_w, start.y + 3.0);
    let mut bottom = at.y + galley.size().y;
    let value_rect =
        Rect::from_min_size(at, vec2(value_w - 12.0, galley.size().y)).expand2(vec2(6.0, 3.0));
    let mut copied = None;
    let response = ui.interact(
        value_rect,
        id,
        if f.value.is_some() {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if f.value.is_some() {
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &words));
        if response.hovered() {
            ui.painter().rect_filled(value_rect, 4.0, p.tint);
        }
        theme::focus_ring(ui, &response);
        if response.on_hover_text("Click to copy").clicked() {
            copied = f.value.clone();
        }
    } else {
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, &words));
    }
    ui.painter().galley(at, galley, color);

    let source_at = if narrow {
        pos2(left + label_w, bottom)
    } else {
        pos2(left + label_w + value_w, start.y + 5.0)
    };
    let source_width = if narrow { value_w } else { source_w };
    let mut source = theme::column(ui, source_at, source_width);
    let align = if narrow { Align::Min } else { Align::Max };
    source.with_layout(Layout::top_down(align), |ui| {
        ui.label(theme::text(&f.source, 13.0, Weight::Regular, p.soft));
    });
    bottom = bottom
        .max(label.min_rect().bottom())
        .max(source.min_rect().bottom());
    let end = pos2(start.x + indent + width, bottom + 3.0);
    ui.advance_cursor_after_rect(Rect::from_min_max(start, end));
    copied
}
