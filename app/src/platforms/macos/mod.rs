//! macOS: sysctl and system_profiler, as a normal user.

use super::common::{command, os_facts};
use super::parse::macos as parse;
use crate::facts::*;
use crate::scan::{Probe, ProbeContext};
use std::str::FromStr;

pub const BACKEND: &str = "macOS sysctl and system_profiler";
const PROFILER: &str = "system_profiler";

pub fn probes() -> Vec<Probe> {
    let unread = |id| match id {
        SectionId::Network => Probe::new(id, |_| {
            Facts::all_missing(SectionId::Network, MissingReason::NotSupported, BACKEND)
        }),
        _ => Probe::new(id, |_| {
            Facts::all_missing(SectionId::Devices, MissingReason::NotSupported, BACKEND)
        }),
    };
    vec![
        Probe::new(SectionId::Cpu, cpu),
        Probe::new(SectionId::Memory, memory),
        Probe::new(SectionId::Graphics, graphics),
        Probe::new(SectionId::Storage, storage),
        Probe::new(SectionId::Motherboard, motherboard),
        unread(SectionId::Network),
        unread(SectionId::Devices),
        Probe::new(SectionId::Os, |_| Facts::Os(os_facts())),
    ]
}

fn missing<T>((reason, detail): (MissingReason, String), source: &str) -> Reading<T> {
    Reading::Missing {
        reason,
        source: source.into(),
        detail: Some(detail),
    }
}

fn sysctl<T: FromStr>(key: &str, ctx: &ProbeContext) -> Reading<T> {
    let source = format!("sysctl {key}");
    match command("/usr/sbin/sysctl", &["-n", key], ctx) {
        Ok(text) => Reading::from_option(
            Some(text)
                .filter(|t| !t.is_empty())
                .and_then(|t| t.parse().ok()),
            &source,
        ),
        Err(e) => missing(e, &source),
    }
}

fn cpu(ctx: &ProbeContext) -> Facts {
    let unread = CpuFacts::all_missing(MissingReason::NotSupported, "sysctl");
    Facts::Cpu(CpuFacts {
        name: sysctl("machdep.cpu.brand_string", ctx),
        cores: sysctl("hw.physicalcpu", ctx),
        threads: sysctl("hw.logicalcpu", ctx),
        ..unread
    })
}

fn memory(ctx: &ProbeContext) -> Facts {
    // Apple Silicon memory is part of the processor package.
    let slots = if cfg!(target_arch = "aarch64") {
        MissingReason::NotPresent
    } else {
        MissingReason::NotSupported
    };
    Facts::Memory(MemoryFacts {
        usable_bytes: sysctl("hw.memsize", ctx),
        soldered_bytes: Reading::missing(MissingReason::NotPresent, PROFILER),
        slots: Reading::missing(slots, PROFILER),
    })
}

fn profiler(kind: &str, ctx: &ProbeContext) -> Result<String, (MissingReason, String)> {
    command("/usr/sbin/system_profiler", &[kind, "-json"], ctx)
}

fn graphics(ctx: &ProbeContext) -> Facts {
    Facts::Graphics(match profiler("SPDisplaysDataType", ctx) {
        Ok(text) => parse::displays(&text, PROFILER),
        Err(e) => GraphicsFacts {
            adapters: missing(e.clone(), PROFILER),
            displays: missing(e, PROFILER),
        },
    })
}

fn storage(ctx: &ProbeContext) -> Facts {
    Facts::Storage(match profiler("SPStorageDataType", ctx) {
        Ok(text) => parse::drives(&text, PROFILER),
        Err(e) => StorageFacts {
            drives: missing(e, PROFILER),
        },
    })
}

fn motherboard(ctx: &ProbeContext) -> Facts {
    Facts::Motherboard(match profiler("SPHardwareDataType", ctx) {
        Ok(text) => parse::hardware(&text, PROFILER),
        Err((reason, _)) => BoardFacts::all_missing(reason, PROFILER),
    })
}
