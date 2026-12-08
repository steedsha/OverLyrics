#![no_main]

use libfuzzer_sys::fuzz_target;
use oly_engine::parsers::{
    decode_lyric_bytes, parse_krc, parse_lrc, parse_lrc_time, parse_qrc, parse_ttml,
    parse_ttml_time, parse_yrc,
};

fuzz_target!(|data: &[u8]| {
    let decoded = decode_lyric_bytes(data);
    let _ = parse_lrc_time(&decoded);
    let _ = parse_ttml_time(&decoded);

    for lines in [
        parse_lrc(&decoded),
        parse_ttml(&decoded),
        parse_krc(&decoded),
        parse_yrc(&decoded),
        parse_qrc(&decoded),
    ] {
        for line in lines {
            if let (Some(start), Some(end)) = (line.start, line.end) {
                assert!(end >= start, "line end {end} < start {start}");
            }
        }
    }
});
