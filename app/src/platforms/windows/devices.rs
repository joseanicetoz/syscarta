use super::{wide, Unread};
use crate::facts::*;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_BusReportedDeviceDesc, DEVPKEY_Device_DeviceDesc, DEVPKEY_Device_DriverVersion,
    DEVPKEY_Device_FriendlyName, DEVPKEY_Device_Service, DEVPROPTYPE, DEVPROP_TYPE_STRING,
};
use windows::Win32::Foundation::DEVPROPKEY;

const SOURCE: &str = "Windows device list";
const DISPLAYS: &str = "{4d36e968-e325-11ce-bfc1-08002be10318}";
const AUDIO_ENDPOINTS: &str = "{c166523c-fe0c-4a94-a586-f1a80cfbbf3e}";

#[derive(Default, Clone)]
pub struct DeviceRow {
    pub id: String,
    pub service: Option<String>,
    /// The name the device gives itself.
    pub reported: Option<String>,
    /// The name Windows gives it.
    pub name: Option<String>,
    pub driver_version: Option<String>,
}

pub fn read() -> DeviceFacts {
    let list = |filter: &str, kind: u32, names: fn(Vec<DeviceRow>) -> Vec<String>| match present(
        filter, kind, named,
    ) {
        Ok(rows) => Reading::found(names(rows), SOURCE),
        Err(e) => e.reading(SOURCE),
    };
    DeviceFacts {
        audio: list(AUDIO_ENDPOINTS, CM_GETIDLIST_FILTER_CLASS, |rows| {
            rows.into_iter().filter_map(|r| r.name).collect()
        }),
        usb: list("USB", CM_GETIDLIST_FILTER_ENUMERATOR, usb_names),
    }
}

pub fn display_devices() -> Result<Vec<DeviceRow>, Unread> {
    present(DISPLAYS, CM_GETIDLIST_FILTER_CLASS, |id, node| DeviceRow {
        id,
        // Not the names: some display drivers take seconds to give theirs.
        driver_version: property(node, &DEVPKEY_Device_DriverVersion),
        ..Default::default()
    })
}

fn usb_names(rows: Vec<DeviceRow>) -> Vec<String> {
    rows.into_iter()
        .filter(|r| {
            let service = r
                .service
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase();
            // `&MI_` marks one function of a device that is listed itself.
            !service.starts_with("usbhub") && !r.id.contains("ROOT_HUB") && !r.id.contains("&MI_")
        })
        .filter_map(|r| r.reported.or(r.name))
        .collect()
}

/// Devices that are plugged in now, not ones Windows merely remembers.
fn present(
    filter: &str,
    kind: u32,
    read: fn(String, u32) -> DeviceRow,
) -> Result<Vec<DeviceRow>, Unread> {
    let filter = HSTRING::from(filter);
    let flags = kind | CM_GETIDLIST_FILTER_PRESENT;
    let mut length = 0u32;
    // SAFETY: the filter is NUL-terminated and Windows writes at most the
    // length of the buffer it is given.
    let ids = unsafe {
        check(CM_Get_Device_ID_List_SizeW(&mut length, &filter, flags))?;
        // Room for a device plugged in between the two calls.
        let mut ids = vec![0u16; length as usize + 1024];
        check(CM_Get_Device_ID_ListW(&filter, &mut ids, flags))?;
        ids
    };
    Ok(ids
        .split(|c| *c == 0)
        .take_while(|id| !id.is_empty())
        .filter_map(|id| {
            let id = String::from_utf16_lossy(id);
            let mut node = 0u32;
            let name = HSTRING::from(&id);
            // SAFETY: the name is NUL-terminated and outlives the call.
            let found = unsafe {
                CM_Locate_DevNodeW(&mut node, PCWSTR(name.as_ptr()), CM_LOCATE_DEVNODE_NORMAL)
            };
            // Fails for a device unplugged a moment ago.
            (found == CR_SUCCESS).then(|| read(id, node))
        })
        .collect())
}

fn named(id: String, node: u32) -> DeviceRow {
    DeviceRow {
        id,
        service: property(node, &DEVPKEY_Device_Service),
        reported: property(node, &DEVPKEY_Device_BusReportedDeviceDesc),
        name: property(node, &DEVPKEY_Device_FriendlyName)
            .or_else(|| property(node, &DEVPKEY_Device_DeviceDesc)),
        driver_version: None,
    }
}

fn check(result: CONFIGRET) -> Result<(), Unread> {
    if result == CR_SUCCESS {
        Ok(())
    } else {
        Err(Unread::failed(format!(
            "Configuration Manager error {}",
            result.0
        )))
    }
}

fn property(node: u32, key: &DEVPROPKEY) -> Option<String> {
    let mut kind = DEVPROPTYPE::default();
    let mut text = [0u16; 512];
    let mut size = size_of_val(&text) as u32;
    // SAFETY: `size` is the buffer's true length in bytes.
    let result = unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            key,
            &mut kind,
            Some(text.as_mut_ptr().cast()),
            &mut size,
            0,
        )
    };
    (result == CR_SUCCESS && kind == DEVPROP_TYPE_STRING)
        .then(|| wide(&text))
        .filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, service: &str, reported: Option<&str>) -> DeviceRow {
        DeviceRow {
            id: id.into(),
            service: Some(service.into()),
            reported: reported.map(Into::into),
            name: Some("USB Composite Device".into()),
            driver_version: None,
        }
    }

    #[test]
    fn usb_hubs_and_child_interfaces_are_left_out() {
        let names = usb_names(vec![
            row(r"USB\ROOT_HUB30\4&1", "USBHUB3", None),
            row(r"USB\VID_0000&PID_0001\5&1", "usbhub", Some("Hub")),
            row(
                r"USB\VID_0000&PID_0002\X",
                "usbccgp",
                Some("Example Keyboard"),
            ),
            row(
                r"USB\VID_0000&PID_0002&MI_00\6&1",
                "HidUsb",
                Some("Example Keyboard"),
            ),
            row(r"USB\VID_0000&PID_0003\Y", "WinUSB", None),
        ]);
        assert_eq!(names, ["Example Keyboard", "USB Composite Device"]);
    }
}
