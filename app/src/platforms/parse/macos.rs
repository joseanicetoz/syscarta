//! JSON from `system_profiler`.

use crate::facts::*;
use serde_json::Value;

fn entries(text: &str, kind: &str) -> Result<Vec<Value>, String> {
    let json: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    match json.get(kind).and_then(Value::as_array) {
        Some(list) => Ok(list.clone()),
        None => Err(format!("No {kind} entry")),
    }
}

fn text(v: &Value, key: &str) -> Option<String> {
    let s = v.get(key)?.as_str()?.trim();
    (!s.is_empty()).then(|| s.to_string())
}

pub fn hardware(json: &str, source: &str) -> BoardFacts {
    let entry = match entries(json, "SPHardwareDataType") {
        Ok(list) => list.into_iter().next().unwrap_or_default(),
        Err(_) => return BoardFacts::all_missing(MissingReason::Failed, source),
    };
    let product = match (text(&entry, "machine_name"), text(&entry, "machine_model")) {
        (Some(name), Some(model)) => Some(format!("{name} ({model})")),
        (name, model) => name.or(model),
    };
    BoardFacts {
        product: Reading::from_option(product, source),
        bios_version: Reading::from_option(text(&entry, "boot_rom_version"), source),
        system_serial: Reading::from_option(text(&entry, "serial_number"), source),
        ..BoardFacts::all_missing(MissingReason::NotPresent, source)
    }
}

pub fn displays(json: &str, source: &str) -> GraphicsFacts {
    let list = match entries(json, "SPDisplaysDataType") {
        Ok(list) => list,
        Err(e) => {
            return GraphicsFacts {
                adapters: Reading::failed(source, e.clone()),
                displays: Reading::failed(source, e),
            }
        }
    };
    let adapters = list
        .iter()
        .map(|a| Adapter {
            name: Reading::from_option(text(a, "sppci_model").or_else(|| text(a, "_name")), source),
            // Absent on Apple Silicon, where memory is shared.
            vram_bytes: Reading::from_option(
                text(a, "spdisplays_vram").and_then(|v| size(&v)),
                source,
            ),
            driver: Reading::missing(MissingReason::NotPresent, source),
        })
        .collect();
    let displays = list
        .iter()
        .filter_map(|a| a.get("spdisplays_ndrvs")?.as_array())
        .flatten()
        .map(|d| Display {
            name: Reading::from_option(text(d, "_name"), source),
            resolution: Reading::from_option(
                text(d, "_spdisplays_pixels").and_then(|v| pixels(&v)),
                source,
            ),
            refresh_hz: Reading::from_option(
                text(d, "_spdisplays_resolution").and_then(|v| refresh(&v)),
                source,
            ),
        })
        .collect();
    GraphicsFacts {
        adapters: Reading::found(adapters, source),
        displays: Reading::found(displays, source),
    }
}

/// `8 GB` or `1536 MB`.
fn size(raw: &str) -> Option<u64> {
    let (amount, unit) = raw.split_once(' ')?;
    let shift = match unit {
        "GB" => 30,
        "MB" => 20,
        _ => return None,
    };
    Some(amount.parse::<u64>().ok()? << shift)
}

fn pixels(raw: &str) -> Option<(u32, u32)> {
    let (w, h) = raw.split_once(" x ")?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

fn refresh(raw: &str) -> Option<u32> {
    let hz = raw.split_once("@ ")?.1.trim_end_matches("Hz");
    hz.parse::<f64>().ok().map(|v| v.round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::MissingReason::*;

    #[test]
    fn reads_hardware() {
        let f = hardware(
            r#"{"SPHardwareDataType":[{"_name":"hardware_overview","machine_name":"MacBook Pro","machine_model":"Mac14,7","serial_number":"INVENTED1","boot_rom_version":"11881.1"}]}"#,
            "s",
        );
        assert_eq!(f.product.value().unwrap(), "MacBook Pro (Mac14,7)");
        assert_eq!(f.system_serial.value().unwrap(), "INVENTED1");
        assert_eq!(f.bios_version.value().unwrap(), "11881.1");
        assert_eq!(f.board_serial.reason(), Some(NotPresent));
    }

    #[test]
    fn reads_displays() {
        let f = displays(
            r#"{"SPDisplaysDataType":[{"sppci_model":"Example GPU","spdisplays_vram":"8 GB","spdisplays_ndrvs":[{"_name":"Color LCD","_spdisplays_pixels":"3024 x 1964","_spdisplays_resolution":"1512 x 982 @ 120.00Hz"}]}]}"#,
            "s",
        );
        let a = &f.adapters.value().unwrap()[0];
        assert_eq!(a.name.value().unwrap(), "Example GPU");
        assert_eq!(a.vram_bytes.value(), Some(&(8 << 30)));
        let d = &f.displays.value().unwrap()[0];
        assert_eq!(d.resolution.value(), Some(&(3024, 1964)));
        assert_eq!(d.refresh_hz.value(), Some(&120));
    }

    #[test]
    fn malformed_json_is_a_failure() {
        assert_eq!(hardware("{", "s").product.reason(), Some(Failed));
        assert_eq!(displays("[]", "s").adapters.reason(), Some(Failed));
    }
}
