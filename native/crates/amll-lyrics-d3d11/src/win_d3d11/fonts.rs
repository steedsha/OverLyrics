//! DirectWrite font collection loading (disk-mapped, in-memory, bundled),
//! CJK font fallback chain, script-aware typography, and color-emoji detection.

use std::ffi::c_void;
use std::path::PathBuf;

use amll_lyrics_core::{LyricStyle, is_cjk};
use anyhow::Result;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT, DWRITE_TEXT_RANGE, DWRITE_UNICODE_RANGE, IDWriteFactory, IDWriteFactory5,
    IDWriteFontCollection, IDWriteFontFallback, IDWriteFontFileLoader, IDWriteFontSetBuilder,
    IDWriteInMemoryFontFileLoader, IDWriteTextLayout, IDWriteTextLayout1,
};
use windows::core::{HSTRING, Interface, PCWSTR, w};

pub(super) fn build_cjk_font_fallback(
    factory5: &IDWriteFactory5,
    collection: Option<&IDWriteFontCollection>,
    primary_cjk: &str,
) -> Option<IDWriteFontFallback> {
    (|| -> Result<IDWriteFontFallback> {
        let fb_builder = unsafe { factory5.CreateFontFallbackBuilder()? };
        let cjk_ranges = [
            DWRITE_UNICODE_RANGE { first: 0x3000, last: 0x303F },
            DWRITE_UNICODE_RANGE { first: 0x3400, last: 0x4DBF },
            DWRITE_UNICODE_RANGE { first: 0x4E00, last: 0x9FFF },
            DWRITE_UNICODE_RANGE { first: 0xF900, last: 0xFAFF },
            DWRITE_UNICODE_RANGE { first: 0xFF00, last: 0xFFEF },
            DWRITE_UNICODE_RANGE { first: 0x20000, last: 0x2FA1F },
        ];
        let trimmed = primary_cjk.trim();
        let default_cjk = HSTRING::from("微软雅黑");
        let primary_h = if !trimmed.is_empty() && trimmed != "微软雅黑" {
            Some(HSTRING::from(trimmed))
        } else {
            None
        };
        let mut family_ptrs = Vec::with_capacity(2);
        if let Some(p) = &primary_h {
            family_ptrs.push(p.as_ptr());
        }
        family_ptrs.push(default_cjk.as_ptr());
        unsafe {
            fb_builder.AddMapping(
                &cjk_ranges,
                &family_ptrs,
                collection,
                w!("zh-cn"),
                PCWSTR::null(),
                1.0,
            )?;
            let sys_fb = factory5.GetSystemFontFallback()?;
            fb_builder.AddMappings(&sys_fb)?;
            Ok(fb_builder.CreateFontFallback()?)
        }
    })()
    .ok()
}

pub(super) fn load_dwrite_fonts_from_memory(
    factory: &IDWriteFactory,
    font_blobs: &[&[u8]],
) -> (
    Option<IDWriteFontCollection>,
    Option<IDWriteFontFallback>,
    Option<IDWriteInMemoryFontFileLoader>,
) {
    let Ok(factory5) = factory.cast::<IDWriteFactory5>() else {
        return (None, None, None);
    };
    let Ok(loader) = (unsafe { factory5.CreateInMemoryFontFileLoader() }) else {
        return (None, None, None);
    };
    let Ok(loader_base) = loader.cast::<IDWriteFontFileLoader>() else {
        return (None, None, None);
    };
    if unsafe { factory5.RegisterFontFileLoader(&loader_base) }.is_err() {
        return (None, None, None);
    }
    let unregister = |f: &IDWriteFactory5, l: &IDWriteFontFileLoader| {
        let _ = unsafe { f.UnregisterFontFileLoader(l) };
    };

    let Ok(builder) = (unsafe { factory5.CreateFontSetBuilder() }) else {
        unregister(&factory5, &loader_base);
        return (None, None, None);
    };
    let mut loaded_any = false;
    for blob in font_blobs {
        if blob.is_empty() {
            continue;
        }
        let Ok(file) = (unsafe {
            loader.CreateInMemoryFontFileReference(
                factory,
                blob.as_ptr() as *const c_void,
                blob.len() as u32,
                None,
            )
        }) else {
            continue;
        };
        if unsafe { builder.AddFontFile(&file) }.is_ok() {
            loaded_any = true;
        }
    }
    if !loaded_any {
        unregister(&factory5, &loader_base);
        return (None, None, None);
    }
    if let Ok(sys_set) = unsafe { factory5.GetSystemFontSet() } {
        let _ = unsafe { IDWriteFontSetBuilder::AddFontSet(&builder, &sys_set) };
    }
    let Ok(font_set) = (unsafe { builder.CreateFontSet() }) else {
        unregister(&factory5, &loader_base);
        return (None, None, None);
    };
    let Ok(collection1) = (unsafe { factory5.CreateFontCollectionFromFontSet(&font_set) }) else {
        unregister(&factory5, &loader_base);
        return (None, None, None);
    };
    let collection: IDWriteFontCollection = collection1.into();
    let fallback = build_cjk_font_fallback(&factory5, Some(&collection), "微软雅黑");
    (Some(collection), fallback, Some(loader))
}

