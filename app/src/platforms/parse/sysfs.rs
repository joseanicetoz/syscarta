//! Hardware described by files under `/sys`. The folder is passed in, so the
//! tests use an invented one and run on every system.

use super::linux::io_reason;
use crate::facts::*;
use std::fs;
use std::path::{Path, PathBuf};

const CPUFREQ: &str = "cpufreq sysfs";
const DRM: &str = "DRM sysfs";
const EDID: &str = "EDID preferred mode";
const BLOCK: &str = "block sysfs";
const USB: &str = "USB sysfs";

/// A file's text without the padding around it. Empty counts as not there.
pub fn read(path: &Path, source: &str) -> Reading<String> {
    match fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
            Reading::from_option(Some(text.to_string()).filter(|t| !t.is_empty()), source)
        }
        Err(e) => Reading::missing(io_reason(e.kind()), source),
    }
}

fn text(path: impl AsRef<Path>) -> Option<String> {
    read(path.as_ref(), "").value().cloned()
}

fn number(path: impl AsRef<Path>) -> Option<u64> {
    text(path)?.parse().ok()
}

/// The names in a folder, in a steady order.
fn names(dir: &Path) -> std::io::Result<Vec<String>> {
    let mut found: Vec<String> = fs::read_dir(dir)?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    Ok(found)
}

/// Base and maximum clock of the fastest core, since cores can differ.
pub fn clocks(sys: &Path) -> (Reading<u64>, Reading<u64>) {
    let dir = sys.join("devices/system/cpu");
    let cores: Vec<PathBuf> = names(&dir)
        .unwrap_or_default()
        .iter()
        .filter(|n| {
            let digits = n.strip_prefix("cpu").unwrap_or_default();
            !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
        })
        .map(|n| dir.join(n).join("cpufreq"))
        .collect();
    let fastest = |file: &str| {
        let khz = cores.iter().filter_map(|c| number(c.join(file))).max();
        Reading::from_option(khz.filter(|v| *v > 0).map(|v| v * 1000), CPUFREQ)
    };
    let mut max = fastest("cpuinfo_max_freq");
    // This driver can leave boost out of its maximum.
    let may_leave_out_boost = cores
        .iter()
        .any(|c| text(c.join("scaling_driver")).as_deref() == Some("acpi-cpufreq"));
    if let Reading::Found { approximate, .. } = &mut max {
        *approximate = may_leave_out_boost;
    }
    (fastest("base_frequency"), max)
}

/// Looks up a product in `pci.ids` or `usb.ids`. Ids are four lowercase digits.
fn product_name(ids: &str, vendor: &str, product: &str) -> Option<String> {
    let entry = |line: &str, id: &str| Some(line.strip_prefix(id)?.strip_prefix("  ")?.to_string());
    let mut lines = ids.lines();
    let maker = lines.find_map(|l| entry(l, vendor))?;
    let name = lines
        .take_while(|l| l.starts_with(['\t', '#']))
        .find_map(|l| entry(l.strip_prefix('\t')?, product))?;
    // "Chip name [Product name]": people know the second.
    let bracket = |s: &str| {
        let (_, inside) = s.strip_suffix(']')?.rsplit_once('[')?;
        Some(inside.to_string())
    };
    let name = bracket(&name).unwrap_or(name);
    let maker = match bracket(&maker) {
        Some(short) => short.split('/').next().unwrap_or_default().to_string(),
        None => [
            " Corporation",
            " Corp.",
            ", Inc.",
            " Inc.",
            ", Ltd.",
            " Ltd.",
        ]
        .iter()
        .find_map(|end| maker.strip_suffix(end))
        .unwrap_or(&maker)
        .to_string(),
    };
    Some(if name.starts_with(&maker) {
        name
    } else {
        format!("{maker} {name}")
    })
}

