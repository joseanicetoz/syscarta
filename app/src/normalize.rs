//! Turns raw facts into the report. Keys, labels, units, completeness and
//! privacy tags are decided here and nowhere else, so every operating system
//! gets the same ones.

use crate::facts::*;
use crate::model::*;

/// Builds one report section from the facts of any operating system.
pub fn section(facts: &Facts) -> Section {
    match facts {
        Facts::Cpu(f) => cpu(f),
        Facts::Memory(f) => memory(f),
        Facts::Graphics(f) => graphics(f),
        Facts::Storage(f) => storage(f),
        Facts::Motherboard(f) => motherboard(f),
        Facts::Network(f) => network(f),
        Facts::Devices(f) => devices(f),
        Facts::Os(f) => os(f),
    }
}

pub fn load_fields(load: &LoadFacts) -> Vec<Field> {
    vec![
        field("cpu_load", "Processor load", &load.cpu_percent, |v| {
            (format!("{v:.0}%"), Some((f64::from(*v), Unit::Percent)))
        }),
        field("memory_used", "Memory in use", &load.used_bytes, bytes),
        field(
            "memory_usable",
            "Usable memory",
            &load.usable_bytes,
            memory_bytes,
        ),
        field(
            "cpu_temperature",
            "Processor temperature",
            &load.cpu_celsius,
            |v| (format!("{v:.0} °C"), Some((f64::from(*v), Unit::Celsius))),
        ),
    ]
}

type Shown = (String, Option<(f64, Unit)>);

fn field<T>(key: &str, label: &str, reading: &Reading<T>, show: impl Fn(&T) -> Shown) -> Field {
    let mut out = Field {
        key: key.into(),
        label: label.into(),
        value: None,
        quantity: None,
        source: reading.source().into(),
        sensitivity: None,
        missing: reading.reason(),
        note: None,
    };
    match reading {
        Reading::Found {
            value, approximate, ..
        } => {
            let (text, quantity) = show(value);
            out.value = Some(text);
            out.quantity = quantity.map(|(amount, unit)| Quantity { amount, unit });
            out.note = approximate.then(|| "Approximate".into());
        }
        Reading::Missing { detail, .. } => out.note = detail.clone(),
    }
    out
}

fn text(key: &str, label: &str, reading: &Reading<String>) -> Field {
    field(key, label, reading, |v| (v.clone(), None))
}

fn private(mut field: Field, sensitivity: Sensitivity) -> Field {
    field.sensitivity = Some(sensitivity);
    field
}

fn known(key: &str, label: &str, value: &str, source: &str) -> Field {
    text(key, label, &Reading::found(value.to_string(), source))
}

fn count(v: &u32) -> Shown {
    (v.to_string(), Some((f64::from(*v), Unit::Count)))
}

fn hertz(v: &u64) -> Shown {
    let ghz = *v as f64 / 1e9;
    (
        format!("{} GHz", trimmed(ghz, 2)),
        Some((*v as f64, Unit::Hertz)),
    )
}

