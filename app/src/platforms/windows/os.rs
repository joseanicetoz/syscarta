use super::wide;
use crate::facts::*;
use crate::platforms::common::SYSINFO;
use std::ffi::c_void;
use windows::core::{w, PCWSTR};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows::Win32::System::SystemInformation::GetTickCount64;

const SOURCE: &str = "Registry";

pub fn read() -> OsFacts {
    let build = text(w!("CurrentBuild"));
    let number = build.as_deref().and_then(|b| b.parse().ok()).unwrap_or(0);
    let name = text(w!("ProductName")).map(|n| product(&n, number));
    let full = build.map(|b| match number_value(w!("UBR")) {
        Some(update) => format!("{b}.{update}"),
        None => b,
    });
    // Windows 10 before 20H2 used the older name for the same thing.
    let version = text(w!("DisplayVersion")).or_else(|| text(w!("ReleaseId")));
    OsFacts {
        name: Reading::from_option(name, SOURCE),
        version: Reading::from_option(version, SOURCE),
        build: Reading::from_option(full, SOURCE),
        arch: Reading::found(std::env::consts::ARCH.into(), "std::env"),
        // SAFETY: takes no arguments and cannot fail.
        uptime_secs: Reading::found(unsafe { GetTickCount64() } / 1000, "GetTickCount64"),
        computer_name: Reading::from_option(
            sysinfo::System::host_name().filter(|n| !n.is_empty()),
            SYSINFO,
        ),
    }
}

/// The registry still says Windows 10 on Windows 11.
fn product(name: &str, build: u32) -> String {
    if build >= 22000 {
        name.replacen("Windows 10", "Windows 11", 1)
    } else {
        name.to_string()
    }
}

/// `size` is the size in bytes of the buffer behind `data`.
fn value(name: PCWSTR, kind: REG_ROUTINE_FLAGS, data: *mut c_void, mut size: u32) -> bool {
    // SAFETY: callers pass a buffer of `size` bytes, and Windows checks both
    // the size and the type before writing.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            name,
            kind,
            None,
            Some(data),
            Some(&mut size),
        )
    }
    .is_ok()
}

fn text(name: PCWSTR) -> Option<String> {
    let mut buffer = [0u16; 256];
    let size = size_of_val(&buffer) as u32;
    value(name, RRF_RT_REG_SZ, buffer.as_mut_ptr().cast(), size)
        .then(|| wide(&buffer))
        .filter(|t| !t.is_empty())
}

fn number_value(name: PCWSTR) -> Option<u32> {
    let mut number = 0u32;
    value(name, RRF_RT_REG_DWORD, (&raw mut number).cast(), 4).then_some(number)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_decides_between_windows_10_and_11() {
        assert_eq!(product("Windows 10 Pro", 22631), "Windows 11 Pro");
        assert_eq!(product("Windows 10 Pro", 19045), "Windows 10 Pro");
        assert_eq!(product("Windows Server 2022", 20348), "Windows Server 2022");
    }
}
