use super::devices::{self, DeviceRow};
use super::{connect, rows, trimmed, wide, Unread};
use crate::facts::*;
use serde::Deserialize;
use windows::core::PCWSTR;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayDevicesW, EnumDisplaySettingsW, DEVMODEW, DISPLAY_DEVICEW, DISPLAY_DEVICE_ACTIVE,
    DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, ENUM_CURRENT_SETTINGS,
};
use windows::Win32::UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME;

const DXGI: &str = "DXGI";
const DRIVER: &str = "Windows device list";
const SETTINGS: &str = "EnumDisplaySettings";
const MONITOR: &str = "WMI WmiMonitorID";

struct AdapterRow {
    name: String,
    vendor: u32,
    device: u32,
    software: bool,
    vram: u64,
    luid: i64,
}

struct DisplayRow {
    path: String,
    width: u32,
    height: u32,
    hertz: u32,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct MonitorRow {
    InstanceName: Option<String>,
    UserFriendlyName: Option<Vec<u16>>,
}

struct Rows {
    cards: Result<Vec<AdapterRow>, Unread>,
    /// Display devices plugged in now. Asking WMI for these takes seconds.
    installed: Result<Vec<DeviceRow>, Unread>,
    displays: Vec<DisplayRow>,
    names: Result<Vec<MonitorRow>, Unread>,
}

pub fn read() -> GraphicsFacts {
    to_facts(Rows {
        cards: cards().map_err(Unread::from),
        installed: devices::display_devices(),
        displays: displays(),
        names: connect("ROOT\\WMI").and_then(|wmi| {
            rows(
                &wmi,
                "SELECT InstanceName, UserFriendlyName FROM WmiMonitorID",
            )
        }),
    })
}

fn to_facts(rows: Rows) -> GraphicsFacts {
    GraphicsFacts {
        adapters: match rows.cards {
            Ok(cards) => Reading::found(adapters(cards, &rows.installed), DXGI),
            Err(e) => e.reading(DXGI),
        },
        displays: Reading::found(
            rows.displays
                .into_iter()
                .map(|d| display(d, &rows.names))
                .collect(),
            SETTINGS,
        ),
    }
}

fn adapters(cards: Vec<AdapterRow>, installed: &Result<Vec<DeviceRow>, Unread>) -> Vec<Adapter> {
    let mut seen: Vec<(i64, u32, u32)> = Vec::new();
    let mut found = Vec::new();
    for card in cards {
        let model = (card.vendor, card.device);
        let basic_render_driver = model == (0x1414, 0x8C);
        if card.software || basic_render_driver || seen.iter().any(|s| s.0 == card.luid) {
            continue;
        }
        let id = format!(r"PCI\VEN_{:04X}&DEV_{:04X}", card.vendor, card.device);
        let devices: Vec<&DeviceRow> = installed
            .iter()
            .flatten()
            .filter(|d| d.id.to_ascii_uppercase().starts_with(&id))
            .collect();
        // Virtual displays make DXGI repeat a card, so never list more of a
        // model than are installed.
        let listed = seen.iter().filter(|s| (s.1, s.2) == model).count();
        if !devices.is_empty() && listed >= devices.len() {
            continue;
        }
        seen.push((card.luid, card.vendor, card.device));
        found.push(Adapter {
            vram_bytes: Reading::from_option(Some(card.vram).filter(|v| *v > 0), DXGI),
            name: Reading::from_option(trimmed(Some(card.name)), DXGI),
            driver: match installed {
                Ok(_) => Reading::from_option(
                    devices.first().and_then(|d| d.driver_version.clone()),
                    DRIVER,
                ),
                Err(e) => e.reading(DRIVER),
            },
        });
    }
    found
}

fn display(row: DisplayRow, names: &Result<Vec<MonitorRow>, Unread>) -> Display {
    let instance = instance_name(&row.path);
    let name = match names {
        Ok(rows) => {
            let own = rows.iter().find(|m| {
                let full = m.InstanceName.as_deref().unwrap_or_default();
                let id = full.rsplit_once('_').map_or(full, |(id, _)| id);
                id.eq_ignore_ascii_case(&instance)
            });
            let text = own.and_then(|m| m.UserFriendlyName.as_deref()).map(wide);
            Reading::from_option(trimmed(text), MONITOR)
        }
        Err(e) => e.reading(MONITOR),
    };
    let size = (row.width > 0 && row.height > 0).then_some((row.width, row.height));
    Display {
        name,
        resolution: Reading::from_option(size, SETTINGS),
        // Windows uses 0 and 1 for "whatever the hardware default is".
        refresh_hz: Reading::from_option(Some(row.hertz).filter(|v| *v > 1), SETTINGS),
    }
}

/// `\\?\DISPLAY#ABC#5&1#{guid}` names the same device as `DISPLAY\ABC\5&1`.
fn instance_name(path: &str) -> String {
    let path = path.trim_start_matches(r"\\?\");
    let path = path.split_once("#{").map_or(path, |(id, _)| id);
    path.replace('#', "\\")
}

fn cards() -> windows::core::Result<Vec<AdapterRow>> {
    let mut found = Vec::new();
    // SAFETY: plain COM calls on interfaces that this function owns.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        for index in 0.. {
            let adapter = match factory.EnumAdapters1(index) {
                Ok(adapter) => adapter,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(e) => return Err(e),
            };
            let d = adapter.GetDesc1()?;
            found.push(AdapterRow {
                name: wide(&d.Description),
                vendor: d.VendorId,
                device: d.DeviceId,
                software: d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
                vram: d.DedicatedVideoMemory as u64,
                luid: i64::from(d.AdapterLuid.HighPart) << 32 | i64::from(d.AdapterLuid.LowPart),
            });
        }
    }
    Ok(found)
}

