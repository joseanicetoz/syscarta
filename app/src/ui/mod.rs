//! The window. It reads the report and nothing else.

pub mod load;
mod save_dialog;
pub mod share;
pub mod summary;
pub mod theme;

use crate::demo;
use crate::export::Format;
use crate::model::InventoryReport;
use crate::scan::{self, LoadWatch, ScanEvent, ScanHandle, ScanSource, SECTION_DEADLINE};
use eframe::egui::{self, CentralPanel, Frame};
use save_dialog::SaveDialog;
use share::{ShareAction, ShareState};
use std::time::{Duration, Instant};
use summary::{SummaryAction, SummaryState};

const LOAD_EVERY: Duration = Duration::from_secs(2);
const TOAST: Duration = Duration::from_millis(3500);

pub struct App {
    demo: bool,
    report: InventoryReport,
    summary: SummaryState,
    scan: Option<ScanHandle>,
    load: LoadWatch,
    load_active: bool,
    share: ShareState,
    /// The report being shared. It is a copy, so nothing changes under the
    /// preview; `None` while the summary is showing.
    sharing: Option<InventoryReport>,
    dialog: Option<SaveDialog>,
    toast: Option<(String, Instant)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, demo: bool) -> Self {
        theme::install(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        let reader = source(demo).load;
        let mut app = Self {
            demo,
            report: InventoryReport::default(),
            summary: SummaryState {
                demo,
                ..Default::default()
            },
            scan: None,
            load: scan::watch_load(reader, LOAD_EVERY, move || ctx.request_repaint()),
            load_active: false,
            share: ShareState::default(),
            sharing: None,
            dialog: None,
            toast: None,
        };
        app.rescan(&cc.egui_ctx);
        app
    }

    fn rescan(&mut self, ctx: &egui::Context) {
        let ctx = ctx.clone();
        let wake = move || ctx.request_repaint();
        // Replacing the handle cancels a scan that is still running.
        self.scan = Some(scan::start(source(self.demo), SECTION_DEADLINE, wake));
        self.summary.scanning = true;
    }

    fn receive(&mut self) {
        let mut done = false;
        for event in self.scan.iter().flat_map(|s| s.events.try_iter()) {
            match event {
                ScanEvent::Started => {}
                // Rows from the last scan stay until their new ones arrive.
                ScanEvent::SectionFinished(new) => {
                    match self.report.sections.iter_mut().find(|s| s.id == new.id) {
                        Some(old) => *old = new,
                        None => self.report.sections.push(new),
                    }
                }
                ScanEvent::Finished(report) => {
                    self.report = report;
                    done = true;
                }
            }
        }
        if done {
            self.scan = None;
            self.summary.scanning = false;
        }
        if let Some(load) = self.load.latest.try_iter().last() {
            self.summary.load = load;
        }
    }

    fn receive_save(&mut self) {
        let Some(outcome) = self.dialog.as_ref().and_then(SaveDialog::outcome) else {
            return;
        };
        self.dialog = None;
        self.share.saving = false;
        // No result means the person closed the window without saving.
        if let Some(message) = outcome.and_then(|r| self.share.save_finished(r)) {
            self.say(message);
        }
    }

    fn act_on_summary(&mut self, action: SummaryAction, ctx: &egui::Context) {
        match action {
            SummaryAction::Rescan => self.rescan(ctx),
            SummaryAction::Copy(value) => {
                self.say(format!("Copied {value}"));
                ctx.copy_text(value);
            }
            SummaryAction::Share => {
                self.share.reopen();
                self.sharing = Some(self.report.clone());
            }
        }
    }

    fn act_on_share(&mut self, action: ShareAction, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(report) = &self.sharing else {
            return;
        };
        match action {
            ShareAction::Back => self.sharing = None,
            ShareAction::CopyText => {
                ctx.copy_text(self.share.output(report, Format::PlainText));
                self.say("Copied the report as text");
            }
            ShareAction::Save => {
                let format = self.share.format;
                let name = share::suggested_name(report, format);
                // Made now, so what is saved is what was on the screen.
                let content = self.share.output(report, format);
                self.dialog = Some(SaveDialog::open(name, format, content, ctx, frame));
                self.share.saving = true;
            }
        }
    }

    fn say(&mut self, message: impl Into<String>) {
        self.toast = Some((message.into(), Instant::now() + TOAST));
    }

    fn show_toast(&mut self, ctx: &egui::Context) {
        let Some((message, until)) = &self.toast else {
            return;
        };
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            self.toast = None;
        } else {
            theme::toast(ctx, message);
            ctx.request_repaint_after(left);
        }
    }
}

fn source(demo: bool) -> ScanSource {
    if demo {
        demo::source()
    } else {
        ScanSource::this_computer()
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.receive();
        self.receive_save();
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let active = !minimized && self.sharing.is_none();
        if active != self.load_active {
            self.load_active = active;
            self.load.set_active(active);
        }
        let fill = ctx.style().visuals.panel_fill;
        let panel = CentralPanel::default().frame(Frame::new().fill(fill));
        if let Some(report) = &self.sharing {
            let shown = panel.show(ctx, |ui| share::show(ui, &mut self.share, report));
            if let Some(action) = shown.inner {
                self.act_on_share(action, ctx, frame);
            }
        } else {
            let shown = panel.show(ctx, |ui| summary::show(ui, &mut self.summary, &self.report));
            if let Some(action) = shown.inner {
                self.act_on_summary(action, ctx);
            }
        }
        self.show_toast(ctx);
    }
}
