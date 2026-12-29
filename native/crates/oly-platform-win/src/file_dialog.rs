//! Native Windows file picker dialog for importing local lyric files.

#![allow(unsafe_code)]

use std::path::PathBuf;

/// Opens a native Windows file dialog restricted to `.lrc`, `.ttml`, `.qrc`, `.yrc`, `.txt`.
#[cfg(windows)]
pub fn pick_lyric_file() -> Option<PathBuf> {
    use windows::core::PWSTR;
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let filter: Vec<u16> = "歌词文件 (*.lrc;*.ttml;*.qrc;*.yrc;*.txt)\0*.lrc;*.ttml;*.qrc;*.yrc;*.txt\0\0"
        .encode_utf16()
        .collect();
    let title: Vec<u16> = "选择要导入的歌词文件\0".encode_utf16().collect();
    let mut file_buf = vec![0u16; 4096];

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: windows::core::PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: windows::core::PCWSTR(title.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    let ok = unsafe { GetOpenFileNameW(&mut ofn).as_bool() };
    if !ok {
        return None;
    }
    let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    let path = String::from_utf16_lossy(&file_buf[..end]);
    if path.trim().is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

/// Opens a native Windows folder picker dialog (`IFileOpenDialog` + `FOS_PICKFOLDERS`).
#[cfg(windows)]
pub fn pick_folder(dialog_title: &str) -> Option<PathBuf> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog,
        IFileOpenDialog, SIGDN_FILESYSPATH,
    };

    unsafe {
        let init_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let need_uninit = init_hr.is_ok();
        let res = (|| -> Option<PathBuf> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(
                    opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR,
                )
                .ok()?;
            let title: Vec<u16> = format!("{dialog_title}\0").encode_utf16().collect();
            let _ = dialog.SetTitle(windows::core::PCWSTR(title.as_ptr()));
            dialog.Show(None).ok()?;
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let text = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const std::ffi::c_void));
            text.filter(|s| !s.trim().is_empty()).map(PathBuf::from)
        })();
        if need_uninit {
            CoUninitialize();
        }
        res
    }
}

/// Opens a native Windows folder picker dialog for selecting the local lyrics scan directory.
#[cfg(windows)]
pub fn pick_lyrics_folder() -> Option<PathBuf> {
    pick_folder("选择本地歌词目录")
}

/// Opens a native Windows Save File dialog allowing the user to export TTML (filter 1),
/// Enhanced word-level LRC (filter 2), or Plain LRC (filter 3).
#[cfg(windows)]
pub fn save_lyric_file(default_stem: &str) -> Option<(PathBuf, u32)> {
    use windows::core::PWSTR;
    use windows::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let filter: Vec<u16> = concat!(
        "TTML 歌词 - 无损逐字/和声/对唱 (*.ttml)\0*.ttml\0",
        "逐字 LRC 歌词 (*.lrc)\0*.lrc\0",
        "普通 LRC 歌词 (*.lrc)\0*.lrc\0\0"
    )
    .encode_utf16()
    .collect();
    let title: Vec<u16> = "导出歌词文件\0".encode_utf16().collect();

    let clean_stem: String = default_stem
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let initial = if clean_stem.trim().is_empty() {
        "lyrics.ttml".to_string()
    } else {
        format!("{}.ttml", clean_stem.trim())
    };
    let mut file_buf = vec![0u16; 4096];
    for (dst, src) in file_buf[..4095].iter_mut().zip(initial.encode_utf16()) {
        *dst = src;
    }

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: windows::core::PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: windows::core::PCWSTR(title.as_ptr()),
        // Leave lpstrDefExt null so our post-dialog branch appends `.lrc` vs `.ttml`
        // matching the selected filter instead of forcing `.ttml` onto LRC exports.
        lpstrDefExt: windows::core::PCWSTR::null(),
        Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    let ok = unsafe { GetSaveFileNameW(&mut ofn).as_bool() };
    if !ok {
        return None;
    }
    let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    let raw = String::from_utf16_lossy(&file_buf[..end]);
    if raw.trim().is_empty() {
        return None;
    }
    let filter_idx = ofn.nFilterIndex.clamp(1, 3);
    let mut path = PathBuf::from(raw.trim());
    let want_ext = if filter_idx == 1 { "ttml" } else { "lrc" };
    if path.extension().is_none() {
        path.set_extension(want_ext);
    }
    Some((path, filter_idx))
}

#[cfg(not(windows))]
pub fn pick_lyric_file() -> Option<PathBuf> {
    None
}

#[cfg(not(windows))]
pub fn pick_folder(_dialog_title: &str) -> Option<PathBuf> {
    None
}

#[cfg(not(windows))]
pub fn pick_lyrics_folder() -> Option<PathBuf> {
    None
}

#[cfg(not(windows))]
pub fn save_lyric_file(_default_stem: &str) -> Option<(PathBuf, u32)> {
    None
}
