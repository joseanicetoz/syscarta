//! Windows, as a normal user. Each file reads its rows, then turns them into
//! facts with a plain function that tests can call.

mod cpu;
mod devices;
mod firmware;
mod graphics;
mod network;
mod os;
mod storage;

use crate::facts::*;
use crate::scan::Probe;
use serde::de::DeserializeOwned;
use wmi::{COMLibrary, WMIConnection, WMIError};

pub const BACKEND: &str = "Windows WMI, DXGI and firmware tables";

pub fn probes() -> Vec<Probe> {
    vec![
        Probe::new(SectionId::Cpu, |_| Facts::Cpu(cpu::read())),
        Probe::new(
            SectionId::Memory,
            |_| Facts::Memory(firmware::read_memory()),
        ),
        Probe::new(SectionId::Graphics, |_| Facts::Graphics(graphics::read())),
        Probe::new(SectionId::Storage, |_| Facts::Storage(storage::read())),
        Probe::new(SectionId::Motherboard, |_| {
            Facts::Motherboard(firmware::read_board())
        }),
        Probe::new(SectionId::Network, |_| Facts::Network(network::read())),
        Probe::new(SectionId::Devices, |_| Facts::Devices(devices::read())),
        Probe::new(SectionId::Os, |_| Facts::Os(os::read())),
    ]
}

pub fn answer_installer() {
    // Nothing looks for updates, so there must be none to put in place.
    velopack::VelopackApp::build()
        .set_auto_apply_on_startup(false)
        .run();
}

pub fn use_terminal() {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    // Fails when there is no terminal, or it is in use already. Both are fine.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// Why a whole source could not be read.
#[derive(Debug, Clone)]
struct Unread {
    reason: MissingReason,
    detail: String,
}

impl Unread {
    fn failed(detail: impl Into<String>) -> Self {
        Self {
            reason: MissingReason::Failed,
            detail: detail.into(),
        }
    }

    #[cfg(test)]
    fn denied() -> Self {
        Self {
            reason: MissingReason::AccessDenied,
            detail: "denied".into(),
        }
    }

    fn reading<T>(&self, source: &str) -> Reading<T> {
        Reading::Missing {
            reason: self.reason,
            source: source.into(),
            detail: Some(self.detail.clone()),
        }
    }
}

impl From<WMIError> for Unread {
    fn from(error: WMIError) -> Self {
        const WBEM_E_ACCESS_DENIED: i32 = 0x8004_1003_u32 as i32;
        const E_ACCESSDENIED: i32 = 0x8007_0005_u32 as i32;
        let denied = matches!(
            error,
            WMIError::HResultError {
                hres: WBEM_E_ACCESS_DENIED | E_ACCESSDENIED
            }
        );
        Self {
            reason: if denied {
                MissingReason::AccessDenied
            } else {
                MissingReason::Failed
            },
            detail: error.to_string(),
        }
    }
}

impl From<windows::core::Error> for Unread {
    fn from(error: windows::core::Error) -> Self {
        WMIError::HResultError {
            hres: error.code().0,
        }
        .into()
    }
}

/// A connection for the current thread, which also sets up COM on it.
fn connect(namespace: &str) -> Result<WMIConnection, Unread> {
    let com = COMLibrary::new()?;
    Ok(WMIConnection::with_namespace_path(namespace, com)?)
}

fn rows<T: DeserializeOwned>(wmi: &WMIConnection, query: &str) -> Result<Vec<T>, Unread> {
    Ok(wmi.raw_query(query)?)
}

/// Text up to the first NUL.
fn wide(text: &[u16]) -> String {
    let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end]).trim().to_string()
}

fn trimmed(text: Option<String>) -> Option<String> {
    text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}