pub fn graphics(sys: &Path, pci_ids: &str) -> GraphicsFacts {
    let dir = sys.join("class/drm");
    let names = match names(&dir) {
        Ok(names) => names,
        Err(e) => return GraphicsFacts::all_missing(io_reason(e.kind()), DRM),
    };
    let (outputs, cards): (Vec<_>, Vec<_>) = names
        .iter()
        .filter(|n| n.starts_with("card"))
        .partition(|n| n.contains('-'));
    GraphicsFacts {
        adapters: Reading::found(
            cards
                .iter()
                .map(|n| dir.join(n).join("device"))
                .filter(|d| d.exists())
                .map(|d| adapter(&d, pci_ids))
                .collect(),
            DRM,
        ),
        displays: Reading::found(
            outputs
                .iter()
                .map(|n| (n, dir.join(n)))
                .filter(|(_, d)| text(d.join("status")).as_deref() == Some("connected"))
                .map(|(n, d)| display(n, &fs::read(d.join("edid")).unwrap_or_default()))
                .collect(),
            DRM,
        ),
    }
}

fn adapter(device: &Path, pci_ids: &str) -> Adapter {
    let about = text(device.join("uevent")).unwrap_or_default();
    let about = |key: &str| {
        let mut pairs = about.lines().filter_map(|l| l.split_once('='));
        pairs.find(|(k, _)| *k == key).map(|(_, v)| v.to_string())
    };
    let id = about("PCI_ID").map(|id| id.to_lowercase());
    let id = id.as_deref().and_then(|id| id.split_once(':'));
    // Intel's own graphics sit on the first bus and use the computer's memory.
    let shares_memory = id.is_some_and(|(vendor, _)| vendor == "8086")
        && about("PCI_SLOT_NAME").is_some_and(|slot| slot.starts_with("0000:00:"));
    Adapter {
        name: Reading::from_option(
            id.map(|(vendor, product)| {
                product_name(pci_ids, vendor, product)
                    .unwrap_or_else(|| format!("PCI device {vendor}:{product}"))
            }),
            DRM,
        ),
        vram_bytes: match number(device.join("mem_info_vram_total")).filter(|v| *v > 0) {
            Some(bytes) => Reading::found(bytes, DRM),
            None if shares_memory => Reading::missing(MissingReason::NotPresent, DRM),
            None => Reading::missing(MissingReason::NotSupported, DRM),
        },
        driver: Reading::from_option(about("DRIVER"), DRM),
    }
}

fn display(output: &str, edid: &[u8]) -> Display {
    let built_in = ["-eDP-", "-LVDS-", "-DSI-"]
        .iter()
        .any(|kind| output.contains(kind));
    let name = edid_name(edid).or_else(|| built_in.then(|| "Built-in display".into()));
    let mode = edid_mode(edid);
    // What the display asks for. The setting in use may be different.
    fn preferred<T>(value: Option<T>) -> Reading<T> {
        let mut reading = Reading::from_option(value, EDID);
        if let Reading::Found { approximate, .. } = &mut reading {
            *approximate = true;
        }
        reading
    }
    Display {
        name: Reading::from_option(name, "EDID"),
        resolution: preferred(mode.map(|(size, _)| size)),
        refresh_hz: preferred(mode.map(|(_, hertz)| hertz)),
    }
}

/// The four descriptions in a display's own data block.
fn edid_blocks(edid: &[u8]) -> impl Iterator<Item = &[u8; 18]> {
    let valid = edid.len() >= 128 && edid.starts_with(&[0, 255, 255, 255, 255, 255, 255, 0]);
    let blocks = if valid { &edid[54..126] } else { &[] };
    blocks.as_chunks().0.iter()
}

