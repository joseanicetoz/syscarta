//! Linux: procfs, sysfs and the firmware table, as a normal user.

use super::common::{os_facts, probe, volumes, SYSINFO};
use super::parse::sysfs::{self, read};
use super::parse::{linux as parse, smbios};
use crate::facts::*;
use crate::scan::{Probe, ProbeContext};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub const BACKEND: &str = "Linux procfs, sysfs and sysinfo";
const DMI: &str = "DMI sysfs";
const NET: &str = "net sysfs";
const SYS: &str = "/sys";

pub fn probes() -> Vec<Box<dyn Probe>> {
    vec![
        probe(SectionId::Cpu, cpu),
        probe(SectionId::Memory, memory),
        probe(SectionId::Graphics, graphics),
        probe(SectionId::Storage, storage),
        probe(SectionId::Motherboard, motherboard),
        probe(SectionId::Network, network),
        probe(SectionId::Devices, devices),
        probe(SectionId::Os, |_| Facts::Os(os_facts())),
    ]
}

fn unread<T>(error: &std::io::Error, source: &str) -> Reading<T> {
    Reading::missing(parse::io_reason(error.kind()), source)
}

fn cpu(_: &ProbeContext) -> Facts {
    const SOURCE: &str = "/proc/cpuinfo";
    Facts::Cpu(match fs::read_to_string(SOURCE) {
        Ok(text) => {
            let (base_hz, max_hz) = sysfs::clocks(Path::new(SYS));
            CpuFacts {
                base_hz,
                max_hz,
                ..parse::cpuinfo(&text, SOURCE)
            }
        }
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

/// A list of product names that most systems install. Empty without one.
fn product_names(file: &str) -> String {
    ["/usr/share/hwdata", "/usr/share/misc"]
        .iter()
        .find_map(|dir| fs::read(Path::new(dir).join(file)).ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

fn graphics(_: &ProbeContext) -> Facts {
    let names = product_names("pci.ids");
    Facts::Graphics(sysfs::graphics(Path::new(SYS), &names))
}

fn storage(_: &ProbeContext) -> Facts {
    let mounted = volumes()
        .into_iter()
        .map(|(device, _, volume)| sysfs::Mounted {
            device: kernel_name(&device, &volume.mount),
            volume,
        })
        .collect();
    let udev = |device: &str| fs::read_to_string(format!("/run/udev/data/b{device}")).ok();
    Facts::Storage(sysfs::drives(Path::new(SYS), mounted, &udev))
}

/// `/dev/mapper/home` is a link to `/dev/dm-0`, which the kernel calls `dm-0`.
/// `/dev/root` does not exist, so the mounted folder is asked instead.
fn kernel_name(device: &str, mount: &str) -> String {
    let last = |path: PathBuf| Some(path.file_name()?.to_string_lossy().into_owned());
    let linked = || fs::canonicalize(device).ok().and_then(last);
    let asked = || {
        let id = fs::metadata(mount).ok()?.dev();
        let major = (id >> 8) & 0xfff | (id >> 32) & !0xfff;
        let minor = id & 0xff | (id >> 12) & !0xff & 0xffff_ffff;
        last(fs::canonicalize(format!("{SYS}/dev/block/{major}:{minor}")).ok()?)
    };
    linked().or_else(asked).unwrap_or_else(|| device.into())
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
        usb: sysfs::usb(Path::new(SYS), &product_names("usb.ids")),
    })
}
