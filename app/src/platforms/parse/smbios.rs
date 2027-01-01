//! Reads the firmware's own description of the computer (SMBIOS). A pure
//! parser over bytes, shared by every system that can supply the table.

use crate::facts::*;

pub struct Smbios {
    pub board: BoardFacts,
    pub slots: Reading<Vec<MemorySlot>>,
    pub soldered: Reading<u64>,
}

struct Structure<'a> {
    kind: u8,
    handle: u16,
    /// The formatted part, header included, so offsets match the standard.
    data: &'a [u8],
    strings: Vec<String>,
}

impl Structure<'_> {
    fn u8(&self, at: usize) -> Option<u8> {
        self.data.get(at).copied()
    }

    fn u16(&self, at: usize) -> Option<u16> {
        let b = self.data.get(at..at + 2)?;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let b = self.data.get(at..at + 4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// The string whose number is stored at `at`, unless it is filler text.
    fn text(&self, at: usize) -> Option<String> {
        let index = usize::from(self.u8(at)?).checked_sub(1)?;
        meaningful(self.strings.get(index)?)
    }
}

/// Drops the filler that makers leave behind instead of a real value.
pub fn meaningful(raw: &str) -> Option<String> {
    const FILLER: [&str; 16] = [
        "to be filled by o.e.m.",
        "to be filled by oem",
        "default string",
        "not specified",
        "not applicable",
        "not available",
        "system serial number",
        "system product name",
        "system manufacturer",
        "base board serial number",
        "unknown",
        "undefined",
        "none",
        "n/a",
        "o.e.m.",
        "no dimm",
    ];
    let text = raw.trim();
    let filler = text.chars().all(|c| matches!(c, '0' | '.' | '-' | ' '))
        || FILLER.contains(&text.to_ascii_lowercase().as_str());
    (!filler).then(|| text.to_string())
}

/// Splits the table, stopping quietly where it is cut short or malformed.
fn structures(mut table: &[u8]) -> Vec<Structure<'_>> {
    let mut found = Vec::new();
    while table.len() >= 4 {
        let length = usize::from(table[1]);
        if length < 4 || length > table.len() {
            break;
        }
        let (data, mut rest) = table.split_at(length);
        let mut strings = Vec::new();
        if rest.first() == Some(&0) {
            rest = rest.get(2..).unwrap_or_default();
        } else {
            while let Some(end) = rest.iter().position(|b| *b == 0) {
                let raw = &rest[..end];
                rest = &rest[end + 1..];
                if raw.is_empty() {
                    break;
                }
                strings.push(String::from_utf8_lossy(raw).into_owned());
            }
        }
        let kind = data[0];
        found.push(Structure {
            kind,
            handle: u16::from_le_bytes([data[2], data[3]]),
            data,
            strings,
        });
        if kind == 127 {
            break;
        }
        table = rest;
    }
    found
}

pub fn parse(table: &[u8], source: &str) -> Smbios {
    let all = structures(table);
    let text = |kind: u8, at: usize| {
        let value = all
            .iter()
            .filter(|s| s.kind == kind)
            .find_map(|s| s.text(at));
        Reading::from_option(value, source)
    };
    let mut bios_date: Reading<String> = text(0, 0x08);
    if let Reading::Found { value, .. } = &mut bios_date {
        if let Some(iso) = iso_date(value) {
            *value = iso;
        }
    }
    Smbios {
        board: BoardFacts {
            vendor: text(2, 0x04),
            product: text(2, 0x05),
            bios_version: text(0, 0x05),
            bios_date,
            board_serial: text(2, 0x07),
            system_serial: text(1, 0x07),
        },
        slots: slots(&all, source),
        soldered: soldered_bytes(&all, source),
    }
}

/// The standard stores dates as month/day/year.
pub fn iso_date(raw: &str) -> Option<String> {
    let parts: Vec<u32> = raw
        .split('/')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    match parts[..] {
        [m @ 1..=12, d @ 1..=31, y] if y >= 1980 => Some(format!("{y}-{m:02}-{d:02}")),
        _ => None,
    }
}

