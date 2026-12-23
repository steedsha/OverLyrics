//! Compact zero-relocation Hanzi → Pinyin lookup table (`pinyin.bin`).
//!
//! Binary layout (all integers little-endian):
//! - `[0..4]`: `count: u32` (number of sorted entries)
//! - `[4..4 + count*4]`: sorted Unicode scalar values `[u32; count]`
//! - `[4 + count*4..4 + count*8]`: packed `(offset_u24 | (len_u8 << 24))`
//! - `[4 + count*8..]`: concatenated UTF-8/ASCII comma-separated readings

use std::io::Read;
use std::sync::OnceLock;

const BLOB_GZ: &[u8] = include_bytes!("pinyin.bin.gz");

fn blob() -> &'static [u8] {
    static DECODED: OnceLock<Vec<u8>> = OnceLock::new();
    DECODED.get_or_init(|| {
        let mut out = Vec::with_capacity(242 * 1024);
        flate2::read::GzDecoder::new(BLOB_GZ)
            .read_to_end(&mut out)
            .expect("valid bundled pinyin.bin.gz");
        out
    })
}

#[inline]
fn read_u32(offset: usize) -> u32 {
    let b = blob();
    u32::from_le_bytes([b[offset], b[offset + 1], b[offset + 2], b[offset + 3]])
}

/// Number of entries in the compiled table.
pub fn len() -> usize {
    read_u32(0) as usize
}

/// Binary-search `ch` in the packed table, returning its comma-separated
/// readings (e.g. `"le,liao"`) with zero heap allocation.
pub fn lookup(ch: char) -> Option<&'static str> {
    let count = len();
    let target = ch as u32;
    let mut lo = 0usize;
    let mut hi = count;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let cp = read_u32(4 + mid * 4);
        match cp.cmp(&target) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => {
                let meta = read_u32(4 + count * 4 + mid * 4);
                let str_off = (meta & 0x00FF_FFFF) as usize;
                let str_len = (meta >> 24) as usize;
                let base = 4 + count * 8 + str_off;
                return std::str::from_utf8(&blob()[base..base + str_len]).ok();
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted_and_covers_common_hanzi() {
        let n = len();
        assert_eq!(n, 20_788);
        let mut prev = 0u32;
        for i in 0..n {
            let cp = read_u32(4 + i * 4);
            assert!(cp > prev, "pinyin.bin not strictly sorted at {i}");
            prev = cp;
        }
        assert!(lookup('周').is_some_and(|s| s.contains("zhou")));
        assert!(lookup('杰').is_some_and(|s| s.contains("jie")));
        assert!(lookup('伦').is_some_and(|s| s.contains("lun")));
        assert!(lookup('A').is_none());
    }
}
