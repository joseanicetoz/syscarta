use super::{connect, rows, trimmed, Unread};
use crate::facts::*;
use serde::Deserialize;

const SOURCE: &str = "WMI Win32_Processor";

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct CpuRow {
    Name: Option<String>,
    Manufacturer: Option<String>,
    NumberOfCores: Option<u32>,
    NumberOfLogicalProcessors: Option<u32>,
    MaxClockSpeed: Option<u32>,
}

pub fn read() -> CpuFacts {
    let query = "SELECT Name, Manufacturer, NumberOfCores, NumberOfLogicalProcessors, \
                 MaxClockSpeed FROM Win32_Processor";
    match connect("ROOT\\CIMV2").and_then(|wmi| rows(&wmi, query)) {
        Ok(found) => to_facts(found, maximum_mhz()),
        Err(e) => unread(&e),
    }
}

fn unread(e: &Unread) -> CpuFacts {
    CpuFacts {
        name: e.reading(SOURCE),
        vendor: e.reading(SOURCE),
        cores: e.reading(SOURCE),
        threads: e.reading(SOURCE),
        base_hz: e.reading(SOURCE),
        max_hz: e.reading(SOURCE),
    }
}

/// One row per socket.
fn to_facts(found: Vec<CpuRow>, maximum_mhz: Option<u32>) -> CpuFacts {
    let Some(first) = found.first() else {
        return unread(&Unread::failed("No processor was listed"));
    };
    let total = |count: fn(&CpuRow) -> Option<u32>| {
        let sum = found.iter().map(count).sum::<Option<u32>>();
        Reading::from_option(sum.filter(|n| *n > 0), SOURCE)
    };
    let hertz = |mhz: Option<u32>| mhz.filter(|v| *v > 0).map(|v| u64::from(v) * 1_000_000);
    CpuFacts {
        name: Reading::from_option(trimmed(first.Name.clone()), SOURCE),
        vendor: Reading::from_option(trimmed(first.Manufacturer.clone()), SOURCE),
        cores: total(|r| r.NumberOfCores),
        threads: total(|r| r.NumberOfLogicalProcessors),
        // Despite its name, this is the base clock on current processors.
        base_hz: Reading::from_option(hertz(first.MaxClockSpeed), SOURCE),
        max_hz: Reading::from_option(hertz(maximum_mhz), "CPUID leaf 16h"),
    }
}

/// The processor's own statement of its top speed. Only some make one.
#[cfg(target_arch = "x86_64")]
fn maximum_mhz() -> Option<u32> {
    use std::arch::x86_64::__cpuid;
    // Leaf 0 says which other leaves may be asked for.
    let highest = __cpuid(0).eax;
    (highest >= 0x16).then(|| __cpuid(0x16).ebx & 0xFFFF)
}

#[cfg(not(target_arch = "x86_64"))]
fn maximum_mhz() -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> CpuRow {
        CpuRow {
            Name: Some("Example CPU  ".into()),
            Manufacturer: Some("GenuineIntel".into()),
            NumberOfCores: Some(8),
            NumberOfLogicalProcessors: Some(16),
            MaxClockSpeed: Some(3600),
        }
    }

    #[test]
    fn sockets_add_up() {
        let f = to_facts(vec![row(), row()], None);
        assert_eq!(f.cores.value(), Some(&16));
        assert_eq!(f.threads.value(), Some(&32));
        assert_eq!(f.base_hz.value(), Some(&3_600_000_000));
        assert_eq!(f.max_hz.reason(), Some(MissingReason::NotPresent));
    }

    #[test]
    fn no_rows_is_a_failure_not_an_absent_processor() {
        assert_eq!(
            to_facts(vec![], None).name.reason(),
            Some(MissingReason::Failed)
        );
    }
}