fn memory_devices<'a, 'b>(all: &'a [Structure<'b>]) -> Vec<&'a Structure<'b>> {
    // Arrays that hold something other than main memory, such as flash.
    let other: Vec<u16> = all
        .iter()
        .filter(|s| s.kind == 16 && s.u8(0x05).is_some_and(|purpose| purpose != 0x03))
        .map(|s| s.handle)
        .collect();
    all.iter()
        .filter(|s| s.kind == 17 && s.u16(0x04).is_none_or(|array| !other.contains(&array)))
        .collect()
}

fn soldered_bytes(all: &[Structure], source: &str) -> Reading<u64> {
    let mut fixed = memory_devices(all);
    fixed.retain(|s| soldered(s) && s.u16(0x0C) != Some(0));
    if fixed.is_empty() {
        return Reading::missing(MissingReason::NotPresent, source);
    }
    match fixed.into_iter().map(capacity).sum() {
        Some(total) => Reading::found(total, source),
        None => Reading::failed(source, "The size of soldered memory is not given"),
    }
}

fn slots(all: &[Structure], source: &str) -> Reading<Vec<MemorySlot>> {
    let devices = memory_devices(all);
    if devices.is_empty() {
        return Reading::failed(source, "The firmware lists no memory devices");
    }
    // Without its size field, an entry does not say whether the slot is filled.
    if devices.iter().any(|s| s.u16(0x0C).is_none()) {
        return Reading::failed(source, "The firmware's list of memory is cut short");
    }
    let socketed: Vec<MemorySlot> = devices
        .into_iter()
        .filter(|s| !soldered(s))
        .map(|s| slot(s, source))
        .collect();
    Reading::from_option((!socketed.is_empty()).then_some(socketed), source)
}

/// Chip, row of chips, or die: fixed to the board, so not a slot.
fn soldered(s: &Structure) -> bool {
    matches!(s.u8(0x0E), Some(0x05 | 0x0B | 0x10))
}

fn slot(s: &Structure, source: &str) -> MemorySlot {
    MemorySlot {
        locator: Reading::from_option(s.text(0x10), source),
        module: (s.u16(0x0C) != Some(0)).then(|| MemoryModule {
            capacity_bytes: Reading::from_option(capacity(s), source),
            kind: Reading::from_option(s.u8(0x12).and_then(kind).map(String::from), source),
            speed_mts: Reading::from_option(
                speed(s, 0x20, 0x58).or_else(|| speed(s, 0x15, 0x54)),
                source,
            ),
            manufacturer: Reading::from_option(s.text(0x17), source),
            part_number: Reading::from_option(s.text(0x1A), source),
        }),
    }
}

fn capacity(s: &Structure) -> Option<u64> {
    match s.u16(0x0C)? {
        0xFFFF => None,
        0x7FFF => Some(u64::from(s.u32(0x1C)? & 0x7FFF_FFFF) << 20),
        kb if kb & 0x8000 != 0 => Some(u64::from(kb & 0x7FFF) << 10),
        mb => Some(u64::from(mb) << 20),
    }
}

fn speed(s: &Structure, at: usize, extended: usize) -> Option<u32> {
    match s.u16(at)? {
        0 => None,
        0xFFFF => s.u32(extended).filter(|v| *v != 0),
        v => Some(u32::from(v)),
    }
}