fn displays() -> Vec<DisplayRow> {
    let device = |parent: PCWSTR, index: u32, flags: u32| {
        let mut d = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure is ours and says its own size; `parent` is
        // null or a NUL-terminated name that outlives the call.
        unsafe { EnumDisplayDevicesW(parent, index, &mut d, flags) }
            .as_bool()
            .then_some(d)
    };
    let mut found = Vec::new();
    for output in (0..).map_while(|i| device(PCWSTR::null(), i, 0)) {
        if !output
            .StateFlags
            .contains(DISPLAY_DEVICE_ATTACHED_TO_DESKTOP)
        {
            continue;
        }
        let name = PCWSTR(output.DeviceName.as_ptr());
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        // SAFETY: as above; on failure the mode stays zero, shown as missing.
        let _ = unsafe { EnumDisplaySettingsW(name, ENUM_CURRENT_SETTINGS, &mut mode) };
        for monitor in (0..).map_while(|i| device(name, i, EDD_GET_DEVICE_INTERFACE_NAME)) {
            if monitor.StateFlags.contains(DISPLAY_DEVICE_ACTIVE) {
                found.push(DisplayRow {
                    path: wide(&monitor.DeviceID),
                    width: mode.dmPelsWidth,
                    height: mode.dmPelsHeight,
                    hertz: mode.dmDisplayFrequency,
                });
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, vendor: u32, vram: u64, luid: i64) -> AdapterRow {
        AdapterRow {
            name: name.into(),
            vendor,
            device: 0x8C,
            software: false,
            vram,
            luid,
        }
    }

    fn rows(cards: Vec<AdapterRow>) -> Rows {
        Rows {
            cards: Ok(cards),
            installed: Ok(vec![DeviceRow {
                id: r"PCI\VEN_10DE&DEV_008C&SUBSYS_0\4&1".into(),
                driver_version: Some("1.2.3".into()),
                ..Default::default()
            }]),
            displays: vec![],
            names: Ok(vec![]),
        }
    }

    #[test]
    fn software_display_adapter_is_left_out() {
        let mut other = card("Software", 0x10DE, 1, 3);
        other.software = true;
        let f = to_facts(rows(vec![
            card("Example GPU", 0x10DE, 8 << 30, 1),
            card("Microsoft Basic Render Driver", 0x1414, 0, 2),
            other,
            card("Example GPU", 0x10DE, 8 << 30, 1),
        ]));
        let adapters = f.adapters.value().unwrap();
        assert_eq!(adapters.len(), 1);
        assert_eq!(adapters[0].driver.value().unwrap(), "1.2.3");
    }

    #[test]
    fn copies_made_for_virtual_displays_are_left_out() {
        // Each virtual display shows the real card again under a new LUID.
        let copies = (1..=3).map(|luid| card("Example GPU", 0x10DE, 1 << 30, luid));
        let f = to_facts(rows(copies.collect()));
        assert_eq!(f.adapters.value().unwrap().len(), 1);
    }

    #[test]
    fn two_identical_cards_are_both_shown() {
        let mut r = rows(vec![
            card("Example GPU", 0x10DE, 1 << 30, 1),
            card("Example GPU", 0x10DE, 1 << 30, 2),
        ]);
        let installed = r.installed.as_mut().unwrap();
        installed.push(installed[0].clone());
        assert_eq!(to_facts(r).adapters.value().unwrap().len(), 2);
    }

    #[test]
    fn displays_are_named_by_their_own_id() {
        let mut r = rows(vec![]);
        r.displays = vec![DisplayRow {
            path: r"\\?\DISPLAY#EXA0001#5&abc&0&UID1#{e6f07b5f}".into(),
            width: 2560,
            height: 1440,
            hertz: 1,
        }];
        r.names = Ok(vec![
            MonitorRow {
                InstanceName: Some(r"DISPLAY\EXA0002\5&abc&0&UID2_0".into()),
                UserFriendlyName: Some(vec![88, 0]),
            },
            MonitorRow {
                InstanceName: Some(r"DISPLAY\EXA0001\5&abc&0&UID1_0".into()),
                UserFriendlyName: Some("Example\0\0".encode_utf16().collect()),
            },
        ]);
        let f = to_facts(r);
        let d = &f.displays.value().unwrap()[0];
        assert_eq!(d.name.value().unwrap(), "Example");
        assert_eq!(d.resolution.value(), Some(&(2560, 1440)));
        assert_eq!(
            d.refresh_hz.reason(),
            Some(MissingReason::NotPresent),
            "1 means default"
        );
    }
}
