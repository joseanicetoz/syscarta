//! Turns a report into a file's text. Hiding happens before this.

use crate::model::{Field, InventoryReport, Section};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    WebPage,
    PlainText,
    Json,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::WebPage => "html",
            Self::PlainText => "txt",
            Self::Json => "json",
        }
    }
}

pub fn render(report: &InventoryReport, format: Format) -> String {
    match format {
        Format::WebPage => web_page(report),
        Format::PlainText => plain_text(report),
        Format::Json => serde_json::to_string_pretty(report).expect("reports always serialize"),
    }
}

/// `1 January 2027, 09:42 UTC`, or the stored text if it is not a date.
pub fn scan_time(report: &InventoryReport) -> String {
    match chrono::DateTime::parse_from_rfc3339(&report.generated_at) {
        Ok(t) => t.to_utc().format("%-d %B %Y, %H:%M UTC").to_string(),
        Err(_) => report.generated_at.clone(),
    }
}

pub fn heading(section: &Section) -> String {
    format!("{}: {}", section.title, section.headline)
}

pub fn load_heading(report: &InventoryReport) -> String {
    format!("At the time of the scan, {}", scan_time(report))
}

/// An item's own heading, unless it would only repeat the section's.
pub fn item_heading<'a>(section: &'a Section, title: &'a str) -> Option<&'a str> {
    (section.items.len() > 1 || title != section.title).then_some(title)
}

fn plain_text(report: &InventoryReport) -> String {
    let mut out = format!(
        "Hardware report: {}\nScanned {}\n",
        report.identity.hostname,
        scan_time(report)
    );
    let line = |out: &mut String, f: &Field| {
        let _ = writeln!(out, "  {}: {} [{}]", f.label, f.shown(), f.source);
    };
    for section in &report.sections {
        let _ = writeln!(out, "\n{}", heading(section));
        if let Some(detail) = &section.detail {
            let _ = writeln!(out, "{detail}");
        }
        for item in &section.items {
            if let Some(title) = item_heading(section, &item.title) {
                let _ = writeln!(out, " {title}");
            }
            item.fields.iter().for_each(|f| line(&mut out, f));
        }
        for gap in &section.gaps {
            let _ = writeln!(out, "  Note: {gap}");
        }
    }
    if !report.live_status.is_empty() {
        let _ = writeln!(out, "\n{}", load_heading(report));
        report.live_status.iter().for_each(|f| line(&mut out, f));
    }
    for warning in &report.warnings {
        let _ = writeln!(out, "\n{warning}");
    }
    out
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

const STYLE: &str = "\
body{font:16px/1.5 system-ui,sans-serif;max-width:760px;margin:40px auto;padding:0 20px;\
color:#0f1b2d;background:#fff}\
h1{font-size:28px;line-height:1.2;margin:0 0 4px}h2{font-size:19px;margin:28px 0 2px}\
h3{font-size:15px;margin:14px 0 2px}p{margin:0;color:#526075}.gap{color:#96410c}\
table{width:100%;border-collapse:collapse;font-size:15px}\
td{padding:4px 12px 4px 0;border-bottom:1px solid #e3e8ef;vertical-align:top;\
overflow-wrap:anywhere}td:first-child{width:32%;color:#526075}\
td:last-child{width:26%;color:#526075;font-size:13px;text-align:right;padding-right:0}\
@media print{body{margin:0;max-width:none}h2,h3{break-after:avoid}tr{break-inside:avoid}}";

fn web_page(report: &InventoryReport) -> String {
    let mut out = format!(
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>Hardware report</title><style>{STYLE}</style></head><body>\n\
         <h1>Hardware report</h1><p>{}</p><p>Scanned {}</p>\n",
        escape(&report.identity.hostname),
        escape(&scan_time(report))
    );
    for section in &report.sections {
        let _ = writeln!(out, "<h2>{}</h2>", escape(&heading(section)));
        if let Some(detail) = &section.detail {
            let _ = writeln!(out, "<p>{}</p>", escape(detail));
        }
        for gap in &section.gaps {
            let _ = writeln!(out, "<p class=\"gap\">{}</p>", escape(gap));
        }
        for item in &section.items {
            if let Some(title) = item_heading(section, &item.title) {
                let _ = writeln!(out, "<h3>{}</h3>", escape(title));
            }
            table(&mut out, &item.fields);
        }
    }
    if !report.live_status.is_empty() {
        let _ = writeln!(out, "<h2>{}</h2>", escape(&load_heading(report)));
        table(&mut out, &report.live_status);
    }
    for warning in &report.warnings {
        let _ = writeln!(out, "<p>{}</p>", escape(warning));
    }
    out.push_str("</body></html>\n");
    out
}

fn table(out: &mut String, fields: &[Field]) {
    if fields.is_empty() {
        return;
    }
    out.push_str("<table>");
    for f in fields {
        let _ = write!(
            out,
            "<tr><td>{}</td><td>{}</td><td>{}</td></tr>",
            escape(&f.label),
            escape(&f.shown()),
            escape(&f.source)
        );
    }
    out.push_str("</table>\n");
}

/// Writes beside the target and then swaps it in, so a failure part-way
/// leaves any older file whole.
pub fn save_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    let folder = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let mut random = [0u8; 8];
    getrandom::fill(&mut random).map_err(|e| std::io::Error::other(e.to_string()))?;
    let name = format!(".syscarta-{:016x}.tmp", u64::from_le_bytes(random));
    let temporary = folder.join(name);
    let write = || {
        let mut file = std::fs::File::create_new(&temporary)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    };
    write().inspect_err(|_| {
        // Nothing to remove if it could not even be created.
        let _ = std::fs::remove_file(&temporary);
    })
}