fn kind(code: u8) -> Option<&'static str> {
    Some(match code {
        0x12 => "DDR",
        0x13 => "DDR2",
        0x18 => "DDR3",
        0x1A => "DDR4",
        0x1B => "LPDDR",
        0x1C => "LPDDR2",
        0x1D => "LPDDR3",
        0x1E => "LPDDR4",
        0x20 | 0x21 => "HBM",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::MissingReason::*;

    /// Appends one structure: header, body from offset 4, then its strings.
    fn push(table: &mut Vec<u8>, kind: u8, handle: u16, body: &[u8], strings: &[&str]) {
        table.extend([kind, body.len() as u8 + 4]);
        table.extend(handle.to_le_bytes());
        table.extend(body);
        for s in strings {
            table.extend(s.as_bytes());
            table.push(0);
        }
        if strings.is_empty() {
            table.push(0);
        }
        table.push(0);
    }

    struct Device {
        array: u16,
        size: u16,
        extended_mb: u32,
        form: u8,
    }

    impl Default for Device {
        fn default() -> Self {
            Self {
                array: 0x1000,
                size: 16384,
                extended_mb: 0,
                form: 0x09,
            }
        }
    }

    fn push_device(table: &mut Vec<u8>, d: &Device, strings: &[&str]) {
        let mut b = vec![0u8; 0x22 - 4];
        let mut put =
            |at: usize, bytes: &[u8]| b[at - 4..at - 4 + bytes.len()].copy_from_slice(bytes);
        put(0x04, &d.array.to_le_bytes());
        put(0x0C, &d.size.to_le_bytes());
        put(0x0E, &[d.form]);
        put(0x10, &[1]);
        put(0x12, &[0x22]); // DDR5
        put(0x15, &6000u16.to_le_bytes());
        put(0x17, &[2]);
        put(0x1A, &[3]);
        put(0x1C, &d.extended_mb.to_le_bytes());
        put(0x20, &5600u16.to_le_bytes());
        push(table, 17, 0x1100, &b, strings);
    }

    fn push_array(table: &mut Vec<u8>, handle: u16, purpose: u8) {
        push(
            table,
            16,
            handle,
            &[0x03, purpose, 3, 0, 0, 0, 0, 0, 0, 2, 0],
            &[],
        );
    }

    fn sample() -> Vec<u8> {
        let mut t = Vec::new();
        push(
            &mut t,
            0,
            0,
            &[1, 2, 0, 0, 3, 0],
            &["AMI", "1.J0", "08/14/2026"],
        );
        push(
            &mut t,
            1,
            1,
            &[1, 2, 3, 4],
            &["Maker", "Model", "1", "To Be Filled By O.E.M."],
        );
        push(
            &mut t,
            2,
            2,
            &[1, 2, 3, 4],
            &["Example Boards", "B650", "1.0", "SN-42"],
        );
        push_array(&mut t, 0x1000, 3);
        push_device(&mut t, &Device::default(), &["DIMM A1", "Example", "EX-16"]);
        let empty = Device {
            size: 0,
            ..Default::default()
        };
        push_device(
            &mut t,
            &empty,
            &["DIMM A2", "Not Specified", "Not Specified"],
        );
        push(&mut t, 127, 0xFFFF, &[], &[]);
        t
    }

    fn value(r: &Reading<String>) -> Option<&str> {
        r.value().map(String::as_str)
    }

    fn reason<T>(r: &Reading<T>) -> Option<MissingReason> {
        r.reason()
    }

    #[test]
    fn reads_filled_and_empty_slots() {
        let s = parse(&sample(), "SMBIOS");
        let slots = s.slots.value().unwrap();
        assert_eq!(slots.len(), 2);
        let m = slots[0].module.as_ref().unwrap();
        assert_eq!(m.capacity_bytes.value(), Some(&(16 << 30)));
        assert_eq!(value(&m.kind), Some("DDR5"));
        assert_eq!(m.speed_mts.value(), Some(&5600), "configured, not rated");
        assert_eq!(value(&m.part_number), Some("EX-16"));
        assert_eq!(value(&slots[1].locator), Some("DIMM A2"));
        assert!(slots[1].module.is_none());
    }

    #[test]
    fn reads_board_and_bios() {
        let b = parse(&sample(), "SMBIOS").board;
        assert_eq!(value(&b.vendor), Some("Example Boards"));
        assert_eq!(value(&b.product), Some("B650"));
        assert_eq!(value(&b.board_serial), Some("SN-42"));
        assert_eq!(value(&b.bios_version), Some("1.J0"));
        assert_eq!(value(&b.bios_date), Some("2026-08-14"));
    }

    #[test]
    fn reads_large_modules() {
        let mut t = Vec::new();
        let d = Device {
            size: 0x7FFF,
            extended_mb: 65536,
            ..Default::default()
        };
        push_device(&mut t, &d, &["A1", "Example", "EX"]);
        let s = parse(&t, "SMBIOS");
        let m = s.slots.value().unwrap()[0].module.clone().unwrap();
        assert_eq!(m.capacity_bytes.value(), Some(&(64 << 30)));
    }

    #[test]
    fn soldered_modules_are_not_slots() {
        let mut t = Vec::new();
        let d = Device {
            form: 0x0B,
            ..Default::default()
        };
        push_device(&mut t, &d, &["Onboard", "Example", "EX"]);
        assert_eq!(reason(&parse(&t, "SMBIOS").slots), Some(NotPresent));
    }

    #[test]
    fn flash_and_cache_arrays_are_not_memory() {
        let mut t = Vec::new();
        push_array(&mut t, 0x1000, 3);
        push_array(&mut t, 0x2000, 5); // flash
        push_device(&mut t, &Device::default(), &["A1", "Example", "EX"]);
        let flash = Device {
            array: 0x2000,
            ..Default::default()
        };
        push_device(&mut t, &flash, &["SPI", "Example", "EX"]);
        assert_eq!(parse(&t, "SMBIOS").slots.value().unwrap().len(), 1);
    }

    #[test]
    fn a_cut_short_memory_entry_is_not_called_in_use() {
        let mut t = Vec::new();
        push_device(&mut t, &Device::default(), &["A1", "Example", "EX"]);
        push(&mut t, 17, 0x1101, &[0x00, 0x10, 0, 0], &[]);
        assert_eq!(reason(&parse(&t, "SMBIOS").slots), Some(Failed));
    }

    #[test]
    fn a_module_of_unknown_size_still_fills_its_slot() {
        let mut t = Vec::new();
        let d = Device {
            size: 0xFFFF,
            ..Default::default()
        };
        push_device(&mut t, &d, &["A1", "Example", "EX"]);
        let s = parse(&t, "SMBIOS");
        let m = s.slots.value().unwrap()[0].module.clone().unwrap();
        assert_eq!(m.capacity_bytes.value(), None);
    }

    #[test]
    fn placeholder_text_is_missing() {
        assert_eq!(
            reason(&parse(&sample(), "S").board.system_serial),
            Some(NotPresent)
        );
        for text in [
            "Default string",
            "Not Specified",
            "   ",
            "System Serial Number",
            "0000000",
            "None",
        ] {
            let mut t = Vec::new();
            push(&mut t, 2, 2, &[1, 1, 1, 1], &[text]);
            assert_eq!(
                reason(&parse(&t, "S").board.product),
                Some(NotPresent),
                "{text:?}"
            );
        }
    }

    #[test]
    fn no_memory_entries_is_not_a_claim_of_no_slots() {
        let s = parse(&[], "SMBIOS").slots;
        assert_ne!(reason(&s), Some(NotPresent));
        assert!(s.value().is_none());
    }

    #[test]
    fn truncated_table_does_not_panic() {
        let full = sample();
        for end in 0..full.len() {
            parse(&full[..end], "SMBIOS");
        }
        let mut zero_length = vec![17, 0, 0, 0];
        zero_length.extend(&full);
        parse(&zero_length, "SMBIOS");
    }

    #[test]
    fn soldered_memory_beside_a_socket_is_counted() {
        let mut t = Vec::new();
        push_array(&mut t, 0x1000, 3);
        let soldered = Device {
            form: 0x0B,
            ..Default::default()
        };
        push_device(&mut t, &soldered, &["Onboard", "Example", "EX"]);
        push_device(&mut t, &Device::default(), &["A1", "Example", "EX"]);
        let found = parse(&t, "SMBIOS");
        assert_eq!(found.slots.value().unwrap().len(), 1);
        let module = found.slots.value().unwrap()[0].module.clone().unwrap();
        assert_eq!(found.soldered.value(), module.capacity_bytes.value());
        assert_eq!(reason(&parse(&sample(), "S").soldered), Some(NotPresent));
    }
}
