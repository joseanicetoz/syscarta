//! An invented computer, for screenshots, tests and trying the app out.
//! Nothing here is read from the computer it runs on.

use crate::facts::MissingReason::{AccessDenied, NotPresent};
use crate::facts::*;
use crate::model::PlatformInfo;
use crate::scan::{FnProbe, KnownNames, Probe, ProbeContext, ScanSource};

/// Marks a report as invented.
pub const BACKEND: &str = "Demo data";

const GIB: u64 = 1 << 30;

pub fn source() -> ScanSource {
    ScanSource {
        probes: demo_probes(),
        load: Box::new(|| {
            Box::new(|| LoadFacts {
                cpu_percent: Reading::found(14.0, "sysinfo"),
                used_bytes: Reading::found(GIB * 118 / 10, "/proc/meminfo"),
                usable_bytes: Reading::found(31 * GIB, "/proc/meminfo"),
                cpu_celsius: Reading::found(46.0, "k10temp"),
            })
        }),
        names: KnownNames::default(),
        platform: PlatformInfo {
            os: "linux".into(),
            arch: "x86_64".into(),
            backend: BACKEND.into(),
        },
    }
}

pub fn demo_probes() -> Vec<Box<dyn Probe>> {
    SectionId::ALL
        .into_iter()
        .map(|id| Box::new(FnProbe(id, move |_: &ProbeContext| facts(id))) as Box<dyn Probe>)
        .collect()
}

fn text(value: &str, source: &str) -> Reading<String> {
    Reading::found(value.into(), source)
}

fn facts(id: SectionId) -> Facts {
    match id {
        SectionId::Cpu => {
            let s = "/proc/cpuinfo";
            Facts::Cpu(CpuFacts {
                name: text("AMD Ryzen 9 7950X 16-Core Processor", s),
                vendor: text("AuthenticAMD", s),
                cores: Reading::found(16, s),
                threads: Reading::found(32, s),
                base_hz: Reading::found(4_500_000_000, "cpufreq"),
                max_hz: Reading::found(5_700_000_000, "cpufreq"),
            })
        }
        SectionId::Memory => Facts::Memory(MemoryFacts {
            usable_bytes: Reading::found(31 * GIB, "/proc/meminfo"),
            soldered_bytes: Reading::missing(AccessDenied, "SMBIOS"),
            slots: Reading::missing(AccessDenied, "SMBIOS"),
        }),
        SectionId::Graphics => {
            let s = "NVIDIA driver";
            Facts::Graphics(GraphicsFacts {
                adapters: Reading::found(
                    vec![Adapter {
                        name: text("GeForce RTX 4070 Ti SUPER", s),
                        vram_bytes: Reading::found(16 * GIB, s),
                        driver: text("565.77", s),
                    }],
                    s,
                ),
                displays: Reading::found(
                    vec![Display {
                        name: text("Dell U2723QE", "EDID"),
                        resolution: Reading::found((3840, 2160), "EDID"),
                        refresh_hz: Reading::found(60, "EDID"),
                    }],
                    "EDID",
                ),
            })
        }
        SectionId::Storage => {
            let drive = |name: &str, bus: &str, media: &str, tb: u64, serial: &str, volume| Drive {
                name: text(name, "udev"),
                bus: text(bus, "udev"),
                media: text(media, "udev"),
                size_bytes: Reading::found(tb * 1_000_000_000_000, "udev"),
                serial: text(serial, "udev"),
                volumes: Reading::found(vec![volume], "udev"),
            };
            let volume = |mount: &str, total_gb: u64, used_gb: u64| Volume {
                mount: mount.into(),
                file_system: text("ext4", "sysinfo"),
                total_bytes: Reading::found(total_gb * 1_000_000_000, "sysinfo"),
                free_bytes: Reading::found((total_gb - used_gb) * 1_000_000_000, "sysinfo"),
            };
            Facts::Storage(StorageFacts {
                drives: Reading::found(
                    vec![
                        drive(
                            "Samsung 990 PRO",
                            "NVMe",
                            "SSD",
                            2,
                            "DEMO-SSD-204417",
                            volume("/", 1960, 1240),
                        ),
                        drive(
                            "Seagate BarraCuda",
                            "SATA",
                            "Hard drive",
                            4,
                            "DEMO-HDD-0X4M1",
                            volume("/data", 3940, 1400),
                        ),
                    ],
                    "udev",
                ),
            })
        }
        SectionId::Motherboard => {
            let s = "DMI sysfs";
            Facts::Motherboard(BoardFacts {
                vendor: text("Micro-Star International", s),
                product: text("MSI MAG B650 TOMAHAWK WIFI", s),
                bios_version: text("1.J0", s),
                bios_date: text("2026-08-14", s),
                board_serial: Reading::missing(AccessDenied, s),
                system_serial: Reading::missing(NotPresent, s),
            })
        }
        SectionId::Network => {
            let s = "net sysfs";
            Facts::Network(NetworkFacts {
                adapters: Reading::found(
                    vec![NetAdapter {
                        name: text("Realtek 2.5 Gb Ethernet", s),
                        connected: Reading::found(true, s),
                        link_bps: Reading::found(1_000_000_000, s),
                        mac: text("02:4B:7E:19:C3:5A", s),
                        addresses: Reading::found(
                            ["192.168.4.18", "fe80::4b:7eff:fe19:c35a"]
                                .map(|ip| ip.parse().expect("a valid address"))
                                .to_vec(),
                            "rtnetlink",
                        ),
                    }],
                    s,
                ),
            })
        }
        SectionId::Devices => {
            let list = |names: [&str; 2], s| Reading::found(names.map(String::from).to_vec(), s);
            Facts::Devices(DeviceFacts {
                audio: list(["Realtek USB Audio", "Blue Yeti"], "ALSA"),
                usb: list(["Keychron K8 Pro", "Logitech MX Master 3S"], "udev"),
            })
        }
        SectionId::Os => {
            let s = "/etc/os-release";
            Facts::Os(OsFacts {
                name: text("Ubuntu 24.04 LTS", s),
                version: text("24.04", s),
                build: text("6.8.0", "uname"),
                arch: text("x86_64", "uname"),
                uptime_secs: Reading::found(97_440, "/proc/uptime"),
                computer_name: text("WORKSHOP-PC", "uname"),
            })
        }
    }
}
