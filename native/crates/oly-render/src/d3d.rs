//! Shared D3D11 helpers for `oly-render` GPU passes (`background::gpu`, `video_gpu`).

#![allow(unsafe_code)]

use anyhow::{Context, Result};
#[cfg(not(oly_precompiled_shaders))]
use anyhow::anyhow;
#[cfg(not(oly_precompiled_shaders))]
use windows::core::PCSTR;
#[cfg(not(oly_precompiled_shaders))]
use windows::Win32::Graphics::Direct3D::Fxc::{
    D3DCompile, D3DCOMPILE_ENABLE_STRICTNESS, D3DCOMPILE_OPTIMIZATION_LEVEL3,
};
#[cfg(not(oly_precompiled_shaders))]
use windows::Win32::Graphics::Direct3D::{ID3DBlob, ID3DInclude};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11Device, D3D11_BIND_CONSTANT_BUFFER, D3D11_BUFFER_DESC,
    D3D11_USAGE_DEFAULT,
};

pub(crate) fn create_constant_buffer(
    device: &ID3D11Device,
    byte_width: u32,
    label: &str,
) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: byte_width.div_ceil(16) * 16,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut buffer = None;
    unsafe {
        device
            .CreateBuffer(&desc, None, Some(&mut buffer))
            .with_context(|| format!("creating {label}"))?;
    }
    buffer.with_context(|| format!("CreateBuffer returned no {label}"))
}

#[cfg(not(oly_precompiled_shaders))]
pub(crate) fn compile_hlsl(
    src: &str,
    source_name: &std::ffi::CStr,
    entry: &str,
    target: &str,
) -> Result<ID3DBlob> {
    let mut entry_z = Vec::with_capacity(entry.len() + 1);
    entry_z.extend_from_slice(entry.as_bytes());
    entry_z.push(0);
    let mut target_z = Vec::with_capacity(target.len() + 1);
    target_z.extend_from_slice(target.as_bytes());
    target_z.push(0);

    let mut blob: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    let hr = unsafe {
        D3DCompile(
            src.as_ptr() as *const std::ffi::c_void,
            src.len(),
            PCSTR::from_raw(source_name.as_ptr() as *const u8),
            None,
            None::<&ID3DInclude>,
            PCSTR::from_raw(entry_z.as_ptr()),
            PCSTR::from_raw(target_z.as_ptr()),
            D3DCOMPILE_ENABLE_STRICTNESS | D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut blob,
            Some(&mut errors),
        )
    };
    if hr.is_err() {
        let detail = errors
            .map(|e| String::from_utf8_lossy(blob_bytes(&e)).into_owned())
            .unwrap_or_else(|| format!("{hr:?}"));
        return Err(anyhow!("compiling {entry} ({target}): {detail}"));
    }
    blob.context("D3DCompile returned no bytecode")
}

#[cfg(not(oly_precompiled_shaders))]
pub(crate) fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())
    }
}
