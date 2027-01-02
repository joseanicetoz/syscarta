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

/// Groups volumes by the disk that holds them, and by nothing else: on a Mac
/// a volume's name says nothing about its disk.
pub fn drives(json: &str, source: &str) -> StorageFacts {
    let list = match entries(json, "SPStorageDataType") {
        Ok(list) => list,
        Err(e) => {
            return StorageFacts {
                drives: Reading::failed(source, e),
            }
        }
    };
    let mut found: Vec<(String, Drive)> = Vec::new();
    for v in &list {
        let Some(mount) = text(v, "mount_point") else {
            continue;
        };
        // A file opened as a disk. macOS keeps several of its own open.
        let physical = v.get("physical_drive");
        if physical.and_then(|d| text(d, "protocol")).as_deref() == Some("Disk Image") {
            continue;
        }
        // Without a device there is nothing to group by, so it stands alone.
        let device = text(v, "bsd_name").unwrap_or_else(|| mount.clone());
        let disk = whole_disk(&device).to_string();
        let at = found.iter().position(|(d, _)| *d == disk);
        let at = at.unwrap_or_else(|| {
            found.push((disk.clone(), drive(v, &disk, source)));
            found.len() - 1
        });
        let Reading::Found { value: volumes, .. } = &mut found[at].1.volumes else {
            continue;
        };
        let file_system = text(v, "file_system");
        // APFS volumes on one disk share its space, so it is listed once.
        let apfs = |name: Option<&String>| name.is_some_and(|n| n.contains("APFS"));
        let shared = volumes
            .iter_mut()
            .find(|o| apfs(file_system.as_ref()) && apfs(o.file_system.value()));
        if let Some(shared) = shared {
            shared.mount += ", ";
            shared.mount += &mount;
            continue;
        }
        let bytes = |key: &str| Reading::from_option(v.get(key).and_then(Value::as_u64), source);
        volumes.push(Volume {
            mount,
            file_system: Reading::from_option(file_system, source),
            total_bytes: bytes("size_in_bytes"),
            free_bytes: bytes("free_space_in_bytes"),
        });
    }
    StorageFacts {
        drives: Reading::found(found.into_iter().map(|(_, d)| d).collect(), source),
    }
}

fn drive(volume: &Value, disk: &str, source: &str) -> Drive {
    let about = |key: &str| text(volume.get("physical_drive")?, key);
    let media = about("medium_type").and_then(|m| match m.as_str() {
        "ssd" => Some("SSD".to_string()),
        "rotational" => Some("Hard drive".to_string()),
        _ => None,
    });
    Drive {
        name: Reading::found(about("device_name").unwrap_or_else(|| disk.into()), source),
        bus: Reading::from_option(about("protocol"), source),
        media: Reading::from_option(media, source),
        volumes: Reading::found(Vec::new(), source),
        ..Drive::all_missing(MissingReason::NotSupported, source)
    }
}

/// `disk3s1s1` is part of `disk3`.
fn whole_disk(device: &str) -> &str {
    let Some(rest) = device.strip_prefix("disk") else {
        return device;
    };
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    &device[..4 + digits]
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
    fn volumes_belong_to_their_disk_and_share_its_space() {
        let f = drives(
            r#"{"SPStorageDataType":[
            {"_name":"Macintosh HD","bsd_name":"disk3s1s1","file_system":"APFS","free_space_in_bytes":400,"size_in_bytes":1000,"mount_point":"/","physical_drive":{"device_name":"Example SSD","medium_type":"ssd","protocol":"Apple Fabric"}},
            {"_name":"Data","bsd_name":"disk3s5","file_system":"APFS","free_space_in_bytes":400,"size_in_bytes":1000,"mount_point":"/System/Volumes/Data","physical_drive":{"device_name":"Example SSD","medium_type":"ssd","protocol":"Apple Fabric"}},
            {"_name":"Stick","bsd_name":"disk4s1","file_system":"ExFAT","free_space_in_bytes":10,"size_in_bytes":50,"mount_point":"/Volumes/Stick","physical_drive":{"device_name":"Example Stick","protocol":"USB"}},
            {"_name":"Asset","bsd_name":"disk5s1","file_system":"Case-sensitive APFS","free_space_in_bytes":1,"size_in_bytes":5,"mount_point":"/System/Library/Asset","physical_drive":{"device_name":"Disk Image","protocol":"Disk Image"}}]}"#,
            "s",
        );
        let d = f.drives.value().unwrap();
        assert_eq!(d.len(), 2, "a disk image is not a drive");
        assert_eq!(d[0].name.value().unwrap(), "Example SSD");
        assert_eq!(d[0].media.value().unwrap(), "SSD");
        let volumes = d[0].volumes.value().unwrap();
        assert_eq!(volumes.len(), 1);
        assert_eq!(volumes[0].mount, "/, /System/Volumes/Data");
        assert_eq!(volumes[0].free_bytes.value(), Some(&400));
        assert_eq!(d[1].bus.value().unwrap(), "USB");
        assert_eq!(d[1].volumes.value().unwrap()[0].mount, "/Volumes/Stick");
    }

    #[test]
    fn malformed_json_is_a_failure() {
        assert_eq!(drives("{}", "s").drives.reason(), Some(Failed));
        assert_eq!(hardware("{", "s").product.reason(), Some(Failed));
        assert_eq!(displays("[]", "s").adapters.reason(), Some(Failed));
    }
}