pub(super) fn load_dwrite_font_files(
    factory: &IDWriteFactory,
    font_files: &[PathBuf],
) -> (Option<IDWriteFontCollection>, Option<IDWriteFontFallback>) {
    if font_files.is_empty() {
        return (None, None);
    }
    let Ok(factory5) = factory.cast::<IDWriteFactory5>() else {
        return (None, None);
    };
    let Ok(builder) = (unsafe { factory5.CreateFontSetBuilder() }) else {
        return (None, None);
    };
    let mut loaded_any = false;
    for path in font_files {
        let path_h = HSTRING::from(path.as_os_str());
        if let Ok(file) = unsafe { factory5.CreateFontFileReference(&path_h, None) }
            && unsafe { builder.AddFontFile(&file) }.is_ok()
        {
            loaded_any = true;
        }
    }
    if !loaded_any {
        return (None, None);
    }
    if let Ok(sys_set) = unsafe { factory5.GetSystemFontSet() } {
        let _ = unsafe { IDWriteFontSetBuilder::AddFontSet(&builder, &sys_set) };
    }
    let Ok(font_set) = (unsafe { builder.CreateFontSet() }) else {
        return (None, None);
    };
    let Ok(collection1) = (unsafe { factory5.CreateFontCollectionFromFontSet(&font_set) }) else {
        return (None, None);
    };
    let collection: IDWriteFontCollection = collection1.into();
    let fallback = build_cjk_font_fallback(&factory5, Some(&collection), "微软雅黑");
    (Some(collection), fallback)
}

pub(super) fn load_bundled_dwrite_fonts(
    factory: &IDWriteFactory,
) -> (Option<IDWriteFontCollection>, Option<IDWriteFontFallback>) {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("assets").join("fonts"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        dirs.push(dir.join("assets").join("fonts"));
        if let Some(p1) = dir.parent() {
            dirs.push(p1.join("assets").join("fonts"));
            if let Some(p2) = p1.parent() {
                dirs.push(p2.join("assets").join("fonts"));
            }
        }
    }
    let manifest_fonts = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("fonts");
    dirs.push(manifest_fonts);

    let mut font_files = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_font = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf"));
            if is_font {
                font_files.push(path);
            }
        }
        if !font_files.is_empty() {
            break;
        }
    }
    load_dwrite_font_files(factory, &font_files)
}

pub(super) fn is_cjk_or_kana_punct(ch: char) -> bool {
    is_cjk(ch) || ('\u{3000}'..='\u{30FF}').contains(&ch) || ('\u{FF00}'..='\u{FFEF}').contains(&ch)
}

