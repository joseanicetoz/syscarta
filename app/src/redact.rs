//! Hides private values on a copy of the report, just before it is shared.

use crate::model::{Field, InventoryReport, Sensitivity};
use std::collections::BTreeMap;

/// Shorter values are too likely to appear in ordinary words, so they are
/// only replaced where they are the whole text.
const SHORTEST_INSIDE: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hide {
    pub computer_name: bool,
    pub serials: bool,
    pub network: bool,
}

impl Default for Hide {
    fn default() -> Self {
        Self {
            computer_name: true,
            serials: true,
            network: true,
        }
    }
}

impl Hide {
    pub fn hides(&self, kind: Sensitivity) -> bool {
        match kind {
            Sensitivity::ComputerName => self.computer_name,
            Sensitivity::Serial => self.serials,
            Sensitivity::MacAddress | Sensitivity::IpAddress => self.network,
            Sensitivity::AlwaysHidden => true,
        }
    }
}

/// Random stand-ins, the same for equal values within one export. They say
/// nothing about the value and cannot link two reports.
#[derive(Debug, Default)]
pub struct Pseudonyms {
    used: BTreeMap<(&'static str, String), String>,
}

impl Pseudonyms {
    pub fn new() -> Self {
        Self::default()
    }

    fn replacement(&mut self, kind: Sensitivity, value: &str) -> String {
        if kind == Sensitivity::IpAddress {
            if let Ok(ip) = value.parse::<std::net::Ipv4Addr>() {
                let [a, b, ..] = ip.octets();
                return format!("{a}.{b}.x.x");
            }
        }
        let prefix = match kind {
            Sensitivity::ComputerName => "host",
            Sensitivity::Serial => "serial",
            Sensitivity::MacAddress => "mac",
            Sensitivity::IpAddress => "ip",
            Sensitivity::AlwaysHidden => "id",
        };
        let key = (prefix, value.to_lowercase());
        if let Some(token) = self.used.get(&key) {
            return token.clone();
        }
        let token = loop {
            let mut bytes = [0u8; 3];
            getrandom::fill(&mut bytes).expect("the system provides random numbers");
            let [a, b, c] = bytes;
            let token = format!("<{prefix}-{a:02x}{b:02x}{c:02x}>");
            if !self.used.values().any(|t| *t == token) {
                break token;
            }
        };
        self.used.insert(key, token.clone());
        token
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hidden {
    pub sensitivity: Sensitivity,
    pub original: String,
    pub replacement: String,
}

/// Every private value in the report, in the order shown. A value that is
/// private in two ways is listed as both.
pub fn private_values(report: &InventoryReport) -> Vec<(Sensitivity, String)> {
    let mut found: Vec<(Sensitivity, String)> = Vec::new();
    let mut add = |kind, value: &str| {
        if !value.is_empty()
            && !found
                .iter()
                .any(|(k, v)| *k == kind && v.eq_ignore_ascii_case(value))
        {
            found.push((kind, value.to_string()));
        }
    };
    add(Sensitivity::ComputerName, &report.identity.hostname);
    if let Some(id) = &report.identity.machine_id {
        add(Sensitivity::AlwaysHidden, id);
    }
    for user in &report.identity.usernames {
        add(Sensitivity::AlwaysHidden, user);
    }
    let items = report.sections.iter().flat_map(|s| &s.items);
    for f in items.flat_map(|i| &i.fields).chain(&report.live_status) {
        if let (Some(kind), Some(value)) = (f.sensitivity, &f.value) {
            add(kind, value);
        }
    }
    found
}

/// A copy that is safe to share, and what was changed in it.
pub fn redacted(
    report: &InventoryReport,
    hide: &Hide,
    names: &mut Pseudonyms,
) -> (InventoryReport, Vec<Hidden>) {
    let mut hidden: Vec<Hidden> = Vec::new();
    let mut shown = Vec::new();
    for (sensitivity, original) in private_values(report) {
        if !hide.hides(sensitivity) {
            shown.push(original);
        } else if !hidden
            .iter()
            .any(|h| h.original.eq_ignore_ascii_case(&original))
        {
            hidden.push(Hidden {
                replacement: names.replacement(sensitivity, &original),
                sensitivity,
                original,
            });
        }
    }
    let scrubber = Scrubber::new(&hidden, &shown);
    let mut copy = report.clone();
    copy.identity.usernames.clear();
    scrubber.scrub(&mut copy.identity.hostname);
    if let Some(id) = &mut copy.identity.machine_id {
        scrubber.scrub(id);
    }
    // Private values also turn up inside ordinary ones, such as a device
    // named after the computer, so every text that came from outside is read.
    for section in &mut copy.sections {
        scrubber.scrub(&mut section.headline);
        section.detail.iter_mut().for_each(|t| scrubber.scrub(t));
        section.gaps.iter_mut().for_each(|t| scrubber.scrub(t));
        for item in &mut section.items {
            scrubber.scrub(&mut item.key);
            item.parent.iter_mut().for_each(|t| scrubber.scrub(t));
            scrubber.scrub(&mut item.title);
            item.fields.iter_mut().for_each(|f| scrubber.field(f));
        }
    }
    copy.live_status.iter_mut().for_each(|f| scrubber.field(f));
    copy.warnings.iter_mut().for_each(|t| scrubber.scrub(t));
    (copy, hidden)
}

struct Word {
    /// In lowercase.
    text: Vec<char>,
    replacement: String,
    /// People's names are often short and part of other words, so they are
    /// replaced only where they stand alone.
    name: bool,
}

struct Scrubber {
    /// Longest first.
    words: Vec<Word>,
    /// Values the person chose to show. A name inside one is left alone.
    shown: Vec<Vec<char>>,
}

impl Scrubber {
    fn new(hidden: &[Hidden], shown: &[String]) -> Self {
        let mut words = Vec::new();
        for h in hidden {
            let mut spellings = vec![h.original.clone()];
            if h.sensitivity == Sensitivity::MacAddress {
                spellings.push(h.original.replace([':', '-'], ""));
                spellings.push(h.original.replace(':', "-"));
            }
            words.extend(spellings.into_iter().map(|s| Word {
                text: small(&s),
                replacement: h.replacement.clone(),
                name: h.sensitivity == Sensitivity::AlwaysHidden,
            }));
        }
        words.sort_by_key(|w| std::cmp::Reverse(w.text.len()));
        Self {
            words,
            shown: shown.iter().map(|s| small(s)).collect(),
        }
    }

    fn field(&self, field: &mut Field) {
        field.value.iter_mut().for_each(|t| self.scrub(t));
        field.note.iter_mut().for_each(|t| self.scrub(t));
        self.scrub(&mut field.source);
    }

    /// One pass from left to right, so a replacement is never read again.
    fn scrub(&self, text: &mut String) {
        let original: Vec<char> = text.chars().collect();
        let lower = small(text);
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        // Where the last shown value that was passed ends.
        let mut shown_until = 0;
        while at < original.len() {
            for s in &self.shown {
                if !s.is_empty() && lower[at..].starts_with(s) {
                    shown_until = shown_until.max(at + s.len());
                }
            }
            let hit = self.words.iter().find(|w| {
                let end = at + w.text.len();
                if !lower[at..].starts_with(&w.text) {
                    return false;
                }
                if w.name {
                    let joined = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric());
                    let before = at.checked_sub(1).and_then(|i| lower.get(i));
                    return !joined(before) && !joined(lower.get(end)) && end > shown_until;
                }
                w.text.len() >= SHORTEST_INSIDE || w.text.len() == lower.len()
            });
            match hit {
                Some(w) => {
                    out.push_str(&w.replacement);
                    at += w.text.len();
                }
                None => {
                    out.push(original[at]);
                    at += 1;
                }
            }
        }
        *text = out;
    }
}

/// Lowercase, keeping one character for each, so positions still match.
fn small(text: &str) -> Vec<char> {
    text.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}
