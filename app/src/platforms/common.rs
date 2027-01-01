//! Readings that work the same way on every system.

use crate::facts::*;
use crate::scan::{FnProbe, KnownNames, Probe, ProbeContext};
use std::time::Instant;
use sysinfo::{Components, System, MINIMUM_CPU_UPDATE_INTERVAL};

pub const SYSINFO: &str = "sysinfo";

pub fn probe(id: SectionId, read: fn(&ProbeContext) -> Facts) -> Box<dyn Probe> {
    Box::new(FnProbe(id, read))
}

#[cfg(not(target_os = "windows"))]
pub fn os_facts() -> OsFacts {
    let text = |v: Option<String>| Reading::from_option(v.filter(|s| !s.is_empty()), SYSINFO);
    OsFacts {
        name: text(System::name()),
        version: text(System::os_version()),
        build: text(System::kernel_version()),
        arch: Reading::found(std::env::consts::ARCH.into(), "std::env"),
        uptime_secs: Reading::found(System::uptime(), SYSINFO),
        computer_name: text(System::host_name()),
    }
}

/// Every mounted volume, with the device it is on and what kind that is.
#[cfg(not(target_os = "windows"))]
pub fn volumes() -> Vec<(String, sysinfo::DiskKind, Volume)> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let volume = |disk: &sysinfo::Disk| Volume {
        mount: disk.mount_point().to_string_lossy().into_owned(),
        file_system: Reading::found(disk.file_system().to_string_lossy().into_owned(), SYSINFO),
        total_bytes: Reading::found(disk.total_space(), SYSINFO),
        free_bytes: Reading::found(disk.available_space(), SYSINFO),
    };
    let name = |disk: &sysinfo::Disk| disk.name().to_string_lossy().into_owned();
    let list = disks.list().iter();
    list.map(|d| (name(d), d.kind(), volume(d))).collect()
}

/// Groups mounted volumes under the disk that holds them. What the volumes
/// cannot tell us about the disk itself stays unsupported.
#[cfg(target_os = "macos")]
pub fn storage_facts() -> StorageFacts {
    use std::collections::BTreeMap;
    use sysinfo::DiskKind;

    let unread = MissingReason::NotSupported;
    let mut drives: BTreeMap<String, Drive> = BTreeMap::new();
    for (device, kind, volume) in volumes() {
        let name = super::parse::linux::whole_disk(&device).to_string();
        let drive = drives.entry(name.clone()).or_insert_with(|| Drive {
            name: Reading::found(name, SYSINFO),
            media: match kind {
                DiskKind::SSD => Reading::found("SSD".into(), SYSINFO),
                DiskKind::HDD => Reading::found("Hard drive".into(), SYSINFO),
                DiskKind::Unknown(_) => Reading::missing(MissingReason::NotPresent, SYSINFO),
            },
            volumes: Reading::found(Vec::new(), SYSINFO),
            ..Drive::all_missing(unread, SYSINFO)
        });
        if let Reading::Found { value, .. } = &mut drive.volumes {
            value.push(volume);
        }
    }
    StorageFacts {
        drives: Reading::found(drives.into_values().collect(), SYSINFO),
    }
}

/// The account's name and its folder's name, which can differ.
pub fn known_names() -> KnownNames {
    // Shared by many computers and found in ordinary sentences.
    const COMMON: [&str; 6] = ["admin", "administrator", "guest", "owner", "root", "user"];
    let variable = |name| std::env::var(name).ok();
    let folder = variable("USERPROFILE").or_else(|| variable("HOME"));
    let folder = folder
        .as_deref()
        .and_then(|f| std::path::Path::new(f).file_name())
        .map(|f| f.to_string_lossy().into_owned());
    let mut users: Vec<String> = [variable("USERNAME"), variable("USER"), folder]
        .into_iter()
        .flatten()
        .filter(|u| !COMMON.contains(&u.to_lowercase().as_str()))
        .collect();
    users.sort();
    users.dedup();
    KnownNames {
        computer: System::host_name().filter(|n| !n.is_empty()),
        users,
    }
}

/// Processor and memory load. Keep one alive between samples, since load is
/// measured from one sample to the next.
pub struct LoadSampler {
    system: System,
    components: Components,
    last: Instant,
}

impl Default for LoadSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl LoadSampler {
    pub fn new() -> Self {
        let mut system = System::new();
        system.refresh_cpu_usage();
        Self {
            system,
            components: Components::new(),
            last: Instant::now(),
        }
    }

