//! Raw hardware facts. Every operating system returns these same types, in
//! fixed units and without any display text.

use serde::{Deserialize, Serialize};
use std::net::IpAddr;

pub type Source = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingReason {
    /// Confirmed absent or not applicable, such as slots for soldered memory.
    NotPresent,
    AccessDenied,
    TimedOut,
    /// This operating system or backend cannot read it.
    NotSupported,
    Failed,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reading<T> {
    Found {
        value: T,
        source: Source,
        approximate: bool,
    },
    Missing {
        reason: MissingReason,
        source: Source,
        detail: Option<String>,
    },
}

impl<T> Reading<T> {
    pub fn found(value: T, source: &str) -> Self {
        Self::Found {
            value,
            source: source.into(),
            approximate: false,
        }
    }

    pub fn missing(reason: MissingReason, source: &str) -> Self {
        Self::Missing {
            reason,
            source: source.into(),
            detail: None,
        }
    }

    pub fn failed(source: &str, detail: impl Into<String>) -> Self {
        Self::Missing {
            reason: MissingReason::Failed,
            source: source.into(),
            detail: Some(detail.into()),
        }
    }

    /// `None` means the source answered and the value is not there.
    pub fn from_option(value: Option<T>, source: &str) -> Self {
        match value {
            Some(value) => Self::found(value, source),
            None => Self::missing(MissingReason::NotPresent, source),
        }
    }

    pub fn value(&self) -> Option<&T> {
        match self {
            Self::Found { value, .. } => Some(value),
            Self::Missing { .. } => None,
        }
    }

    pub fn source(&self) -> &str {
        match self {
            Self::Found { source, .. } | Self::Missing { source, .. } => source,
        }
    }

    pub fn reason(&self) -> Option<MissingReason> {
        match self {
            Self::Found { .. } => None,
            Self::Missing { reason, .. } => Some(*reason),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SectionId {
    Cpu,
    Memory,
    Graphics,
    Storage,
    Motherboard,
    Network,
    Devices,
    Os,
}

impl SectionId {
    /// The order rows appear on the Summary.
    pub const ALL: [SectionId; 8] = [
        Self::Cpu,
        Self::Memory,
        Self::Graphics,
        Self::Storage,
        Self::Motherboard,
        Self::Network,
        Self::Devices,
        Self::Os,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::Graphics => "graphics",
            Self::Storage => "storage",
            Self::Motherboard => "motherboard",
            Self::Network => "network",
            Self::Devices => "devices",
            Self::Os => "os",
        }
    }
}

/// Declares a fact struct whose fields are all readings, with a constructor
/// that marks every one of them missing for the same reason.
macro_rules! facts {
    ($(#[$meta:meta])* $name:ident { $($field:ident: $ty:ty),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq)]
        pub struct $name { $(pub $field: Reading<$ty>),* }

        impl $name {
            pub fn all_missing(reason: MissingReason, source: &str) -> Self {
                Self { $($field: Reading::missing(reason, source)),* }
            }
        }
    };
}

facts!(CpuFacts {
    name: String,
    vendor: String,
    cores: u32,
    threads: u32,
    base_hz: u64,
    max_hz: u64,
});

facts!(MemoryFacts {
    usable_bytes: u64,
    // Fixed to the board, so in no slot. `NotPresent` when there is none.
    soldered_bytes: u64,
    slots: Vec<MemorySlot>,
});

#[derive(Debug, Clone, PartialEq)]
pub struct MemorySlot {
    pub locator: Reading<String>,
    /// `None` means the slot is known to be empty.
    pub module: Option<MemoryModule>,
}

facts!(MemoryModule {
    capacity_bytes: u64,
    kind: String,
    speed_mts: u32,
    manufacturer: String,
    part_number: String,
});

facts!(GraphicsFacts {
    adapters: Vec<Adapter>,
    displays: Vec<Display>,
});

facts!(Adapter {
    name: String,
    vram_bytes: u64,
    driver: String,
});

facts!(Display {
    name: String,
    resolution: (u32, u32),
    refresh_hz: u32,
});

facts!(StorageFacts { drives: Vec<Drive> });

facts!(Drive {
    name: String,
    bus: String,
    media: String,
    size_bytes: u64,
    serial: String,
    volumes: Vec<Volume>,
});

#[derive(Debug, Clone, PartialEq)]
pub struct Volume {
    pub mount: String,
    pub file_system: Reading<String>,
    pub total_bytes: Reading<u64>,
    pub free_bytes: Reading<u64>,
}

facts!(BoardFacts {
    vendor: String,
    product: String,
    bios_version: String,
    bios_date: String,
    board_serial: String,
    system_serial: String,
});

facts!(NetworkFacts {
    adapters: Vec<NetAdapter>,
});

facts!(NetAdapter {
    name: String,
    connected: bool,
    link_bps: u64,
    mac: String,
    addresses: Vec<IpAddr>,
});

facts!(DeviceFacts {
    audio: Vec<String>,
    usb: Vec<String>,
});

facts!(OsFacts {
    name: String,
    version: String,
    build: String,
    arch: String,
    uptime_secs: u64,
    computer_name: String,
});

facts!(LoadFacts {
    cpu_percent: f32,
    used_bytes: u64,
    usable_bytes: u64,
    cpu_celsius: f32,
});

#[derive(Debug, Clone, PartialEq)]
pub enum Facts {
    Cpu(CpuFacts),
    Memory(MemoryFacts),
    Graphics(GraphicsFacts),
    Storage(StorageFacts),
    Motherboard(BoardFacts),
    Network(NetworkFacts),
    Devices(DeviceFacts),
    Os(OsFacts),
}

impl Facts {
    pub fn id(&self) -> SectionId {
        match self {
            Self::Cpu(_) => SectionId::Cpu,
            Self::Memory(_) => SectionId::Memory,
            Self::Graphics(_) => SectionId::Graphics,
            Self::Storage(_) => SectionId::Storage,
            Self::Motherboard(_) => SectionId::Motherboard,
            Self::Network(_) => SectionId::Network,
            Self::Devices(_) => SectionId::Devices,
            Self::Os(_) => SectionId::Os,
        }
    }

    pub fn all_missing(id: SectionId, reason: MissingReason, source: &str) -> Facts {
        match id {
            SectionId::Cpu => Self::Cpu(CpuFacts::all_missing(reason, source)),
            SectionId::Memory => Self::Memory(MemoryFacts::all_missing(reason, source)),
            SectionId::Graphics => Self::Graphics(GraphicsFacts::all_missing(reason, source)),
            SectionId::Storage => Self::Storage(StorageFacts::all_missing(reason, source)),
            SectionId::Motherboard => Self::Motherboard(BoardFacts::all_missing(reason, source)),
            SectionId::Network => Self::Network(NetworkFacts::all_missing(reason, source)),
            SectionId::Devices => Self::Devices(DeviceFacts::all_missing(reason, source)),
            SectionId::Os => Self::Os(OsFacts::all_missing(reason, source)),
        }
    }
}
