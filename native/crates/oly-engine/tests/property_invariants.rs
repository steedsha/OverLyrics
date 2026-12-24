//! Property tests converting OverLyrics parser, decryptor, encoding, and CJK table
//! bug classes (Family 5) into automated shrinking checks.

use oly_engine::data::pinyin;
use oly_engine::decrypt::decrypt_krc;
use oly_engine::identity::censored_title_match;
use oly_engine::matching::to_simplified;
use oly_engine::parsers::{
    decode_lyric_bytes, parse_krc, parse_lrc, parse_lrc_time, parse_lyrics, parse_qrc, parse_ttml,
    parse_ttml_time, parse_yrc,
};
use proptest::prelude::*;

const MAX_LYRIC_TIME_MS: i64 = 86_400_000 * 365;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(192))]

    #[test]
    fn time_parsers_never_panic_and_reject_overflow_nan_inf(s in "\\PC{0,48}") {
        if let Some(ms) = parse_lrc_time(&s) {
            prop_assert!((0..=MAX_LYRIC_TIME_MS).contains(&ms));
            prop_assert!(ms.checked_add(5000).is_some());
        }
        if let Some(ms) = parse_ttml_time(&s) {
            prop_assert!((0..=MAX_LYRIC_TIME_MS).contains(&ms));
            prop_assert!(ms.checked_add(5000).is_some());
        }
    }

    #[test]
    fn all_lyric_parsers_never_panic_and_preserve_line_ordering(raw in "\\PC{0,320}") {
        for parsed in [
            parse_lrc(&raw),
            parse_ttml(&raw),
            parse_krc(&raw),
            parse_yrc(&raw),
            parse_qrc(&raw),
            parse_lyrics(&raw),
        ]
        .into_iter()
        .flatten()
        {
            for line in &parsed.lines {
                if let (Some(s), Some(e)) = (line.start, line.end) {
                    prop_assert!(
                        e >= s,
                        "parsed line has end < start: start={s}, end={e}, raw={raw:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn decode_lyric_bytes_handles_arbitrary_encodings_and_boms(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        let s = decode_lyric_bytes(&bytes);
        prop_assert!(!s.starts_with('\u{FEFF}'), "UTF BOM was not stripped");
    }

    #[test]
    fn decrypt_krc_never_panics_and_enforces_inflate_cap(b64 in "[A-Za-z0-9+/=\\s]{0,256}") {
        if let Some(text) = decrypt_krc(&b64) {
            prop_assert!(text.len() <= 4 * 1024 * 1024);
        }
    }

    #[test]
    fn to_simplified_is_idempotent_and_pinyin_never_panics(s in "\\PC{0,64}") {
        let once = to_simplified(&s);
        let twice = to_simplified(&once);
        prop_assert_eq!(once, twice);
        for ch in s.chars() {
            let _ = pinyin::lookup(ch);
        }
    }

    #[test]
    fn censored_title_match_is_symmetric_and_panic_free(
        a in "[A-Za-z0-9 *()\\-]{0,36}",
        b in "[A-Za-z0-9 *()\\-]{0,36}",
    ) {
        let ab = censored_title_match(&a, &b);
        let ba = censored_title_match(&b, &a);
        prop_assert_eq!(ab, ba);
        if !a.contains('*') && !b.contains('*') {
            prop_assert_eq!(ab, None);
        }
    }
}

#[test]
fn counterexample_regression_ttml_and_lrc_nan_inf_overflow() {
    assert_eq!(parse_ttml_time("0:NaN"), None);
    assert_eq!(parse_ttml_time("0:inf"), None);
    assert_eq!(parse_ttml_time("0:-inf"), None);
    assert_eq!(parse_ttml_time("0:-10"), None);
    assert_eq!(parse_ttml_time("inf"), None);
    assert_eq!(parse_lrc_time("999999999999999:00"), None);
    let nasty_ttml = r#"<tt><body><div><p begin="0:inf">boom</p><p begin="0:NaN">nan</p></div></body></tt>"#;
    let _ = parse_ttml(nasty_ttml);
}
