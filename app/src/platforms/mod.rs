//! The only place that knows which operating system this is. Each backend
//! returns raw facts and nothing else.

mod common;
pub mod parse;

#[cfg(target_os = "linux")]
#[path = "linux/mod.rs"]
mod current;
#[cfg(target_os = "macos")]
#[path = "macos/mod.rs"]
mod current;
#[cfg(target_os = "windows")]
#[path = "windows/mod.rs"]
mod current;

use crate::model::PlatformInfo;
use crate::scan::Probe;

pub use common::{known_names, LoadSampler};

/// One probe for each section.
pub fn probes() -> Vec<Box<dyn Probe>> {
    current::probes()
}

pub fn backend_name() -> &'static str {
    current::BACKEND
}

pub fn platform_info() -> PlatformInfo {
    PlatformInfo {
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        backend: backend_name().into(),
    }
}

/// Lets a program built as a window write to the terminal it was started from.
/// Output sent to a file or another program is left alone.
pub fn use_terminal() {
    #[cfg(target_os = "windows")]
    current::use_terminal();
}

/// Answers the installer, which starts the program during its own steps.
/// Call first: the program ends here if the installer started it.
pub fn answer_installer() {
    #[cfg(target_os = "windows")]
    current::answer_installer();
}
