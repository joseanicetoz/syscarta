//! Text from procfs and sysfs.

use crate::facts::*;
use std::collections::BTreeSet;
use std::io::ErrorKind;

pub fn io_reason(kind: ErrorKind) -> MissingReason {
    match kind {
        ErrorKind::PermissionDenied => MissingReason::AccessDenied,
        ErrorKind::NotFound => MissingReason::NotPresent,
        _ => MissingReason::Failed,
    }
}

fn pair(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once(':')?;
    Some((key.trim(), value.trim())).filter(|(_, v)| !v.is_empty())
}

pub fn cpuinfo(text: &str, source: &str) -> CpuFacts {
    let first = |key: &str| {
        let value = text.lines().filter_map(pair).find(|(k, _)| *k == key);
        value.map(|(_, v)| v.to_string())
    };
    let count = |key: &str| {
        let values: Vec<&str> = text
            .lines()
            .filter_map(pair)
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v)
            .collect();
        let distinct = values.iter().collect::<BTreeSet<_>>().len();
        (values.len() as u32, distinct as u32)
    };
    let sockets = count("physical id").1.max(1);
    let per_socket = first("cpu cores").and_then(|v| v.parse::<u32>().ok());
    let threads = count("processor").0;
    CpuFacts {
        name: Reading::from_option(first("model name").or_else(|| first("Hardware")), source),
        vendor: Reading::from_option(first("vendor_id"), source),
        cores: Reading::from_option(per_socket.map(|n| n * sockets), source),
        threads: Reading::from_option((threads > 0).then_some(threads), source),
        ..CpuFacts::all_missing(MissingReason::NotSupported, "cpufreq sysfs")
    }
}

pub fn meminfo(text: &str, source: &str) -> Reading<u64> {
    let kb = text
        .lines()
        .filter_map(pair)
        .find(|(k, _)| *k == "MemTotal")
        .and_then(|(_, v)| v.split_whitespace().next()?.parse::<u64>().ok());
    match kb {
        Some(kb) => Reading::found(kb * 1024, source),
        None => Reading::failed(source, "No MemTotal line"),
    }
}

/// `None` when the driver does not say.
pub fn link_state(operstate: &str) -> Option<bool> {
    match operstate {
        "up" => Some(true),
        "down" | "lowerlayerdown" | "notpresent" | "dormant" => Some(false),
        _ => None,
    }
}

pub fn sound_cards(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| l.trim_start().starts_with(|c: char| c.is_ascii_digit()))
        .filter_map(|l| Some(l.split_once("]:")?.1.trim()))
        .map(|l| l.split_once(" - ").map_or(l, |(_, name)| name).to_string())
        .collect()
}

/// `/dev/nvme0n1p2` is part of `/dev/nvme0n1`.
pub fn whole_disk(device: &str) -> &str {
    let Some(name) = device.strip_prefix("/dev/") else {
        return device;
    };
    let digits = |s: &str| s.chars().take_while(char::is_ascii_digit).count();
    let keep = if let Some(rest) = name.strip_prefix("disk") {
        4 + digits(rest)
    } else if name.starts_with("nvme") || name.starts_with("mmcblk") {
        name.rfind('p').filter(|at| *at > 0).unwrap_or(name.len())
    } else if ["sd", "hd", "vd", "xvd"]
        .iter()
        .any(|p| name.starts_with(p))
    {
        name.trim_end_matches(|c: char| c.is_ascii_digit()).len()
    } else {
        name.len()
    };
    &device[..5 + keep]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::MissingReason::*;

    const CPUINFO: &str = "processor\t: 0\nvendor_id\t: GenuineIntel\nmodel name\t: Example CPU @ 3.00GHz\nphysical id\t: 0\nsiblings\t: 4\ncpu cores\t: 2\n\nprocessor\t: 1\nphysical id\t: 0\ncpu cores\t: 2\n\nprocessor\t: 2\nphysical id\t: 1\ncpu cores\t: 2\n\nprocessor\t: 3\nphysical id\t: 1\ncpu cores\t: 2\n";

    #[test]
    fn counts_cores_across_sockets() {
        let f = cpuinfo(CPUINFO, "s");
        assert_eq!(f.name.value().unwrap(), "Example CPU @ 3.00GHz");
        assert_eq!(f.vendor.value().unwrap(), "GenuineIntel");
        assert_eq!(f.cores.value(), Some(&4));
        assert_eq!(f.threads.value(), Some(&4));
    }

    #[test]
    fn arm_cpuinfo_without_core_counts_does_not_guess() {
        let f = cpuinfo(
            "processor : 0\nprocessor : 1\nHardware : Example SoC\n",
            "s",
        );
        assert_eq!(f.name.value().unwrap(), "Example SoC");
        assert_eq!(f.cores.reason(), Some(NotPresent));
        assert_eq!(f.threads.value(), Some(&2));
    }

    #[test]
    fn reads_usable_memory() {
        let r = meminfo("MemTotal:       4096000 kB\nMemFree: 1 kB\n", "s");
        assert_eq!(r.value(), Some(&(4_096_000 * 1024)));
        assert_eq!(meminfo("nonsense", "s").reason(), Some(Failed));
    }

    #[test]
    fn permission_errors_are_not_absence() {
        use std::io::ErrorKind;
        assert_eq!(io_reason(ErrorKind::PermissionDenied), AccessDenied);
        assert_eq!(io_reason(ErrorKind::NotFound), NotPresent);
        assert_eq!(io_reason(ErrorKind::InvalidData), Failed);
    }

    #[test]
    fn sound_cards_use_their_readable_name() {
        let text = " 0 [PCH            ]: HDA-Intel - HDA Intel PCH\n                      HDA Intel PCH at 0xf7\n 1 [Mic            ]: USB-Audio - Example Mic\n                      long\n";
        assert_eq!(sound_cards(text), ["HDA Intel PCH", "Example Mic"]);
    }

    #[test]
    fn partitions_belong_to_their_disk() {
        for (part, disk) in [
            ("/dev/nvme0n1p2", "/dev/nvme0n1"),
            ("/dev/sda1", "/dev/sda"),
            ("/dev/mmcblk0p1", "/dev/mmcblk0"),
            ("/dev/disk3s1s1", "/dev/disk3"),
            ("/dev/mapper/vg-root1", "/dev/mapper/vg-root1"),
            ("overlay", "overlay"),
        ] {
            assert_eq!(whole_disk(part), disk);
        }
    }
}
