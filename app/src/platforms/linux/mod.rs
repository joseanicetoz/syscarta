//! Linux: procfs, sysfs and the firmware table, as a normal user.

use super::common::{os_facts, probe, storage_facts, SYSINFO};
use super::parse::{linux as parse, smbios};
use crate::facts::*;
use crate::scan::{Probe, ProbeContext};
use std::fs;
use std::path::Path;

pub const BACKEND: &str = "Linux procfs, sysfs and sysinfo";
const DMI: &str = "DMI sysfs";
const NET: &str = "net sysfs";
const DRM: &str = "DRM sysfs";

pub fn probes() -> Vec<Box<dyn Probe>> {
    vec![
        probe(SectionId::Cpu, cpu),
        probe(SectionId::Memory, memory),
        probe(SectionId::Graphics, graphics),
        probe(SectionId::Storage, |_| Facts::Storage(storage_facts())),
        probe(SectionId::Motherboard, motherboard),
        probe(SectionId::Network, network),
        probe(SectionId::Devices, devices),
        probe(SectionId::Os, |_| Facts::Os(os_facts())),
    ]
}

fn read(path: &Path, source: &str) -> Reading<String> {
    match fs::read_to_string(path) {
        Ok(text) => Reading::from_option(
            Some(text.trim().to_string()).filter(|t| !t.is_empty()),
            source,
        ),
        Err(e) => unread(&e, source),
    }
}

fn unread<T>(error: &std::io::Error, source: &str) -> Reading<T> {
    Reading::missing(parse::io_reason(error.kind()), source)
}

fn cpu(_: &ProbeContext) -> Facts {
    const SOURCE: &str = "/proc/cpuinfo";
    Facts::Cpu(match fs::read_to_string(SOURCE) {
        Ok(text) => parse::cpuinfo(&text, SOURCE),
        Err(e) => CpuFacts::all_missing(parse::io_reason(e.kind()), SOURCE),
    })
}

fn memory(_: &ProbeContext) -> Facts {
    const INFO: &str = "/proc/meminfo";
    const TABLE: &str = "/sys/firmware/dmi/tables/DMI";
    let (slots, soldered_bytes) = match fs::read(TABLE) {
        Ok(table) => {
            let found = smbios::parse(&table, "SMBIOS");
            (found.slots, found.soldered)
        }
        Err(e) => (unread(&e, "SMBIOS"), unread(&e, "SMBIOS")),
    };
    Facts::Memory(MemoryFacts {
        usable_bytes: match fs::read_to_string(INFO) {
            Ok(text) => parse::meminfo(&text, INFO),
            Err(e) => unread(&e, INFO),
        },
        soldered_bytes,
        slots,
    })
}

fn graphics(_: &ProbeContext) -> Facts {
    let mut adapters = Vec::new();
    let entries = match fs::read_dir("/sys/class/drm") {
        Ok(entries) => entries,
        Err(e) => return Facts::all_missing(SectionId::Graphics, parse::io_reason(e.kind()), DRM),
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let device = entry.path().join("device");
        if !name.starts_with("card") || name.contains('-') || !device.exists() {
            continue;
        }
        let id = |file: &str| {
            let text = read(&device.join(file), DRM);
            text.value().map(|v| v.trim_start_matches("0x").to_string())
        };
        let pci = id("vendor").zip(id("device"));
        let driver = fs::read_link(device.join("driver")).ok();
        adapters.push(Adapter {
            name: Reading::from_option(pci.map(|(v, d)| format!("PCI device {v}:{d}")), DRM),
            vram_bytes: Reading::missing(MissingReason::NotSupported, DRM),
            driver: Reading::from_option(
                driver.and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned())),
                DRM,
            ),
        });
    }
    Facts::Graphics(GraphicsFacts {
        adapters: Reading::found(adapters, DRM),
        displays: Reading::missing(MissingReason::NotSupported, DRM),
    })
}

fn motherboard(_: &ProbeContext) -> Facts {
    let dmi = |file: &str| match read(&Path::new("/sys/class/dmi/id").join(file), DMI) {
        Reading::Found { value, .. } => Reading::from_option(smbios::meaningful(&value), DMI),
        missing => missing,
    };
    let bios_date = match dmi("bios_date") {
        Reading::Found { value, .. } => {
            Reading::found(smbios::iso_date(&value).unwrap_or(value), DMI)
        }
        missing => missing,
    };
    Facts::Motherboard(BoardFacts {
        vendor: dmi("board_vendor"),
        product: dmi("board_name"),
        bios_version: dmi("bios_version"),
        bios_date,
        board_serial: dmi("board_serial"),
        system_serial: dmi("product_serial"),
    })
}

fn network(_: &ProbeContext) -> Facts {
    let entries = match fs::read_dir("/sys/class/net") {
        Ok(entries) => entries,
        Err(e) => return Facts::all_missing(SectionId::Network, parse::io_reason(e.kind()), NET),
    };
    let addresses = sysinfo::Networks::new_with_refreshed_list();
    let mut adapters = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        // Bridges, tunnels and loopback have no device behind them.
        if !path.join("device").exists() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let connected = match read(&path.join("operstate"), NET) {
            Reading::Found { value, .. } => Reading::from_option(parse::link_state(&value), NET),
            Reading::Missing { reason, .. } => Reading::missing(reason, NET),
        };
        // The file refuses to be read while the link is down.
        let speed = read(&path.join("speed"), NET);
        let speed = speed.value().and_then(|v| v.parse::<u64>().ok());
        adapters.push(NetAdapter {
            addresses: Reading::from_option(
                addresses
                    .get(&name)
                    .map(|n| n.ip_networks().iter().map(|ip| ip.addr).collect()),
                SYSINFO,
            ),
            name: Reading::found(name, NET),
            connected,
            link_bps: Reading::from_option(speed.filter(|v| *v > 0).map(|v| v * 1_000_000), NET),
            mac: read(&path.join("address"), NET),
        });
    }
    Facts::Network(NetworkFacts {
        adapters: Reading::found(adapters, NET),
    })
}

fn devices(_: &ProbeContext) -> Facts {
    const CARDS: &str = "/proc/asound/cards";
    Facts::Devices(DeviceFacts {
        audio: match fs::read_to_string(CARDS) {
            Ok(text) => Reading::found(parse::sound_cards(&text), CARDS),
            Err(e) => unread(&e, CARDS),
        },
        usb: Reading::missing(MissingReason::NotSupported, "USB sysfs"),
    })
}
