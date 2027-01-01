use super::{connect, rows, trimmed, Unread};
use crate::facts::*;
use serde::Deserialize;

const DISK: &str = "WMI MSFT_PhysicalDisk";
const VOLUME: &str = "WMI MSFT_Volume";
const POOL: &str = "WMI MSFT_Disk";

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct DiskRow {
    DeviceId: Option<String>,
    FriendlyName: Option<String>,
    BusType: Option<u16>,
    MediaType: Option<u16>,
    Size: Option<u64>,
    SerialNumber: Option<String>,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct PartitionRow {
    DiskNumber: Option<u32>,
    DriveLetter: Option<String>,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct VolumeRow {
    DriveLetter: Option<String>,
    FileSystem: Option<String>,
    Size: Option<u64>,
    SizeRemaining: Option<u64>,
}

/// A disk as Windows sees it, which for a storage pool is not a real drive.
#[derive(Deserialize)]
#[allow(non_snake_case)]
struct PoolRow {
    Number: Option<u32>,
    FriendlyName: Option<String>,
    BusType: Option<u16>,
}

struct Rows {
    disks: Vec<DiskRow>,
    partitions: Result<Vec<PartitionRow>, Unread>,
    volumes: Result<Vec<VolumeRow>, Unread>,
    pools: Result<Vec<PoolRow>, Unread>,
}

pub fn read() -> StorageFacts {
    let read = || {
        let wmi = connect("ROOT\\Microsoft\\Windows\\Storage")?;
        Ok(Rows {
            disks: rows(
                &wmi,
                "SELECT DeviceId, FriendlyName, BusType, MediaType, Size, SerialNumber \
                 FROM MSFT_PhysicalDisk",
            )?,
            partitions: rows(&wmi, "SELECT DiskNumber, DriveLetter FROM MSFT_Partition"),
            volumes: rows(
                &wmi,
                "SELECT DriveLetter, FileSystem, Size, SizeRemaining FROM MSFT_Volume",
            ),
            pools: rows(&wmi, "SELECT Number, FriendlyName, BusType FROM MSFT_Disk"),
        })
    };
    match read() {
        Ok(rows) => to_facts(rows),
        Err(e) => StorageFacts {
            drives: Unread::reading(&e, DISK),
        },
    }
}

fn to_facts(rows: Rows) -> StorageFacts {
    let mut disks: Vec<(Option<u32>, DiskRow)> = rows
        .disks
        .into_iter()
        // A card reader with no card reports no size.
        .filter(|d| d.Size.is_some_and(|s| s > 0))
        .map(|d| (d.DeviceId.as_deref().and_then(|id| id.parse().ok()), d))
        .collect();
    disks.sort_by_key(|(number, _)| number.unwrap_or(u32::MAX));

    let on_disk = |number: Option<u32>| match &rows.partitions {
        Ok(parts) => {
            let mut letters: Vec<char> = parts
                .iter()
                .filter(|p| p.DiskNumber.is_some() && p.DiskNumber == number)
                .filter_map(|p| letter(&p.DriveLetter))
                .collect();
            letters.sort_unstable();
            letters.dedup();
            let volumes = letters.into_iter().map(|l| volume(l, &rows.volumes));
            Reading::found(volumes.collect(), VOLUME)
        }
        Err(e) => e.reading("WMI MSFT_Partition"),
    };

    let mut drives: Vec<Drive> = disks
        .iter()
        .map(|(number, d)| Drive {
            name: Reading::from_option(trimmed(d.FriendlyName.clone()), DISK),
            bus: Reading::from_option(d.BusType.and_then(bus), DISK),
            media: Reading::from_option(d.MediaType.and_then(media), DISK),
            size_bytes: Reading::from_option(d.Size, DISK),
            serial: Reading::from_option(d.SerialNumber.as_deref().and_then(serial), DISK),
            volumes: on_disk(*number),
        })
        .collect();

    // Volumes on a storage pool belong to no single drive. List the pool, but
    // without a size, since its space is already counted by its drives.
    for pool in rows.pools.iter().flatten() {
        if disks.iter().any(|(number, _)| *number == pool.Number) {
            continue;
        }
        let volumes = on_disk(pool.Number);
        if volumes.value().is_some_and(|v| !v.is_empty()) {
            drives.push(Drive {
                name: Reading::from_option(trimmed(pool.FriendlyName.clone()), POOL),
                bus: Reading::from_option(pool.BusType.and_then(bus), POOL),
                volumes,
                ..Drive::all_missing(MissingReason::NotPresent, POOL)
            });
        }
    }
    StorageFacts {
        drives: Reading::found(drives, DISK),
    }
}

/// A partition without a letter reports a NUL character.
fn letter(text: &Option<String>) -> Option<char> {
    text.as_ref()?
        .chars()
        .next()
        .filter(char::is_ascii_alphabetic)
}

fn volume(name: char, volumes: &Result<Vec<VolumeRow>, Unread>) -> Volume {
    let mount = format!("{name}:");
    match volumes {
        Ok(rows) => {
            let row = rows.iter().find(|v| letter(&v.DriveLetter) == Some(name));
            // A locked volume reports a size of zero.
            let total = row.and_then(|v| v.Size).filter(|s| *s > 0);
            let free = total.and(row.and_then(|v| v.SizeRemaining));
            Volume {
                mount,
                file_system: Reading::from_option(
                    row.and_then(|v| trimmed(v.FileSystem.clone())),
                    VOLUME,
                ),
                total_bytes: Reading::from_option(total, VOLUME),
                free_bytes: Reading::from_option(free, VOLUME),
            }
        }
        Err(e) => Volume {
            mount,
            file_system: e.reading(VOLUME),
            total_bytes: e.reading(VOLUME),
            free_bytes: e.reading(VOLUME),
        },
    }
}

fn serial(raw: &str) -> Option<String> {
    trimmed(Some(raw.trim().trim_end_matches('.').to_string()))
}

fn bus(code: u16) -> Option<String> {
    let name = match code {
        1 => "SCSI",
        3 => "ATA",
        7 => "USB",
        8 => "RAID",
        9 => "iSCSI",
        10 => "SAS",
        11 => "SATA",
        12 => "SD card",
        13 => "MMC",
        14 | 15 => "Virtual",
        16 => "Storage pool",
        17 => "NVMe",
        _ => return None,
    };
    Some(name.into())
}

fn media(code: u16) -> Option<String> {
    let name = match code {
        3 => "Hard drive",
        4 => "SSD",
        5 => "Storage-class memory",
        _ => return None,
    };
    Some(name.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(id: &str, name: &str, size: u64) -> DiskRow {
        DiskRow {
            DeviceId: Some(id.into()),
            FriendlyName: Some(name.into()),
            BusType: Some(17),
            MediaType: Some(4),
            Size: Some(size),
            SerialNumber: Some(" INVENTED_1. ".into()),
        }
    }

    fn part(disk: u32, letter: char) -> PartitionRow {
        PartitionRow {
            DiskNumber: Some(disk),
            DriveLetter: Some(letter.into()),
        }
    }

    fn volume(letter: char) -> VolumeRow {
        VolumeRow {
            DriveLetter: Some(letter.into()),
            FileSystem: Some("NTFS".into()),
            Size: Some(1000),
            SizeRemaining: Some(400),
        }
    }

    fn drives(rows: Rows) -> Vec<Drive> {
        to_facts(rows).drives.value().unwrap().clone()
    }

    fn mounts(d: &Drive) -> Vec<&str> {
        let volumes = d.volumes.value().unwrap();
        volumes.iter().map(|v| v.mount.as_str()).collect()
    }

    #[test]
    fn drives_join_their_volumes() {
        let d = drives(Rows {
            disks: vec![disk("1", "B", 10), disk("0", "A", 20)],
            partitions: Ok(vec![part(0, 'C'), part(1, 'D'), part(0, '\0')]),
            volumes: Ok(vec![volume('C'), volume('D')]),
            pools: Ok(vec![]),
        });
        assert_eq!(d[0].name.value().unwrap(), "A", "in disk order");
        assert_eq!(mounts(&d[0]), ["C:"]);
        assert_eq!(mounts(&d[1]), ["D:"]);
        let c = &d[0].volumes.value().unwrap()[0];
        assert_eq!(c.free_bytes.value(), Some(&400));
        assert_eq!(d[0].bus.value().unwrap(), "NVMe");
        assert_eq!(d[0].media.value().unwrap(), "SSD");
        assert_eq!(d[0].serial.value().unwrap(), "INVENTED_1");
    }

    #[test]
    fn drive_without_letters_has_no_volumes() {
        let d = drives(Rows {
            disks: vec![disk("0", "A", 20)],
            partitions: Ok(vec![part(0, '\0')]),
            volumes: Ok(vec![]),
            pools: Ok(vec![]),
        });
        assert!(mounts(&d[0]).is_empty());
    }

    #[test]
    fn empty_card_reader_is_left_out() {
        let mut empty = disk("1", "Reader", 0);
        let none = disk("2", "Reader", 0);
        empty.Size = None;
        let d = drives(Rows {
            disks: vec![disk("0", "A", 20), empty, none],
            partitions: Ok(vec![]),
            volumes: Ok(vec![]),
            pools: Ok(vec![]),
        });
        assert_eq!(d.len(), 1);
    }

    #[test]
    fn volumes_on_a_storage_pool_are_not_lost() {
        let d = drives(Rows {
            disks: vec![disk("0", "A", 20)],
            partitions: Ok(vec![part(5, 'E')]),
            volumes: Ok(vec![volume('E')]),
            pools: Ok(vec![PoolRow {
                Number: Some(5),
                FriendlyName: Some("Pool".into()),
                BusType: Some(16),
            }]),
        });
        assert_eq!(d[1].name.value().unwrap(), "Pool");
        assert_eq!(mounts(&d[1]), ["E:"]);
        assert!(d[1].size_bytes.value().is_none(), "not counted twice");
    }

    #[test]
    fn unreadable_partitions_are_not_an_empty_drive() {
        let d = drives(Rows {
            disks: vec![disk("0", "A", 20)],
            partitions: Err(Unread::denied()),
            volumes: Ok(vec![]),
            pools: Ok(vec![]),
        });
        assert_eq!(d[0].volumes.reason(), Some(MissingReason::AccessDenied));
    }
}