    /// Waits a moment if the last sample was too recent to measure from.
    pub fn sample(&mut self) -> LoadFacts {
        std::thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL.saturating_sub(self.last.elapsed()));
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.last = Instant::now();
        let usable = self.system.total_memory();
        let known = usable > 0;
        LoadFacts {
            cpu_percent: Reading::found(self.system.global_cpu_usage(), SYSINFO),
            used_bytes: Reading::from_option(known.then(|| self.system.used_memory()), SYSINFO),
            usable_bytes: Reading::from_option(known.then_some(usable), SYSINFO),
            cpu_celsius: self.temperature(),
        }
    }

    fn temperature(&mut self) -> Reading<f32> {
        // Windows has no processor sensor that a normal user can read.
        if cfg!(target_os = "windows") {
            return Reading::missing(MissingReason::NotSupported, "ACPI thermal zone");
        }
        self.components.refresh(true);
        let value = self
            .components
            .list()
            .iter()
            .filter(|c| is_processor_sensor(c.label()))
            .find_map(|c| c.temperature())
            .filter(|t| t.is_finite() && *t > 0.0);
        Reading::from_option(value, "sysinfo components")
    }
}

/// Only sensors that name the processor count. Others would mislead.
fn is_processor_sensor(label: &str) -> bool {
    let label = label.to_ascii_lowercase();
    ["package", "tctl", "cpu"].iter().any(|w| label.contains(w))
}

/// Runs a fixed system tool, giving up after three seconds or the deadline.
#[cfg(any(target_os = "macos", test))]
pub fn command(
    program: &str,
    args: &[&str],
    ctx: &ProbeContext,
) -> Result<String, (MissingReason, String)> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    const MAX_OUTPUT: u64 = 4 * 1024 * 1024;
    let limit = ctx.time_left().min(Duration::from_secs(3));
    let failed = |detail: String| (MissingReason::Failed, detail);
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| failed(format!("{program}: {e}")))?;
    let Some(stdout) = child.stdout.take() else {
        return Err(failed(format!("{program}: no output")));
    };
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let result = stdout.take(MAX_OUTPUT).read_to_end(&mut text);
        let _ = send.send(result.map(|_| text));
    });
    let output = receive.recv_timeout(limit);
    // Harmless if it already ended; needed if it is stuck or over the limit.
    if output.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return Err((MissingReason::TimedOut, format!("{program} took too long")));
    }
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < Duration::from_millis(500) => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(failed(format!("{program} did not finish")));
            }
        }
    };
    match output {
        Ok(Ok(text)) if status.success() => Ok(String::from_utf8_lossy(&text).trim().to_string()),
        Ok(Err(e)) => Err(failed(format!("{program}: {e}"))),
        _ => Err(failed(format!("{program} reported {status}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    fn ctx(ms: u64) -> ProbeContext {
        ProbeContext {
            deadline: Instant::now() + Duration::from_millis(ms),
            cancelled: Arc::default(),
        }
    }

    #[test]
    fn only_processor_sensors_count() {
        assert!(is_processor_sensor("coretemp Package id 0"));
        assert!(is_processor_sensor("k10temp Tctl"));
        assert!(!is_processor_sensor("nvme Composite"));
        assert!(!is_processor_sensor("acpitz"));
    }

    /// This test program itself: always there, and quick to list its tests.
    fn this_program() -> String {
        let path = std::env::current_exe().unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn commands_return_output_or_a_reason() {
        let program = this_program();
        let text = command(&program, &["--list"], &ctx(3000)).unwrap();
        assert!(text.contains("commands_return_output_or_a_reason"));
        let (reason, _) = command("no-such-program", &[], &ctx(3000)).unwrap_err();
        assert_eq!(reason, MissingReason::Failed);
        let (reason, _) = command(&program, &["--no-such-flag"], &ctx(3000)).unwrap_err();
        assert_eq!(reason, MissingReason::Failed);
    }

    #[test]
    fn a_command_past_its_deadline_is_stopped() {
        let (reason, _) = command(&this_program(), &["--list"], &ctx(0)).unwrap_err();
        assert_eq!(reason, MissingReason::TimedOut);
    }

    #[test]
    fn load_is_read_on_this_computer() {
        let load = LoadSampler::new().sample();
        let percent = *load.cpu_percent.value().unwrap();
        assert!((0.0..=100.0).contains(&percent));
        assert!(load.used_bytes.value() < load.usable_bytes.value());
    }
}
