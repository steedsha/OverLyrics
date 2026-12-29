//! DPAPI-encrypted local storage for Apple Music `Media-User-Token` credentials.
//!
//! Credentials are encrypted with Windows DPAPI (`CryptProtectData`, current-user
//! scope) and stored separately from `config.json` at
//! `%APPDATA%\OverLyrics\apple_music_auth.bin` so plaintext tokens never leak
//! into user-shared config files.

#![allow(unsafe_code)]

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppleMusicCredentials {
    pub media_user_token: String,
    pub storefront: String,
}

fn credentials_path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("LOCALAPPDATA"))
        .map(PathBuf::from)?;
    Some(base.join("OverLyrics").join("apple_music_auth.bin"))
}

#[cfg(target_os = "windows")]
fn dpapi_protect(plain: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|e| format!("DPAPI 加密失败: {e}"))?;
        let bytes = if output.pbData.is_null() || output.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
        };
        if !output.pbData.is_null() {
            let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(
                output.pbData as *mut core::ffi::c_void,
            )));
        }
        Ok(bytes)
    }
}

#[cfg(target_os = "windows")]
fn dpapi_unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: cipher.len() as u32,
        pbData: cipher.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|e| format!("DPAPI 解密失败: {e}"))?;
        let bytes = if output.pbData.is_null() || output.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
        };
        if !output.pbData.is_null() {
            let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(
                output.pbData as *mut core::ffi::c_void,
            )));
        }
        Ok(bytes)
    }
}

#[cfg(not(target_os = "windows"))]
fn dpapi_protect(plain: &[u8]) -> Result<Vec<u8>, String> {
    Ok(plain.to_vec())
}

#[cfg(not(target_os = "windows"))]
fn dpapi_unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
    Ok(cipher.to_vec())
}

/// Saves encrypted Apple Music credentials atomically to `path`.
pub fn save_credentials_at(path: &Path, creds: &AppleMusicCredentials) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    let plain = serde_json::to_vec(creds).map_err(|e| format!("序列化凭证失败: {e}"))?;
    let cipher = dpapi_protect(&plain)?;
    let tmp = path.with_extension("bin.tmp");
    std::fs::write(&tmp, &cipher).map_err(|e| format!("写入凭证失败: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("保存凭证失败: {e}")
    })?;
    Ok(())
}

/// Saves encrypted Apple Music credentials atomically to `%APPDATA%\OverLyrics\apple_music_auth.bin`.
pub fn save_credentials(creds: &AppleMusicCredentials) -> Result<(), String> {
    let path = credentials_path().ok_or_else(|| "无法定位应用数据目录".to_string())?;
    save_credentials_at(&path, creds)
}

/// Loads and decrypts stored Apple Music credentials from `path`, if present and valid.
pub fn load_credentials_at(path: &Path) -> Option<AppleMusicCredentials> {
    let cipher = std::fs::read(path).ok()?;
    let plain = dpapi_unprotect(&cipher).ok()?;
    let creds: AppleMusicCredentials = serde_json::from_slice(&plain).ok()?;
    if creds.media_user_token.trim().is_empty() {
        return None;
    }
    Some(creds)
}

/// Loads and decrypts stored Apple Music credentials, if present and valid.
pub fn load_credentials() -> Option<AppleMusicCredentials> {
    let path = credentials_path()?;
    load_credentials_at(&path)
}

/// Deletes stored Apple Music credentials at `path`.
pub fn clear_credentials_at(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("清除凭证失败: {e}")),
    }
}

/// Deletes stored Apple Music credentials.
pub fn clear_credentials() -> Result<(), String> {
    let Some(path) = credentials_path() else {
        return Ok(());
    };
    clear_credentials_at(&path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip_preserves_token_bytes() {
        let sample = br#"{"media_user_token":"test_token_123456","storefront":"hk"}"#;
        let enc = dpapi_protect(sample).expect("protect");
        #[cfg(target_os = "windows")]
        assert_ne!(enc.as_slice(), sample.as_slice());
        let dec = dpapi_unprotect(&enc).expect("unprotect");
        assert_eq!(dec.as_slice(), sample.as_slice());
    }
}