/// Detects codepoints likely rendered with a color font (Emoji / Dingbats / Flags)
/// so those rows route to the BGRA8 color atlas page while 99.9% of rows stay in 1-Bpp A8.
pub(super) fn has_color_emoji(text: &str) -> bool {
    text.chars().any(|ch| {
        let cp = ch as u32;
        (0x1F000..=0x1FAFF).contains(&cp)
            || (0x2600..=0x27BF).contains(&cp)
            || cp == 0xFE0F
            || cp == 0x200D
    })
}

/// Apply script-aware typography (Latin `font_family` vs CJK `trans_font_family`,
/// optional CJK weight override, and Latin display tracking) to any `IDWriteTextLayout`.
pub(super) fn apply_script_typography_ex(
    layout: &IDWriteTextLayout,
    text: &str,
    font_size: f32,
    style: &LyricStyle,
    base_family: &str,
    apply_main_rules: bool,
) {
    let layout1 = if apply_main_rules {
        layout.cast::<IDWriteTextLayout1>().ok()
    } else {
        None
    };
    let latin_family = style.font_family.trim();
    let cjk_family = style.trans_font_family.trim();
    let set_latin_family = !latin_family.is_empty() && !latin_family.eq_ignore_ascii_case(base_family);
    let set_cjk_family = !cjk_family.is_empty() && !cjk_family.eq_ignore_ascii_case(base_family);
    let adjust_cjk_weight = apply_main_rules && style.cjk_font_weight != style.font_weight;
    let tracking_px = if apply_main_rules {
        style.letter_spacing_em * font_size
    } else {
        0.0
    };
    let adjust_tracking = tracking_px.abs() > 0.01 && layout1.is_some();
    if !set_latin_family && !set_cjk_family && !adjust_cjk_weight && !adjust_tracking {
        return;
    }

    let latin_h = set_latin_family.then(|| HSTRING::from(latin_family));
    let cjk_h = set_cjk_family.then(|| HSTRING::from(cjk_family));

    let mut run_start: u32 = 0;
    let mut run_len: u32 = 0;
    let mut run_is_cjk: Option<bool> = None;

    let flush_run = |start: u32, len: u32, is_cjk_run: bool| {
        if len == 0 {
            return;
        }
        let range = DWRITE_TEXT_RANGE {
            startPosition: start,
            length: len,
        };
        if is_cjk_run {
            if let Some(h) = &cjk_h {
                let _ = unsafe { layout.SetFontFamilyName(h, range) };
            }
            if adjust_cjk_weight {
                let _ = unsafe {
                    layout.SetFontWeight(DWRITE_FONT_WEIGHT(style.cjk_font_weight as i32), range)
                };
            }
        } else {
            if let Some(h) = &latin_h {
                let _ = unsafe { layout.SetFontFamilyName(h, range) };
            }
            if adjust_tracking
                && let Some(l1) = &layout1
            {
                let _ = unsafe { l1.SetCharacterSpacing(0.0, tracking_px, 0.0, range) };
            }
        }
    };

    let mut utf16_pos: u32 = 0;
    for ch in text.chars() {
        let ch_len = ch.len_utf16() as u32;
        let cjk_flag = is_cjk_or_kana_punct(ch);
        match run_is_cjk {
            Some(cur) if cur == cjk_flag => {
                run_len += ch_len;
            }
            Some(cur) => {
                flush_run(run_start, run_len, cur);
                run_start = utf16_pos;
                run_len = ch_len;
                run_is_cjk = Some(cjk_flag);
            }
            None => {
                run_start = utf16_pos;
                run_len = ch_len;
                run_is_cjk = Some(cjk_flag);
            }
        }
        utf16_pos += ch_len;
    }
    if let Some(cur) = run_is_cjk {
        flush_run(run_start, run_len, cur);
    }
}

/// Apply script-aware typography to a main lyric `IDWriteTextLayout` whose base format uses `style.font_family`.
pub(super) fn apply_script_typography(
    layout: &IDWriteTextLayout,
    text: &str,
    font_size: f32,
    style: &LyricStyle,
) {
    apply_script_typography_ex(layout, text, font_size, style, &style.font_family, true);
}
