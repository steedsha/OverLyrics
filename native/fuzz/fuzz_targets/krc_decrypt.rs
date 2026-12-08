#![no_main]

use libfuzzer_sys::fuzz_target;
use oly_engine::decrypt::{decrypt_krc, krc_romanizations, krc_translations};

const MAX_INFLATE_BYTES: usize = 4 * 1024 * 1024;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        if let Some(decoded) = decrypt_krc(text) {
            assert!(decoded.len() <= MAX_INFLATE_BYTES);
            let _ = krc_translations(&decoded);
            let _ = krc_romanizations(&decoded);
        }
        let _ = krc_translations(text);
        let _ = krc_romanizations(text);
    }
});