fn edid_name(edid: &[u8]) -> Option<String> {
    let block = edid_blocks(edid).find(|b| b[..4] == [0, 0, 0, 0xFC])?;
    let name = String::from_utf8_lossy(&block[5..]);
    let name = name.split('\n').next()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Resolution and refresh rate that the display asks for.
fn edid_mode(edid: &[u8]) -> Option<((u32, u32), u32)> {
    let b = edid_blocks(edid).next()?;
    let clock = u64::from(u16::from_le_bytes([b[0], b[1]])) * 10_000;
    let low_and_high = |low: u8, high: u8| u32::from(low) | u32::from(high) << 8;
    let width = low_and_high(b[2], b[4] >> 4);
    let width_blank = low_and_high(b[3], b[4] & 15);
    let height = low_and_high(b[5], b[7] >> 4);
    let height_blank = low_and_high(b[6], b[7] & 15);
    let pixels = u64::from(width + width_blank) * u64::from(height + height_blank);
    if clock == 0 || width == 0 || height == 0 {
        return None;
    }
    let hertz = ((clock + pixels / 2) / pixels) as u32;
    // Interlaced: each pass draws half the lines.
    let lines = if b[17] & 0x80 != 0 { 2 } else { 1 };
    (hertz > 0).then_some(((width, height * lines), hertz))
}

/// A volume and the kernel's name for the device it is on, such as `sda1`.
pub struct Mounted {
    pub device: String,
    pub volume: Volume,
}

/// `udev` gives what the system noted about a device number such as `8:0`.
pub fn drives(
    sys: &Path,
    mounted: Vec<Mounted>,
    udev: &dyn Fn(&str) -> Option<String>,
) -> StorageFacts {
    let block = sys.join("block");
    let all = match names(&block) {
        Ok(names) => names,
        Err(e) => return StorageFacts::all_missing(io_reason(e.kind()), BLOCK),
    };
    let mut found: Vec<(String, Drive)> = all
        .iter()
        .filter(|name| is_drive(&block.join(name), name))
        .map(|name| (name.clone(), drive(&block.join(name), name, udev)))
        .collect();
    let real = found.len();
    // One device can be mounted in several places, such as `/` and `/home` on
    // Btrfs. Its space is listed once, or it would be counted again for each.
    let mut once: Vec<Mounted> = Vec::new();
    for m in mounted {
        // Names that are not block devices, such as `overlay`, can repeat.
        let real_device = !disks_under(&block, &all, &m.device, 0).is_empty();
        match once.iter_mut().find(|o| o.device == m.device) {
            Some(same) if real_device => {
                same.volume.mount += ", ";
                same.volume.mount += &m.volume.mount;
            }
            _ => once.push(m),
        }
    }
    for Mounted { device, volume } in once {
        let mut under = disks_under(&block, &all, &device, 0);
        under.sort();
        under.dedup();
        let own = match under.as_slice() {
            [one] => found[..real].iter().position(|(name, _)| name == one),
            _ => None,
        };
        // Without one drive to belong to, it is listed apart and with no size,
        // since its space is already counted by the drives.
        let own = own
            .or_else(|| (real..found.len()).find(|i| found[*i].0 == device))
            .unwrap_or_else(|| {
                let name = text(block.join(&device).join("dm/name")).unwrap_or(device.clone());
                let apart = Drive {
                    name: Reading::found(name, BLOCK),
                    volumes: Reading::found(Vec::new(), BLOCK),
                    ..Drive::all_missing(MissingReason::NotPresent, BLOCK)
                };
                found.push((device, apart));
                found.len() - 1
            });
        if let Reading::Found { value, .. } = &mut found[own].1.volumes {
            value.push(volume);
        }
    }
    StorageFacts {
        drives: Reading::found(found.into_iter().map(|(_, d)| d).collect(), BLOCK),
    }
}

fn is_drive(dir: &Path, name: &str) -> bool {
    const NOT_HARDWARE: [&str; 9] = ["loop", "ram", "zram", "dm-", "md", "sr", "fd", "nbd", "zd"];
    !NOT_HARDWARE.iter().any(|p| name.starts_with(p))
        // Small areas of an eMMC chip that is listed itself.
        && !(name.starts_with("mmcblk") && (name.contains("boot") || name.contains("rpmb")))
        && number(dir.join("hidden")) != Some(1)
        // A card reader with no card has no size.
        && number(dir.join("size")).is_some_and(|s| s > 0)
}

/// The kernel's name for a mounted device. A name it does not list, such as
/// `root` on cloud machines, is looked up by the device numbers instead.
pub fn kernel_name(sys: &Path, name: &str, numbers: &[u64]) -> String {
    let block = sys.join("block");
    let disks = names(&block).unwrap_or_default();
    let listed: Vec<(String, String)> = disks
        .iter()
        .flat_map(|disk| {
            let dir = block.join(disk);
            let parts = names(&dir).unwrap_or_default().into_iter();
            let parts = parts.map(|part| (text(dir.join(&part).join("dev")), part));
            std::iter::once((text(dir.join("dev")), disk.clone()))
                .chain(parts)
                .filter_map(|(number, name)| Some((name, number?)))
                .collect::<Vec<_>>()
        })
        .collect();
    if listed.iter().any(|(n, _)| n == name) {
        return name.to_string();
    }
    let numbered = |id: &u64| {
        let major = (id >> 8) & 0xfff | (id >> 32) & !0xfff;
        let minor = id & 0xff | (id >> 12) & 0xffff_ff00;
        let number = format!("{major}:{minor}");
        listed.iter().find(|(_, n)| *n == number)
    };
    let found = numbers.iter().find_map(numbered);
    found.map_or(name, |(n, _)| n).to_string()
}

/// The drives that hold a device, looking through encryption and volume groups.
fn disks_under(block: &Path, all: &[String], device: &str, depth: u8) -> Vec<String> {
    let whole = if all.iter().any(|n| n == device) {
        device
    } else {
        match all.iter().find(|n| block.join(n).join(device).is_dir()) {
            Some(disk) => disk,
            None => return Vec::new(),
        }
    };
    let slaves = names(&block.join(whole).join("slaves")).unwrap_or_default();
    if slaves.is_empty() || depth >= 8 {
        return vec![whole.to_string()];
    }
    slaves
        .iter()
        .flat_map(|s| disks_under(block, all, s, depth + 1))
        .collect()
}

fn drive(dir: &Path, name: &str, udev: &dyn Fn(&str) -> Option<String>) -> Drive {
    let noted = text(dir.join("dev")).and_then(|dev| udev(&dev));
    let noted = |key: &str| {
        let mut lines = noted.as_deref().unwrap_or_default().lines();
        let value =
            lines.find_map(|l| l.strip_prefix("E:")?.strip_prefix(key)?.strip_prefix('='))?;
        let value = value.replace("\\x20", " ").replace("\\x2f", "/");
        let value = value.trim().to_string();
        Some(value).filter(|v| !v.is_empty())
    };
    let device = dir.join("device");
    // The real path runs through every bus between the processor and the drive.
    let path = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let bus = match text(device.join("type")).as_deref() {
        Some("SD") => Some("SD card"),
        Some("MMC") => Some("MMC"),
        _ => bus(name, &path.to_string_lossy()),
    };
    let media = match (number(dir.join("queue/rotational")), bus) {
        (_, Some("Virtual" | "SD card" | "MMC")) => None,
        (Some(0), _) => Some("SSD"),
        // Memory sticks also claim to rotate.
        (Some(1), Some("USB")) => None,
        (Some(1), _) => Some("Hard drive"),
        _ => None,
    };
    let model = noted("ID_MODEL_ENC")
        .or_else(|| text(device.join("model")))
        .or_else(|| text(device.join("name")));
    let serial = noted("ID_SERIAL_SHORT")
        .or_else(|| text(device.join("serial")))
        .or_else(|| text(dir.join("serial")));
    Drive {
        name: Reading::found(model.unwrap_or_else(|| format!("/dev/{name}")), BLOCK),
        bus: Reading::from_option(bus.map(String::from), BLOCK),
        media: Reading::from_option(media.map(String::from), BLOCK),
        // Always counted in blocks of 512, whatever the drive uses.
        size_bytes: Reading::from_option(number(dir.join("size")).map(|n| n * 512), BLOCK),
        serial: Reading::from_option(serial, BLOCK),
        volumes: Reading::found(Vec::new(), BLOCK),
    }
}

fn bus(name: &str, path: &str) -> Option<&'static str> {
    if name.starts_with("nvme") {
        return Some("NVMe");
    }
    if name.starts_with("vd") || name.starts_with("xvd") {
        return Some("Virtual");
    }
    if !name.starts_with("sd") {
        return None;
    }
    let passes = |bus: &str| {
        let numbered = |part: &str| {
            let rest = part.strip_prefix(bus).unwrap_or_default();
            rest.starts_with(|c: char| c.is_ascii_digit())
        };
        path.split(['/', '\\']).any(numbered)
    };
    Some(if passes("usb") {
        "USB"
    } else if passes("virtio") || path.contains("VMBUS") {
        "Virtual"
    } else if passes("ata") {
        "SATA"
    } else {
        "SCSI"
    })
}

