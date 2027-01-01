use super::Unread;
use crate::facts::*;
use crate::platforms::parse::smbios::{self, Smbios};
use windows::Win32::System::SystemInformation::{
    GetSystemFirmwareTable, GlobalMemoryStatusEx, MEMORYSTATUSEX, RSMB,
};

const SOURCE: &str = "SMBIOS";

pub fn read_board() -> BoardFacts {
    match smbios() {
        Ok(found) => found.board,
        Err(e) => BoardFacts {
            vendor: e.reading(SOURCE),
            product: e.reading(SOURCE),
            bios_version: e.reading(SOURCE),
            bios_date: e.reading(SOURCE),
            board_serial: e.reading(SOURCE),
            system_serial: e.reading(SOURCE),
        },
    }
}

pub fn read_memory() -> MemoryFacts {
    let (slots, soldered_bytes) = match smbios() {
        Ok(found) => (found.slots, found.soldered),
        Err(e) => (e.reading(SOURCE), e.reading(SOURCE)),
    };
    MemoryFacts {
        usable_bytes: usable(),
        soldered_bytes,
        slots,
    }
}

fn usable() -> Reading<u64> {
    const SOURCE: &str = "GlobalMemoryStatusEx";
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure is ours and says its own size.
    match unsafe { GlobalMemoryStatusEx(&mut status) } {
        Ok(()) => Reading::found(status.ullTotalPhys, SOURCE),
        Err(e) => Unread::from(e).reading(SOURCE),
    }
}

fn smbios() -> Result<Smbios, Unread> {
    // SAFETY: Windows writes at most the length of the slice it is given.
    let raw = unsafe {
        let size = GetSystemFirmwareTable(RSMB, 0, None) as usize;
        let mut raw = vec![0u8; size];
        let written = GetSystemFirmwareTable(RSMB, 0, Some(&mut raw)) as usize;
        raw.truncate(written.min(size));
        raw
    };
    let table = table(&raw).ok_or_else(|| Unread::failed("No firmware table"))?;
    Ok(smbios::parse(table, SOURCE))
}

/// Windows puts eight bytes in front: version details, then the length.
fn table(raw: &[u8]) -> Option<&[u8]> {
    let length = raw.get(4..8)?.try_into().ok()?;
    let length = u32::from_le_bytes(length) as usize;
    raw.get(8..)?.get(..length)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_is_checked_before_the_table_is_used() {
        assert_eq!(
            table(&[0, 3, 2, 0, 2, 0, 0, 0, 7, 8, 9]),
            Some(&[7u8, 8][..])
        );
        assert_eq!(table(&[0, 3, 2, 0, 9, 0, 0, 0, 7, 8]), None);
        assert_eq!(table(&[0, 3]), None);
    }
}
