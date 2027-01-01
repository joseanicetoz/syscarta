//! The report: the only thing the interface and exports ever read.

use crate::facts::MissingReason;
use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 1;

/// Every section's ID and title, in the order shown.
pub const SECTIONS: [(&str, &str); 8] = [
    ("cpu", "Processor"),
    ("memory", "Memory"),
    ("graphics", "Graphics"),
    ("storage", "Storage"),
    ("motherboard", "Motherboard"),
    ("network", "Network"),
    ("devices", "Connected devices"),
    ("os", "System"),
];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct InventoryReport {
    pub schema_version: u32,
    pub generated_at: String,
    pub collector_version: String,
    pub platform: PlatformInfo,
    pub identity: Identity,
    pub sections: Vec<Section>,
    /// One reading taken during the scan.
    pub live_status: Vec<Field>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PlatformInfo {
    pub os: String,
    pub arch: String,
    pub backend: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Identity {
    pub hostname: String,
    pub machine_id: Option<String>,
    /// Names of the account in use. Kept only so they can be found and
    /// hidden in other text; never written out.
    #[serde(skip)]
    pub usernames: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Section {
    pub id: String,
    pub title: String,
    /// The part's real name, or the best short answer available.
    #[serde(default)]
    pub headline: String,
    #[serde(default)]
    pub detail: Option<String>,
    pub completeness: Completeness,
    pub items: Vec<Item>,
    /// What is missing and why, one sentence each.
    #[serde(default)]
    pub gaps: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Completeness {
    Complete,
    Partial,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Item {
    #[serde(default)]
    pub key: String,
    /// The key of the item this one belongs to, such as a volume's drive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub title: String,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Field {
    #[serde(default)]
    pub key: String,
    pub label: String,
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity: Option<Quantity>,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitivity: Option<Sensitivity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing: Option<MissingReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Quantity {
    pub amount: f64,
    pub unit: Unit,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Bytes,
    Hertz,
    BitsPerSecond,
    TransfersPerSecond,
    Percent,
    Celsius,
    Count,
    Seconds,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Sensitivity {
    ComputerName,
    Serial,
    MacAddress,
    IpAddress,
    /// Never shared, whatever the person chooses.
    AlwaysHidden,
}

impl Section {
    pub fn field(&self, item: &str, field: &str) -> Option<&Field> {
        self.items.iter().find(|i| i.key == item)?.field(field)
    }
}

impl Item {
    pub fn field(&self, key: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.key == key)
    }

    pub fn amount(&self, key: &str) -> Option<f64> {
        self.field(key)?.quantity.map(|q| q.amount)
    }
}

impl Field {
    /// The value, or a plain reason why there is none.
    pub fn shown(&self) -> String {
        match (&self.value, self.missing) {
            (Some(value), _) => value.clone(),
            (None, Some(MissingReason::NotPresent)) => "Not reported".into(),
            (None, Some(MissingReason::AccessDenied)) => {
                "Not read (needs administrator access)".into()
            }
            (None, Some(MissingReason::TimedOut)) => "Not read (took too long)".into(),
            (None, Some(MissingReason::NotSupported)) => {
                "Not read (this version cannot read it)".into()
            }
            (None, _) => "Could not be read".into(),
        }
    }
}
