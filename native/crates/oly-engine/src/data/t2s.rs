//! Compact zero-relocation Traditional → Simplified lookup table (`t2s.bin`).
//!
//! Binary layout (little-endian, BMP-only):
//! - `[0..4]`: `count: u32` (number of strictly sorted pairs)
//! - `[4..4 + count*2]`: sorted traditional code points `[u16; count]`
//! - `[4 + count*2..4 + count*4]`: simplified code points `[u16; count]`

const BLOB: &[u8] = include_bytes!("t2s.bin");

#[inline]
fn read_u16(offset: usize) -> u16 {
    u16::from_le_bytes([BLOB[offset], BLOB[offset + 1]])
}

/// Number of entries in the compiled table.
pub fn len() -> usize {
    u32::from_le_bytes([BLOB[0], BLOB[1], BLOB[2], BLOB[3]]) as usize
}

/// Binary-search `ch` in `t2s.bin`, returning its simplified form when mapped.
#[inline]
pub fn lookup(ch: char) -> Option<char> {
    let target = u16::try_from(ch as u32).ok()?;
    let count = len();
    let mut lo = 0usize;
    let mut hi = count;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let cp = read_u16(4 + mid * 2);
        match cp.cmp(&target) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => {
                let simp = read_u16(4 + count * 2 + mid * 2);
                return char::from_u32(simp as u32);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_strictly_sorted_and_maps_common_traditional_hanzi() {
        let n = len();
        assert_eq!(n, 2_966);
        assert_eq!(BLOB.len(), 4 + n * 4);
        let mut prev = 0u16;
        for i in 0..n {
            let cp = read_u16(4 + i * 2);
            assert!(cp > prev, "t2s.bin not strictly sorted at {i}");
            let simp = read_u16(4 + n * 2 + i * 2);
            assert!(char::from_u32(simp as u32).is_some());
            prev = cp;
        }
        assert_eq!(lookup('懷'), Some('怀'));
        assert_eq!(lookup('傑'), Some('杰'));
        assert_eq!(lookup('來'), Some('来'));
        assert_eq!(lookup('A'), None);
    }
}