fn trimmed(value: f64, decimals: usize) -> String {
    let s = format!("{value:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

const GIB: f64 = 1073741824.0;

/// Memory in the binary units people know as "GB", to one decimal.
fn bytes(v: &u64) -> Shown {
    let gb = *v as f64 / GIB;
    let text = if gb < 0.1 {
        format!("{:.0} MB", *v as f64 / 1048576.0)
    } else {
        format!("{} GB", trimmed(gb, 1))
    };
    (text, Some((*v as f64, Unit::Bytes)))
}

/// A memory total. Large ones are rounded, since part is reserved by hardware.
fn memory_bytes(v: &u64) -> Shown {
    let gb = *v as f64 / GIB;
    if gb >= 10.0 {
        (format!("{gb:.0} GB"), Some((*v as f64, Unit::Bytes)))
    } else {
        bytes(v)
    }
}

/// Decimal units, matching the size printed on the drive.
pub fn drive_size(v: u64) -> String {
    let v = v as f64;
    // A size moves up a unit only where it would round to 1000 of the last.
    let (amount, unit) = if v >= 0.9995e12 {
        (v / 1e12, "TB")
    } else if v >= 0.9995e9 {
        (v / 1e9, "GB")
    } else {
        (v / 1e6, "MB")
    };
    let whole = amount.round();
    if unit != "TB" || (amount - whole).abs() / whole.max(1.0) < 0.03 {
        format!("{whole:.0} {unit}")
    } else {
        format!("{} {unit}", trimmed(amount, 1))
    }
}

/// Space on a volume, precise enough to compare used with total.
pub fn volume_size(v: u64) -> String {
    let v = v as f64;
    if v >= 1e12 {
        format!("{:.2} TB", v / 1e12)
    } else if v >= 1e9 {
        format!("{:.0} GB", v / 1e9)
    } else {
        format!("{:.0} MB", v / 1e6)
    }
}

fn link_speed(v: &u64) -> Shown {
    let v = *v as f64;
    let text = if v >= 1e9 {
        format!("{} Gb/s", trimmed(v / 1e9, 1))
    } else {
        format!("{} Mb/s", trimmed(v / 1e6, 0))
    };
    (text, Some((v, Unit::BitsPerSecond)))
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn joined(parts: Vec<Option<String>>) -> Option<String> {
    let parts: Vec<_> = parts.into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

fn item(key: impl Into<String>, title: impl Into<String>, fields: Vec<Field>) -> Item {
    Item {
        key: key.into(),
        parent: None,
        title: title.into(),
        fields,
    }
}

fn title(id: SectionId) -> &'static str {
    let known = SECTIONS.iter().find(|(key, _)| *key == id.as_str());
    known.map_or("", |(_, title)| title)
}

fn finish(
    id: SectionId,
    headline: Option<String>,
    detail: Option<String>,
    items: Vec<Item>,
) -> Section {
    let mut fields = items.iter().flat_map(|i| &i.fields).peekable();
    let any_value = fields.clone().any(|f| f.value.is_some());
    let any_field = fields.peek().is_some();
    let gaps = if any_value {
        gaps(&items)
    } else {
        unread_section(title(id), &items).unwrap_or_else(|| gaps(&items))
    };
    let completeness = if any_field && !any_value {
        Completeness::Unavailable
    } else if gaps.is_empty() {
        Completeness::Complete
    } else {
        Completeness::Partial
    };
    let shown = completeness != Completeness::Unavailable;
    Section {
        id: id.as_str().into(),
        title: title(id).into(),
        headline: headline
            .filter(|_| shown)
            .unwrap_or_else(|| "Not available".into()),
        detail: detail.filter(|_| shown),
        completeness,
        items,
        gaps,
    }
}

/// One sentence per reason, naming everything it affects.
fn gaps(items: &[Item]) -> Vec<String> {
    use MissingReason::*;
    [AccessDenied, TimedOut, Failed, NotSupported]
        .into_iter()
        .filter_map(|reason| {
            let mut labels: Vec<&str> = Vec::new();
            for f in items.iter().flat_map(|i| &i.fields) {
                if f.missing == Some(reason) && !labels.contains(&f.label.as_str()) {
                    labels.push(&f.label);
                }
            }
            gap(&labels, reason)
        })
        .collect()
}

/// When one reason hides a whole section, name the section, not every value.
fn unread_section(title: &str, items: &[Item]) -> Option<Vec<String>> {
    let mut reasons = items.iter().flat_map(|i| &i.fields).map(|f| f.missing);
    let first = reasons.next()??;
    let same = reasons.all(|r| r == Some(first)) && first != MissingReason::NotPresent;
    same.then(|| gap(&[title], first).into_iter().collect())
}

fn gap(labels: &[&str], reason: MissingReason) -> Option<String> {
    let many = labels.len() > 1 || labels.first().is_some_and(|l| l.ends_with('s'));
    let names = sentence_list(labels)?;
    Some(match reason {
        MissingReason::AccessDenied if many => format!("{names} need administrator access."),
        MissingReason::AccessDenied => format!("{names} needs administrator access."),
        MissingReason::TimedOut => format!("{names} took too long to read."),
        MissingReason::NotSupported => format!("{names} cannot be read by this version."),
        _ => format!("{names} could not be read."),
    })
}

fn sentence_list(labels: &[&str]) -> Option<String> {
    let lower = |l: &str| {
        let mut chars = l.chars();
        match (chars.next(), chars.next()) {
            (Some(a), Some(b)) if b.is_lowercase() => {
                a.to_lowercase().collect::<String>() + &l[a.len_utf8()..]
            }
            _ => l.to_string(),
        }
    };
    let (first, rest) = labels.split_first()?;
    let mut names = vec![first.to_string()];
    names.extend(rest.iter().map(|l| lower(l)));
    let last = names.pop()?;
    Some(if names.is_empty() {
        last
    } else {
        format!("{} and {last}", names.join(", "))
    })
}

fn clean_cpu_name(raw: &str) -> String {
    let raw = raw
        .replace("(R)", "")
        .replace("(TM)", "")
        .replace("(tm)", "");
    let raw = raw.split(" @ ").next().unwrap_or_default();
    raw.split_whitespace()
        .filter(|w| *w != "CPU" && *w != "Processor" && !w.ends_with("-Core"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn cpu(f: &CpuFacts) -> Section {
    let clock = match (f.max_hz.value(), f.base_hz.value()) {
        (Some(max), _) => Some(format!("up to {}", hertz(max).0)),
        (None, Some(base)) => Some(format!("{} base", hertz(base).0)),
        _ => None,
    };
    let detail = joined(vec![
        f.cores
            .value()
            .map(|n| plural(*n as usize, "core", "cores")),
        f.threads
            .value()
            .map(|n| plural(*n as usize, "thread", "threads")),
        clock,
    ]);
    let fields = vec![
        text("name", "Name", &f.name),
        text("vendor", "Maker", &f.vendor),
        field("cores", "Cores", &f.cores, count),
        field("threads", "Threads", &f.threads, count),
        field("base_clock", "Base clock", &f.base_hz, hertz),
        field("max_clock", "Maximum clock", &f.max_hz, hertz),
    ];
    let headline = f
        .name
        .value()
        .map(|n| clean_cpu_name(n))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Unknown processor".into());
    finish(
        SectionId::Cpu,
        Some(headline),
        detail,
        vec![item("cpu", "Processor", fields)],
    )
}

/// The value shared by every module, or `None` when they differ.
fn shared<'a, T: PartialEq>(mut values: impl Iterator<Item = Option<&'a T>>) -> Option<&'a T> {
    let first = values.next()??;
    values.all(|v| v == Some(first)).then_some(first)
}

fn memory(f: &MemoryFacts) -> Section {
    let mut total = vec![field(
        "usable",
        "Usable memory",
        &f.usable_bytes,
        memory_bytes,
    )];
    let mut headline = f
        .usable_bytes
        .value()
        .map(|v| format!("{} usable", memory_bytes(v).0));
    let mut detail = None;
    let mut slots = Vec::new();
    match &f.slots {
        Reading::Missing {
            reason: MissingReason::NotPresent,
            ..
        } => {}
        missing @ Reading::Missing { .. } => {
            total.push(field("slots", "Slots and modules", missing, |_| {
                (String::new(), None)
            }));
        }
        Reading::Found { value, source, .. } => {
            for (n, slot) in value.iter().enumerate() {
                slots.push(memory_slot(n, slot, source));
            }
            let soldered = match &f.soldered_bytes {
                Reading::Found { value, .. } => Some(*value),
                Reading::Missing {
                    reason: MissingReason::NotPresent,
                    ..
                } => Some(0),
                // A total without it would be wrong, so none is given.
                Reading::Missing { .. } => None,
            };
            if soldered != Some(0) {
                total.push(field(
                    "soldered",
                    "Soldered memory",
                    &f.soldered_bytes,
                    bytes,
                ));
            }
            let modules: Vec<_> = value.iter().filter_map(|s| s.module.as_ref()).collect();
            let sizes: Option<Vec<u64>> = modules
                .iter()
                .map(|m| m.capacity_bytes.value().copied())
                .collect();
            if let Some((sizes, soldered)) = sizes.filter(|s| !s.is_empty()).zip(soldered) {
                let kind = shared(modules.iter().map(|m| m.kind.value()));
                let speed = shared(modules.iter().map(|m| m.speed_mts.value()));
                let kind = match (kind, speed) {
                    // The type of the soldered part may differ.
                    _ if soldered > 0 => String::new(),
                    (Some(k), Some(s)) => format!(" {k}-{s}"),
                    (Some(k), None) => format!(" {k}"),
                    _ => String::new(),
                };
                headline = Some(format!(
                    "{}{kind}",
                    bytes(&(soldered + sizes.iter().sum::<u64>())).0
                ));
            }
            let free = value.len() - modules.len();
            detail = match (value.len(), free) {
                (0, _) => None,
                (1, 0) => Some("1 slot, in use".into()),
                (n, 0) => Some(format!("{n} slots, all in use")),
                (n, free) => Some(format!("{free} of {n} slots free")),
            };
            if let (Some(text), Some(size @ 1..)) = (&mut detail, soldered) {
                *text = format!("{} soldered, {text}", bytes(&size).0);
            }
        }
    }
    let mut items = vec![item("memory", "Memory", total)];
    items.extend(slots);
    finish(SectionId::Memory, headline, detail, items)
}

fn memory_slot(n: usize, slot: &MemorySlot, source: &str) -> Item {
    let name = match slot.locator.value() {
        Some(l) if l.len() <= 3 => format!("Slot {l}"),
        Some(l) => l.clone(),
        None => format!("Slot {}", n + 1),
    };
    let mut fields = Vec::new();
    if slot.locator.value().is_some() {
        fields.push(text("locator", "Position", &slot.locator));
    }
    match &slot.module {
        None => fields.push(known("state", "Module", "Empty", source)),
        Some(m) => fields.extend([
            field("capacity", "Size", &m.capacity_bytes, bytes),
            text("kind", "Type", &m.kind),
            field("speed", "Speed", &m.speed_mts, |v| {
                (
                    format!("{v} MT/s"),
                    Some((f64::from(*v) * 1e6, Unit::TransfersPerSecond)),
                )
            }),
            text("maker", "Maker", &m.manufacturer),
            text("part", "Part number", &m.part_number),
        ]),
    }
    item(format!("slot-{n}"), name, fields)
}

fn graphics(f: &GraphicsFacts) -> Section {
    let mut items = Vec::new();
    let mut headline = None;
    let mut detail = None;
    match f.adapters.value() {
        None => items.push(missing_list("adapters", "Graphics cards", &f.adapters)),
        Some(adapters) => {
            for (n, a) in adapters.iter().enumerate() {
                items.push(item(
                    format!("adapter-{n}"),
                    a.name.value().map_or("Graphics card", String::as_str),
                    vec![
                        text("name", "Name", &a.name),
                        field("vram", "Dedicated memory", &a.vram_bytes, bytes),
                        text("driver", "Driver", &a.driver),
                    ],
                ));
            }
            // Lead with the most capable card, not the first one listed.
            let best = adapters
                .iter()
                .rev()
                .max_by_key(|a| a.vram_bytes.value().copied().unwrap_or(0));
            headline = Some(match best {
                Some(a) => a
                    .name
                    .value()
                    .cloned()
                    .unwrap_or_else(|| "Unknown graphics card".into()),
                None => "No graphics card found".into(),
            });
            detail = best.and_then(|a| {
                joined(vec![
                    a.vram_bytes.value().map(|v| memory_bytes(v).0),
                    a.driver.value().map(|d| format!("driver {d}")),
                    (adapters.len() > 1)
                        .then(|| plural(adapters.len() - 1, "other card", "other cards")),
                ])
            });
        }
    }
    match f.displays.value() {
        None => items.push(missing_list("displays", "Displays", &f.displays)),
        Some(displays) => {
            for (n, d) in displays.iter().enumerate() {
                items.push(item(
                    format!("display-{n}"),
                    d.name.value().map_or("Display", String::as_str),
                    vec![
                        text("name", "Display", &d.name),
                        field("resolution", "Resolution", &d.resolution, |(w, h)| {
                            (format!("{w} × {h}"), None)
                        }),
                        field("refresh", "Refresh rate", &d.refresh_hz, |v| {
                            (format!("{v} Hz"), Some((f64::from(*v), Unit::Hertz)))
                        }),
                    ],
                ));
            }
        }
    }
    finish(SectionId::Graphics, headline, detail, items)
}

fn missing_list<T>(key: &str, label: &str, reading: &Reading<T>) -> Item {
    item(
        key,
        label,
        vec![field(key, label, reading, |_| (String::new(), None))],
    )
}

fn storage(f: &StorageFacts) -> Section {
    let Some(drives) = f.drives.value() else {
        return finish(
            SectionId::Storage,
            None,
            None,
            vec![missing_list("drives", "Drives", &f.drives)],
        );
    };
    let mut items = Vec::new();
    for (n, d) in drives.iter().enumerate() {
        let key = format!("drive-{n}");
        let mut fields = vec![
            text("name", "Name", &d.name),
            field("size", "Size", &d.size_bytes, |v| {
                (drive_size(*v), Some((*v as f64, Unit::Bytes)))
            }),
            text("media", "Type", &d.media),
            text("bus", "Connection", &d.bus),
            private(
                text("serial", "Drive serial", &d.serial),
                Sensitivity::Serial,
            ),
        ];
        if d.volumes
            .reason()
            .is_some_and(|r| r != MissingReason::NotPresent)
        {
            fields.push(field("volumes", "Volumes", &d.volumes, |_| {
                (String::new(), None)
            }));
        }
        let name = d.name.value().map_or("Drive", String::as_str);
        items.push(item(&key, name, fields));
        for v in d.volumes.value().into_iter().flatten() {
            let space = |v: &u64| (volume_size(*v), Some((*v as f64, Unit::Bytes)));
            let mut volume = item(
                format!("volume-{}", v.mount),
                format!("Volume {}", v.mount),
                vec![
                    text("file_system", "File system", &v.file_system),
                    field("total", "Total space", &v.total_bytes, space),
                    field("free", "Free space", &v.free_bytes, space),
                ],
            );
            volume.parent = Some(key.clone());
            items.push(volume);
        }
    }
    // A storage pool is listed without a size, and is not one more drive.
    let sizes: Vec<u64> = drives
        .iter()
        .filter_map(|d| d.size_bytes.value().copied())
        .collect();
    let total: u64 = sizes.iter().sum();
    let headline = match sizes.len() {
        _ if drives.is_empty() => "No drives found".into(),
        0 => plural(drives.len(), "drive", "drives"),
        1 => format!("{} drive", drive_size(total)),
        n => format!("{} across {n} drives", drive_size(total)),
    };
    finish(SectionId::Storage, Some(headline), None, items)
}

fn motherboard(f: &BoardFacts) -> Section {
    let vendor = f.vendor.value().cloned();
    let bios = f.bios_version.value().map(|v| format!("BIOS {v}"));
    let (headline, detail) = match f.product.value() {
        Some(product) => (product.clone(), joined(vec![vendor, bios])),
        None => (
            vendor.unwrap_or_else(|| "Unknown motherboard".into()),
            joined(vec![bios]),
        ),
    };
    let fields = vec![
        text("vendor", "Maker", &f.vendor),
        text("product", "Model", &f.product),
        text("bios_version", "BIOS version", &f.bios_version),
        text("bios_date", "BIOS date", &f.bios_date),
        private(
            text("board_serial", "Board serial", &f.board_serial),
            Sensitivity::Serial,
        ),
        private(
            text("system_serial", "System serial", &f.system_serial),
            Sensitivity::Serial,
        ),
    ];
    finish(
        SectionId::Motherboard,
        Some(headline),
        detail,
        vec![item("board", "Motherboard", fields)],
    )
}

fn network(f: &NetworkFacts) -> Section {
    let Some(adapters) = f.adapters.value() else {
        return finish(
            SectionId::Network,
            None,
            None,
            vec![missing_list("adapters", "Network adapters", &f.adapters)],
        );
    };
    let is_up = |a: &NetAdapter| a.connected.value() == Some(&true);
    let mut items = Vec::new();
    for (n, a) in adapters.iter().enumerate() {
        let mut fields = vec![
            text("name", "Name", &a.name),
            field("connected", "Status", &a.connected, |up| {
                (if *up { "Connected" } else { "Not connected" }.into(), None)
            }),
            field("link_speed", "Link speed", &a.link_bps, link_speed),
            private(text("mac", "MAC address", &a.mac), Sensitivity::MacAddress),
        ];
        match &a.addresses {
            Reading::Found { value, source, .. } => {
                for (i, ip) in value.iter().enumerate() {
                    let label = if ip.is_ipv4() {
                        "IPv4 address"
                    } else {
                        "IPv6 address"
                    };
                    fields.push(private(
                        known(&format!("address-{i}"), label, &ip.to_string(), source),
                        Sensitivity::IpAddress,
                    ));
                }
            }
            missing => fields.push(private(
                field("addresses", "IP addresses", missing, |_| {
                    (String::new(), None)
                }),
                Sensitivity::IpAddress,
            )),
        }
        let name = a.name.value().map_or("Network adapter", String::as_str);
        items.push(item(format!("adapter-{n}"), name, fields));
    }
    let lead = adapters
        .iter()
        .find(|a| is_up(a))
        .or_else(|| adapters.first());
    let headline = match lead {
        None => "No network adapters found".into(),
        Some(a) => a
            .name
            .value()
            .cloned()
            .unwrap_or_else(|| "Unknown adapter".into()),
    };
    let detail = lead.and_then(|a| {
        let state = match (a.connected.value(), a.link_bps.value()) {
            (Some(true), Some(v)) => Some(format!("Connected at {}", link_speed(v).0)),
            (Some(true), None) => Some("Connected".into()),
            (Some(false), _) => Some("Not connected".into()),
            (None, _) => None,
        };
        let others = (adapters.len() > 1)
            .then(|| plural(adapters.len() - 1, "other adapter", "other adapters"));
        joined(vec![state, others])
    });
    finish(SectionId::Network, Some(headline), detail, items)
}

fn devices(f: &DeviceFacts) -> Section {
    let list = |key: &str, one: &str, many: &str, reading: &Reading<Vec<String>>| {
        let fields = match reading {
            Reading::Found { value, source, .. } => value
                .iter()
                .enumerate()
                .map(|(n, name)| known(&format!("{key}-{n}"), one, name, source))
                .collect(),
            missing => vec![field(key, many, missing, |_| (String::new(), None))],
        };
        item(key, many, fields)
    };
    let items = vec![
        list("audio", "Audio", "Audio devices", &f.audio),
        list("usb", "USB", "USB devices", &f.usb),
    ];
    let audio = f.audio.value().map(Vec::len);
    let usb = f.usb.value().map(Vec::len);
    let total = audio.unwrap_or(0) + usb.unwrap_or(0);
    let headline = if total == 0 {
        "No devices found".into()
    } else {
        plural(total, "device", "devices")
    };
    let detail = joined(vec![
        audio.map(|n| format!("{n} audio")),
        usb.map(|n| format!("{n} USB")),
    ]);
    finish(
        SectionId::Devices,
        Some(headline),
        detail.filter(|_| total > 0),
        items,
    )
}

fn os(f: &OsFacts) -> Section {
    let bits = f.arch.value().map(|a| {
        match a.as_str() {
            "x86_64" => "64-bit",
            "aarch64" => "64-bit ARM",
            "x86" => "32-bit",
            other => other,
        }
        .to_string()
    });
    let detail = joined(vec![
        f.version.value().map(|v| format!("Version {v}")),
        bits,
    ]);
    let fields = vec![
        text("name", "Name", &f.name),
        text("version", "Version", &f.version),
        text("build", "Build", &f.build),
        text("arch", "Architecture", &f.arch),
        field("uptime", "Running for", &f.uptime_secs, |s| {
            let (d, h, m) = (s / 86400, s / 3600 % 24, s / 60 % 60);
            let text = match (d, h) {
                (0, 0) => format!("{m} min"),
                (0, _) => format!("{h} h {m} min"),
                _ => format!("{} {h} h", plural(d as usize, "day", "days")),
            };
            (text, Some((*s as f64, Unit::Seconds)))
        }),
        private(
            text("computer_name", "Computer name", &f.computer_name),
            Sensitivity::ComputerName,
        ),
    ];
    let headline = f
        .name
        .value()
        .cloned()
        .unwrap_or_else(|| "Unknown system".into());
    finish(
        SectionId::Os,
        Some(headline),
        detail,
        vec![item("os", "System", fields)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::MissingReason::*;
    use crate::model::{Completeness, Sensitivity};

    const GIB: u64 = 1 << 30;

    fn module(gib: u64) -> Option<MemoryModule> {
        Some(MemoryModule {
            capacity_bytes: Reading::found(gib * GIB, "t"),
            kind: Reading::found("DDR5".into(), "t"),
            speed_mts: Reading::found(5600, "t"),
            manufacturer: Reading::found("Example".into(), "t"),
            part_number: Reading::missing(NotPresent, "t"),
        })
    }

    fn memory(modules: Vec<Option<MemoryModule>>) -> Facts {
        let slots = modules
            .into_iter()
            .enumerate()
            .map(|(i, module)| MemorySlot {
                locator: Reading::found(format!("A{}", i + 1), "t"),
                module,
            })
            .collect();
        Facts::Memory(MemoryFacts {
            usable_bytes: Reading::found(31 * GIB, "t"),
            soldered_bytes: Reading::missing(MissingReason::NotPresent, "s"),
            slots: Reading::found(slots, "t"),
        })
    }

    #[test]
    fn memory_headline_counts_free_slots() {
        let s = section(&memory(vec![None, module(16), None, module(16)]));
        assert_eq!(s.headline, "32 GB DDR5-5600");
        assert_eq!(s.detail.as_deref(), Some("2 of 4 slots free"));
        assert_eq!(s.completeness, Completeness::Complete);
        assert!(s.gaps.is_empty());
        assert!(s.field("slot-0", "capacity").is_none());
        assert_eq!(
            s.items[2].amount("capacity"),
            Some((16 * GIB) as f64),
            "slot-1 holds a module"
        );
    }

    #[test]
    fn full_memory_does_not_mention_free_slots() {
        let s = section(&memory(vec![module(8), module(8)]));
        assert_eq!(s.detail.as_deref(), Some("2 slots, all in use"));
    }

    #[test]
    fn mixed_memory_does_not_claim_one_speed() {
        let mut other = module(8).unwrap();
        other.speed_mts = Reading::found(4800, "t");
        let s = section(&memory(vec![module(8), Some(other)]));
        assert_eq!(s.headline, "16 GB DDR5");
    }

    #[test]
    fn soldered_memory_shows_only_the_total() {
        let s = section(&Facts::Memory(MemoryFacts {
            usable_bytes: Reading::found(16 * GIB, "t"),
            soldered_bytes: Reading::missing(MissingReason::NotPresent, "s"),
            slots: Reading::missing(NotPresent, "t"),
        }));
        assert!(s.items.iter().all(|i| !i.key.starts_with("slot-")));
        assert_eq!(s.headline, "16 GB usable");
        assert_eq!(s.completeness, Completeness::Complete);
    }

    #[test]
    fn memory_without_slot_access_says_why() {
        let s = section(&Facts::Memory(MemoryFacts {
            usable_bytes: Reading::found(31 * GIB, "t"),
            soldered_bytes: Reading::missing(MissingReason::NotPresent, "s"),
            slots: Reading::missing(AccessDenied, "t"),
        }));
        assert_eq!(s.headline, "31 GB usable");
        assert_eq!(s.completeness, Completeness::Partial);
        assert_eq!(s.gaps, ["Slots and modules need administrator access."]);
    }

    fn board(serial: Reading<String>) -> Facts {
        Facts::Motherboard(BoardFacts {
            vendor: Reading::found("Example".into(), "t"),
            product: Reading::found("B650".into(), "t"),
            bios_version: Reading::found("1.0".into(), "t"),
            bios_date: Reading::found("2026-01-02".into(), "t"),
            board_serial: serial,
            system_serial: Reading::missing(NotPresent, "t"),
        })
    }

    #[test]
    fn not_present_is_not_a_gap() {
        let s = section(&board(Reading::missing(NotPresent, "t")));
        assert_eq!(s.completeness, Completeness::Complete);
        assert!(s.gaps.is_empty());
    }

    #[test]
    fn every_other_missing_reason_is_a_gap() {
        let mut wording = std::collections::HashSet::new();
        for reason in [AccessDenied, TimedOut, NotSupported, Failed] {
            let s = section(&board(Reading::missing(reason, "t")));
            assert_eq!(s.completeness, Completeness::Partial);
            assert_eq!(s.gaps.len(), 1);
            assert!(s.gaps[0].starts_with("Board serial "), "{}", s.gaps[0]);
            wording.insert(s.gaps[0].clone());
        }
        assert_eq!(wording.len(), 4);
        assert!(wording.contains("Board serial needs administrator access."));
    }

    #[test]
    fn fields_missing_for_one_reason_share_a_sentence() {
        let mut facts = BoardFacts::all_missing(AccessDenied, "t");
        facts.product = Reading::found("B650".into(), "t");
        facts.vendor = Reading::found("Example".into(), "t");
        facts.bios_date = Reading::missing(NotPresent, "t");
        let s = section(&Facts::Motherboard(facts));
        assert_eq!(
            s.gaps,
            ["BIOS version, board serial and system serial need administrator access."]
        );
    }

    fn drive() -> Drive {
        Drive {
            name: Reading::found("Example SSD".into(), "t"),
            bus: Reading::found("NVMe".into(), "t"),
            media: Reading::found("SSD".into(), "t"),
            size_bytes: Reading::found(2_000_398_934_016, "t"),
            serial: Reading::found("SN1".into(), "t"),
            volumes: Reading::found(
                vec![Volume {
                    mount: "C:".into(),
                    file_system: Reading::found("NTFS".into(), "t"),
                    total_bytes: Reading::found(2_000_000_000_000, "t"),
                    free_bytes: Reading::found(760_000_000_000, "t"),
                }],
                "t",
            ),
        }
    }

    #[test]
    fn drives_use_the_size_on_the_label_and_own_their_volumes() {
        let mut second = drive();
        second.size_bytes = Reading::found(4_000_787_030_016, "t");
        second.volumes = Reading::found(vec![], "t");
        let s = section(&Facts::Storage(StorageFacts {
            drives: Reading::found(vec![drive(), second], "t"),
        }));
        assert_eq!(s.headline, "6 TB across 2 drives");
        assert_eq!(
            s.field("drive-0", "size").unwrap().value.as_deref(),
            Some("2 TB")
        );
        let volume = s.items.iter().find(|i| i.key == "volume-C:").unwrap();
        assert_eq!(volume.parent.as_deref(), Some("drive-0"));
        assert_eq!(volume.amount("free"), Some(760_000_000_000.0));
        assert_eq!(s.completeness, Completeness::Complete);
    }

    #[test]
    fn a_storage_pool_is_not_counted_as_a_drive() {
        let mut pool = drive();
        pool.size_bytes = Reading::missing(NotPresent, "t");
        let headline = |drives| {
            let drives = Reading::found(drives, "t");
            section(&Facts::Storage(StorageFacts { drives })).headline
        };
        assert_eq!(
            headline(vec![drive(), drive(), pool.clone()]),
            "4 TB across 2 drives"
        );
        assert_eq!(headline(vec![pool]), "1 drive", "no sizes at all");
    }

    #[test]
    fn a_drive_just_under_a_terabyte_keeps_its_own_size() {
        assert_eq!(drive_size(960_197_124_096), "960 GB");
        assert_eq!(drive_size(999_700_000_000), "1 TB");
        assert_eq!(drive_size(1_000_204_886_016), "1 TB");
        assert_eq!(drive_size(960_000_000), "960 MB");
    }

    fn network() -> Facts {
        let up = NetAdapter {
            name: Reading::found("Example 2.5GbE".into(), "t"),
            connected: Reading::found(true, "t"),
            link_bps: Reading::found(2_500_000_000, "t"),
            mac: Reading::found("02:4B:7E:19:C3:5A".into(), "t"),
            addresses: Reading::found(vec!["192.168.4.18".parse().unwrap()], "t"),
        };
        let mut down = up.clone();
        down.name = Reading::found("Example Wi-Fi".into(), "t");
        down.connected = Reading::found(false, "t");
        down.link_bps = Reading::missing(NotPresent, "t");
        Facts::Network(NetworkFacts {
            adapters: Reading::found(vec![down, up], "t"),
        })
    }

    #[test]
    fn network_leads_with_the_connected_adapter() {
        let s = section(&network());
        assert_eq!(s.headline, "Example 2.5GbE");
        assert_eq!(
            s.detail.as_deref(),
            Some("Connected at 2.5 Gb/s, 1 other adapter")
        );
    }

    #[test]
    fn private_fields_are_tagged() {
        let tag = |facts: &Facts, key: &str| {
            section(facts)
                .items
                .iter()
                .flat_map(|i| &i.fields)
                .find(|f| f.key == key)
                .unwrap()
                .sensitivity
        };
        let b = board(Reading::found("X1".into(), "t"));
        assert_eq!(tag(&b, "board_serial"), Some(Sensitivity::Serial));
        assert_eq!(tag(&b, "system_serial"), Some(Sensitivity::Serial));
        let storage = Facts::Storage(StorageFacts {
            drives: Reading::found(vec![drive()], "t"),
        });
        assert_eq!(tag(&storage, "serial"), Some(Sensitivity::Serial));
        assert_eq!(tag(&network(), "mac"), Some(Sensitivity::MacAddress));
        assert_eq!(tag(&network(), "address-0"), Some(Sensitivity::IpAddress));
        let mut os = OsFacts::all_missing(NotPresent, "t");
        os.computer_name = Reading::found("PC".into(), "t");
        assert_eq!(
            tag(&Facts::Os(os), "computer_name"),
            Some(Sensitivity::ComputerName)
        );
    }

    #[test]
    fn same_keys_whatever_the_source() {
        let make = |source: &str| {
            section(&Facts::Cpu(CpuFacts {
                name: Reading::found("Example CPU".into(), source),
                vendor: Reading::found("Example".into(), source),
                cores: Reading::found(8, source),
                threads: Reading::found(16, source),
                base_hz: Reading::missing(NotPresent, source),
                max_hz: Reading::found(5_700_000_000, source),
            }))
        };
        let names = |s: &Section| -> Vec<(String, String)> {
            s.items[0]
                .fields
                .iter()
                .map(|f| (f.key.clone(), f.label.clone()))
                .collect()
        };
        let (windows, linux) = (make("WMI"), make("/proc/cpuinfo"));
        assert_eq!(names(&windows), names(&linux));
        assert_eq!(windows.headline, linux.headline);
        assert_eq!(
            windows.detail.as_deref(),
            Some("8 cores, 16 threads, up to 5.7 GHz")
        );
    }

    #[test]
    fn processor_names_lose_their_marketing_noise() {
        for (raw, clean) in [
            (
                "13th Gen Intel(R) Core(TM) i7-13700K",
                "13th Gen Intel Core i7-13700K",
            ),
            (
                "Intel(R) Core(TM) i7-9700 CPU @ 3.00GHz",
                "Intel Core i7-9700",
            ),
            (
                "AMD Ryzen 9 7950X 16-Core Processor            ",
                "AMD Ryzen 9 7950X",
            ),
        ] {
            let mut cpu = CpuFacts::all_missing(NotPresent, "t");
            cpu.name = Reading::found(raw.into(), "t");
            assert_eq!(section(&Facts::Cpu(cpu)).headline, clean);
        }
    }

    #[test]
    fn every_section_survives_all_missing() {
        for id in SectionId::ALL {
            let s = section(&Facts::all_missing(id, Failed, "t"));
            assert_eq!(s.id, id.as_str());
            assert_eq!(s.completeness, Completeness::Unavailable);
            assert_eq!(s.headline, "Not available");
            assert!(!s.gaps.is_empty(), "{} says why", s.id);
        }
    }

    #[test]
    fn load_keeps_missing_temperature_missing() {
        let mut load = LoadFacts::all_missing(NotPresent, "t");
        load.cpu_percent = Reading::found(14.4, "t");
        load.used_bytes = Reading::found(12 * GIB, "t");
        load.usable_bytes = Reading::found(31 * GIB, "t");
        let fields = load_fields(&load);
        let get = |k: &str| fields.iter().find(|f| f.key == k).unwrap();
        assert_eq!(get("cpu_load").value.as_deref(), Some("14%"));
        assert_eq!(get("memory_used").value.as_deref(), Some("12 GB"));
        assert_eq!(get("cpu_temperature").value, None);
        assert_eq!(get("cpu_temperature").quantity, None);
    }

    #[test]
    fn the_shown_list_matches_the_sections() {
        assert_eq!(
            SECTIONS.map(|(id, _)| id),
            SectionId::ALL.map(SectionId::as_str)
        );
    }

    #[test]
    fn soldered_memory_is_part_of_the_total() {
        let mixed = |soldered| {
            section(&Facts::Memory(MemoryFacts {
                usable_bytes: Reading::found(15 << 30, "s"),
                soldered_bytes: soldered,
                slots: Reading::found(
                    vec![MemorySlot {
                        locator: Reading::found("A1".into(), "s"),
                        module: Some(MemoryModule {
                            capacity_bytes: Reading::found(8 << 30, "s"),
                            ..MemoryModule::all_missing(MissingReason::NotPresent, "s")
                        }),
                    }],
                    "s",
                ),
            }))
        };
        let s = mixed(Reading::found(8 << 30, "s"));
        assert_eq!(s.headline, "16 GB");
        assert_eq!(s.detail.as_deref(), Some("8 GB soldered, 1 slot, in use"));
        let s = mixed(Reading::failed("s", "size not given"));
        assert_eq!(
            s.headline, "15 GB usable",
            "never a total with a part left out"
        );
    }
}
