//! A compound file whose writer left its DIFAT chain without an end mark.

const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
const FREE: u32 = 0xFFFF_FFFF;
/// How many FAT sectors the header itself lists ([MS-CFB] 2.2).
const HEADER_ENTRIES: usize = 109;

fn read(bytes: &[u8], at: usize) -> Option<u32> {
    let word = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(word.try_into().ok()?))
}

/// Ends the DIFAT chain of a file whose last DIFAT sector names a next one past
/// the end of the file. The header says how many DIFAT and FAT sectors there
/// are: only a chain that has all of them is ended there, and what its last
/// sector lists past the last FAT sector is marked free. Every other file is
/// left as it is.
pub(crate) fn end_chain(bytes: &mut [u8]) {
    let _ = end_open_chain(bytes);
}

/// `None` where nothing is changed.
fn end_open_chain(bytes: &mut [u8]) -> Option<()> {
    let size = match bytes.get(30..32)? {
        [9, 0] => 512,
        [12, 0] => 4096,
        _ => return None,
    };
    let fat = read(bytes, 44)? as usize;
    let mut sector = read(bytes, 68)?;
    let count = read(bytes, 72)? as usize;
    if count == 0 || count > bytes.len() / size {
        return None;
    }
    let len = bytes.len();
    // Where a sector starts, for one the file holds whole.
    let start = |sector: u32| {
        let at = (sector as usize).checked_add(1)?.checked_mul(size)?;
        (at.checked_add(size)? <= len).then_some(at)
    };
    for _ in 1..count {
        sector = read(bytes, start(sector)? + size - 4)?;
    }
    let last = start(sector)?;
    let entries = size / 4 - 1;
    let used = fat.checked_sub(HEADER_ENTRIES + (count - 1) * entries)?;
    let next = read(bytes, last + size - 4)?;
    if used > entries || next >= END_OF_CHAIN || start(next).is_some() {
        return None;
    }
    for entry in used..entries {
        bytes[last + entry * 4..][..4].copy_from_slice(&FREE.to_le_bytes());
    }
    bytes[last + size - 4..][..4].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
    Some(())
}

#[cfg(test)]
mod tests {
    use super::end_chain;

    /// A header of 110 FAT sectors, whose DIFAT chain is one sector, the first.
    fn one_difat_sector(next: u32) -> Vec<u8> {
        let mut bytes = vec![0u8; 512 * 3];
        bytes[30] = 9;
        bytes[44..48].copy_from_slice(&110u32.to_le_bytes());
        bytes[72..76].copy_from_slice(&1u32.to_le_bytes());
        bytes[512..516].copy_from_slice(&1u32.to_le_bytes());
        bytes[1020..1024].copy_from_slice(&next.to_le_bytes());
        bytes
    }

    #[test]
    fn a_whole_chain_without_its_end_mark_is_ended() {
        let mut bytes = one_difat_sector(2);
        end_chain(&mut bytes);
        assert_eq!(bytes[512..516], 1u32.to_le_bytes());
        assert_eq!(bytes[516..520], [0xFF; 4]);
        assert_eq!(bytes[1020..1024], 0xFFFF_FFFEu32.to_le_bytes());
    }

    #[test]
    fn any_other_chain_is_left_as_it_is() {
        for next in [0xFFFF_FFFE, 0xFFFF_FFFF, 1] {
            let bytes = one_difat_sector(next);
            let mut read = bytes.clone();
            end_chain(&mut read);
            assert_eq!(read, bytes);
        }
        end_chain(&mut [0xD0, 0xCF, 0x11, 0xE0]);
    }
}