pub fn usb(sys: &Path, usb_ids: &str) -> Reading<Vec<String>> {
    let dir = sys.join("bus/usb/devices");
    let names = match names(&dir) {
        Ok(names) => names,
        Err(e) => return Reading::missing(io_reason(e.kind()), USB),
    };
    let devices = names
        .iter()
        // `1-2:1.0` is one function of the device `1-2`.
        .filter(|n| !n.contains(':') && !n.starts_with("usb"))
        .map(|n| dir.join(n))
        .filter(|d| text(d.join("bDeviceClass")).as_deref() != Some("09"))
        .filter_map(|d| {
            text(d.join("product")).or_else(|| {
                let vendor = text(d.join("idVendor"))?;
                let product = text(d.join("idProduct"))?;
                let name = product_name(usb_ids, &vendor, &product);
                Some(name.unwrap_or_else(|| format!("USB device {vendor}:{product}")))
            })
        });
    Reading::found(devices.collect(), USB)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::MissingReason::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// An invented `/sys`, deleted afterwards.
    struct Sys(PathBuf);

    impl Sys {
        fn new(files: &[(&str, &str)]) -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("syscarta-sysfs-{}-{n}", std::process::id());
            let sys = Self(std::env::temp_dir().join(name));
            fs::create_dir_all(&sys.0).unwrap();
            for (path, text) in files {
                sys.add(path, format!("{text}\n").as_bytes());
            }
            sys
        }

        fn add(&self, path: &str, bytes: &[u8]) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
    }

    impl Drop for Sys {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const IDS: &str = "# comment\n\
        1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\
        \t73df  Navi 22 [Radeon RX 6700 XT]\n\
        8086  Intel Corporation\n\
        \t46a6  Alder Lake-P GT2 [Iris Xe Graphics]\n\
        \t\t1043 1234  A subsystem\n\
        \t5917  UHD Graphics 620\n\
        8087  Intel Corp.\n\
        \t0033  AX211 Bluetooth\n";

    #[test]
    fn clocks_come_from_the_fastest_core() {
        let sys = Sys::new(&[
            ("devices/system/cpu/cpu0/cpufreq/base_frequency", "2500000"),
            (
                "devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq",
                "4900000",
            ),
            (
                "devices/system/cpu/cpu1/cpufreq/cpuinfo_max_freq",
                "5000000",
            ),
            ("devices/system/cpu/cpu12/cpufreq/base_frequency", "1800000"),
            (
                "devices/system/cpu/cpu12/cpufreq/cpuinfo_max_freq",
                "3800000",
            ),
            ("devices/system/cpu/cpufreq/boost", "1"),
        ]);
        let (base, max) = clocks(&sys.0);
        assert_eq!(base.value(), Some(&2_500_000_000));
        assert_eq!(max.value(), Some(&5_000_000_000));
        assert!(matches!(
            max,
            Reading::Found {
                approximate: false,
                ..
            }
        ));
    }

    #[test]
    fn a_driver_that_may_leave_out_boost_gives_an_approximate_maximum() {
        let sys = Sys::new(&[
            (
                "devices/system/cpu/cpu0/cpufreq/scaling_driver",
                "acpi-cpufreq",
            ),
            (
                "devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq",
                "3600000",
            ),
        ]);
        let (base, max) = clocks(&sys.0);
        assert_eq!(base.reason(), Some(NotPresent));
        assert!(matches!(
            max,
            Reading::Found {
                approximate: true,
                ..
            }
        ));
    }

    #[test]
    fn a_virtual_machine_reports_no_clocks() {
        let sys = Sys::new(&[("devices/system/cpu/cpu0/online", "1")]);
        let (base, max) = clocks(&sys.0);
        assert_eq!(
            (base.reason(), max.reason()),
            (Some(NotPresent), Some(NotPresent))
        );
    }

    fn card(n: u32, driver: &str, id: &str, slot: &str) -> (String, String) {
        (
            format!("class/drm/card{n}/device/uevent"),
            format!("DRIVER={driver}\nPCI_CLASS=30000\nPCI_ID={id}\nPCI_SLOT_NAME={slot}"),
        )
    }

    fn cards(cards: &[(String, String)]) -> Sys {
        let files: Vec<_> = cards
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        Sys::new(&files)
    }

    #[test]
    fn graphics_cards_get_their_product_name() {
        let sys = cards(&[
            card(0, "i915", "8086:46A6", "0000:00:02.0"),
            card(1, "amdgpu", "1002:73DF", "0000:03:00.0"),
            card(2, "nvidia", "10DE:9999", "0000:04:00.0"),
        ]);
        sys.add(
            "class/drm/card1/device/mem_info_vram_total",
            b"12868124672\n",
        );
        sys.add("class/drm/renderD128/dev", b"226:128\n");
        let f = graphics(&sys.0, IDS);
        let a = f.adapters.value().unwrap();
        assert_eq!(a.len(), 3);
        assert_eq!(a[0].name.value().unwrap(), "Intel Iris Xe Graphics");
        assert_eq!(a[0].driver.value().unwrap(), "i915");
        // It shares the computer's memory, so there is none to report.
        assert_eq!(a[0].vram_bytes.reason(), Some(NotPresent));
        assert_eq!(a[1].name.value().unwrap(), "AMD Radeon RX 6700 XT");
        assert_eq!(a[1].vram_bytes.value(), Some(&12_868_124_672));
        assert_eq!(a[2].name.value().unwrap(), "PCI device 10de:9999");
        assert_eq!(a[2].vram_bytes.reason(), Some(NotSupported));
    }

    #[test]
    fn names_without_a_bracket_are_used_whole() {
        let sys = cards(&[card(0, "i915", "8086:5917", "0000:00:02.0")]);
        let f = graphics(&sys.0, IDS);
        let name = f.adapters.value().unwrap()[0].name.value().unwrap();
        assert_eq!(name, "Intel UHD Graphics 620");
    }

    /// 2560 by 1440 at 60 Hz, with an invented name and serial number.
    fn edid() -> Vec<u8> {
        let mut e = vec![0u8; 128];
        e[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        let timing = [
            0x5E, 0x5E, 0x00, 0xA0, 0xA0, 0xA0, 0x29, 0x50, 0x30, 0x20, 0x35, 0, 0, 0, 0, 0, 0,
            0x1A,
        ];
        e[54..72].copy_from_slice(&timing);
        e[72..90].copy_from_slice(b"\0\0\0\xFF\0INVENTED1\n   ");
        e[90..108].copy_from_slice(b"\0\0\0\xFC\0Example 27\n  ");
        e
    }

    #[test]
    fn a_display_describes_itself() {
        assert_eq!(edid_mode(&edid()), Some(((2560, 1440), 60)));
        assert_eq!(edid_name(&edid()).unwrap(), "Example 27");
        for damaged in [&b""[..], &edid()[..100], &[0; 128]] {
            assert_eq!(edid_mode(damaged), None);
            assert_eq!(edid_name(damaged), None);
        }
        let mut no_timing = edid();
        no_timing[54..72].fill(0);
        assert_eq!(edid_mode(&no_timing), None);
    }

    #[test]
    fn only_connected_displays_are_listed() {
        let sys = Sys::new(&[
            ("class/drm/card0-DP-1/status", "connected"),
            ("class/drm/card0-HDMI-A-1/status", "disconnected"),
            ("class/drm/card0-eDP-1/status", "connected"),
        ]);
        sys.add("class/drm/card0-DP-1/edid", &edid());
        sys.add("class/drm/card0-HDMI-A-1/edid", b"");
        let mut panel = edid();
        panel[90..108].fill(0);
        sys.add("class/drm/card0-eDP-1/edid", &panel);
        let f = graphics(&sys.0, IDS);
        let d = f.displays.value().unwrap();
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].name.value().unwrap(), "Example 27");
        // The display's own choice, which may not be the setting in use.
        assert!(matches!(
            d[0].refresh_hz,
            Reading::Found {
                value: 60,
                approximate: true,
                ..
            }
        ));
        assert_eq!(d[1].name.value().unwrap(), "Built-in display");
    }

    fn mounted(device: &str, mount: &str) -> Mounted {
        Mounted {
            device: device.into(),
            volume: Volume {
                mount: mount.into(),
                file_system: Reading::found("ext4".into(), "s"),
                total_bytes: Reading::found(100, "s"),
                free_bytes: Reading::found(40, "s"),
            },
        }
    }

    fn mounts(drive: &Drive) -> Vec<&str> {
        let volumes = drive.volumes.value().unwrap();
        volumes.iter().map(|v| v.mount.as_str()).collect()
    }

    const NVME: [(&str, &str); 6] = [
        ("block/nvme0n1/size", "2000409264"),
        ("block/nvme0n1/queue/rotational", "0"),
        ("block/nvme0n1/device/model", "Example 980 1TB     "),
        ("block/nvme0n1/device/serial", "INVENTED1  "),
        ("block/nvme0n1/nvme0n1p1/partition", "1"),
        ("block/nvme0n1/nvme0n1p2/partition", "2"),
    ];

    #[test]
    fn a_drive_is_described_with_its_volumes() {
        let sys = Sys::new(&NVME);
        sys.add("block/loop0/size", b"8\n");
        sys.add("block/zram0/size", b"8\n");
        // A card reader with no card.
        sys.add("block/sdz/size", b"0\n");
        let list = vec![mounted("nvme0n1p2", "/"), mounted("nvme0n1p1", "/boot/efi")];
        let f = drives(&sys.0, list, &|_| None);
        let d = f.drives.value().unwrap();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].name.value().unwrap(), "Example 980 1TB");
        assert_eq!(d[0].size_bytes.value(), Some(&1_024_209_543_168));
        assert_eq!(d[0].media.value().unwrap(), "SSD");
        assert_eq!(d[0].bus.value().unwrap(), "NVMe");
        assert_eq!(d[0].serial.value().unwrap(), "INVENTED1");
        assert_eq!(mounts(&d[0]), ["/", "/boot/efi"]);
    }

    #[test]
    fn a_device_mounted_twice_is_one_volume() {
        let sys = Sys::new(&NVME);
        let list = vec![
            mounted("nvme0n1p2", "/"),
            mounted("nvme0n1p1", "/boot/efi"),
            mounted("nvme0n1p2", "/home"),
            mounted("overlay", "/a"),
            mounted("overlay", "/b"),
        ];
        let f = drives(&sys.0, list, &|_| None);
        let d = f.drives.value().unwrap();
        assert_eq!(mounts(&d[0]), ["/, /home", "/boot/efi"]);
        assert_eq!(mounts(&d[1]), ["/a", "/b"], "not one device");
    }

    #[test]
    fn a_name_the_kernel_does_not_list_is_found_by_its_number() {
        let sys = Sys::new(&[
            ("block/nvme0n1/dev", "259:0"),
            ("block/nvme0n1/nvme0n1p1/dev", "259:1"),
            ("block/dm-0/dev", "253:0"),
            ("block/sda/sda300/dev", "8:300"),
        ]);
        let name = |name: &str, numbers: &[u64]| kernel_name(&sys.0, name, numbers);
        // A number holds the major part above bit 8 and the minor part below
        // it, with the rest of a large minor part from bit 20.
        assert_eq!(name("root", &[259 << 8 | 1]), "nvme0n1p1");
        assert_eq!(name("root", &[42, 253 << 8]), "dm-0");
        assert_eq!(name("root", &[1 << 20 | 8 << 8 | 44]), "sda300");
        // A listed name is right already.
        assert_eq!(name("nvme0n1p1", &[253 << 8]), "nvme0n1p1");
        assert_eq!(name("dm-0", &[259 << 8]), "dm-0");
        // Network folders match nothing.
        assert_eq!(name("server", &[42]), "server");
    }

    #[test]
    fn an_encrypted_volume_belongs_to_the_drive_under_it() {
        let sys = Sys::new(&NVME);
        sys.add("block/dm-1/slaves/dm-0/size", b"1\n");
        sys.add("block/dm-0/slaves/nvme0n1p2/size", b"1\n");
        let f = drives(&sys.0, vec![mounted("dm-1", "/")], &|_| None);
        let d = f.drives.value().unwrap();
        assert_eq!(d.len(), 1);
        assert_eq!(mounts(&d[0]), ["/"]);
    }

    #[test]
    fn a_volume_on_several_drives_is_listed_apart_without_a_size() {
        let sys = Sys::new(&NVME);
        sys.add("block/sda/size", b"1000\n");
        sys.add("block/sda/sda1/partition", b"1\n");
        sys.add("block/md0/size", b"1000\n");
        sys.add("block/md0/slaves/nvme0n1p2/size", b"1\n");
        sys.add("block/md0/slaves/sda1/size", b"1\n");
        let list = vec![mounted("md0", "/data"), mounted("server:/x", "/net")];
        let f = drives(&sys.0, list, &|_| None);
        let d = f.drives.value().unwrap();
        assert_eq!(d.len(), 4);
        assert_eq!(d[2].name.value().unwrap(), "md0");
        assert_eq!(d[2].size_bytes.reason(), Some(NotPresent));
        assert_eq!(mounts(&d[2]), ["/data"]);
        assert_eq!(d[3].name.value().unwrap(), "server:/x");
    }

    #[test]
    fn udev_knows_the_full_name_and_serial() {
        let sys = Sys::new(&[
            ("block/sda/size", "1000"),
            ("block/sda/dev", "8:0"),
            ("block/sda/queue/rotational", "1"),
            ("block/sda/device/model", "Example SSD 860 "),
        ]);
        let udev = |dev: &str| {
            assert_eq!(dev, "8:0");
            let text = "S:disk/by-id/x\nE:ID_MODEL=Example_SSD\n\
                E:ID_MODEL_ENC=Example\\x20SSD\\x20860\\x201\\x2f2\nE:ID_SERIAL_SHORT=INVENTED2\n";
            Some(text.to_string())
        };
        let f = drives(&sys.0, vec![], &udev);
        let d = &f.drives.value().unwrap()[0];
        assert_eq!(d.name.value().unwrap(), "Example SSD 860 1/2");
        assert_eq!(d.serial.value().unwrap(), "INVENTED2");
        assert_eq!(d.media.value().unwrap(), "Hard drive");
    }

    #[test]
    fn the_path_shows_how_a_drive_is_connected() {
        let pci = "/sys/devices/pci0000:00/0000:00:17.0";
        let at = |rest: &str| format!("{pci}/{rest}");
        assert_eq!(bus("sda", &at("ata1/host0/block/sda")), Some("SATA"));
        assert_eq!(bus("sdb", &at("usb2/2-1/host6/block/sdb")), Some("USB"));
        assert_eq!(bus("sdc", &at("virtio2/host0/block/sdc")), Some("Virtual"));
        assert_eq!(bus("vda", &at("virtio1/block/vda")), Some("Virtual"));
        assert_eq!(bus("nvme0n1", &at("nvme/nvme0/nvme0n1")), Some("NVMe"));
        assert_eq!(bus("sdd", &at("host2/block/sdd")), Some("SCSI"));
        assert_eq!(bus("md0", "/sys/devices/virtual/block/md0"), None);
    }

    #[test]
    fn usb_lists_devices_but_not_hubs() {
        let sys = Sys::new(&[
            ("bus/usb/devices/usb1/product", "xHCI Host Controller"),
            ("bus/usb/devices/usb1/bDeviceClass", "09"),
            ("bus/usb/devices/1-1/product", "USB2.0 Hub"),
            ("bus/usb/devices/1-1/bDeviceClass", "09"),
            ("bus/usb/devices/1-1.2/product", "Example Keyboard"),
            ("bus/usb/devices/1-1.2/bDeviceClass", "00"),
            ("bus/usb/devices/1-1.2/serial", "INVENTED3"),
            ("bus/usb/devices/1-10/idVendor", "8087"),
            ("bus/usb/devices/1-10/idProduct", "0033"),
            ("bus/usb/devices/1-10/bDeviceClass", "e0"),
            ("bus/usb/devices/1-11/idVendor", "ffff"),
            ("bus/usb/devices/1-11/idProduct", "0001"),
        ]);
        assert_eq!(
            usb(&sys.0, IDS).value().unwrap(),
            &[
                "Example Keyboard",
                "Intel AX211 Bluetooth",
                "USB device ffff:0001"
            ]
        );
        let empty = Sys::new(&[]);
        assert_eq!(usb(&empty.0, IDS).reason(), Some(NotPresent));
    }
}
