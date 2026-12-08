//! Bounded model-checking proofs (`cargo kani -p oly-engine`) for pure
//! parser timestamp bounds and binary table lookup safety.

use crate::data::t2s;
use crate::parsers::{parse_lrc_time, parse_ttml_time};

const MAX_LYRIC_TIME_MS: i64 = 31_536_000_000;

#[kani::proof]
#[kani::unwind(18)]
fn prove_lrc_time_parser_bounds_and_panic_free() {
    let bytes: [u8; 12] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    if let Ok(s) = std::str::from_utf8(&bytes[..len]) {
        if let Some(ms) = parse_lrc_time(s) {
            assert!(ms >= 0 && ms <= MAX_LYRIC_TIME_MS);
        }
    }
}

#[kani::proof]
#[kani::unwind(18)]
fn prove_ttml_time_parser_bounds_and_panic_free() {
    let bytes: [u8; 12] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    if let Ok(s) = std::str::from_utf8(&bytes[..len]) {
        if let Some(ms) = parse_ttml_time(s) {
            assert!(ms >= 0 && ms <= MAX_LYRIC_TIME_MS);
        }
    }
}

#[kani::proof]
#[kani::unwind(16)]
fn prove_t2s_lookup_panic_free() {
    let ch: char = kani::any();
    if let Some(mapped) = t2s::lookup(ch) {
        assert!((mapped as u32) <= 0xFFFF);
    }
}
