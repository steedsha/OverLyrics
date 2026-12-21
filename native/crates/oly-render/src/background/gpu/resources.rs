use super::*;

// ------------------------------------------------------------------ factories

pub(super) fn create_texture_rgba8(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<ID3D11Texture2D> {
    assert_eq!(pixels.len(), (width * height * 4) as usize);
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr() as *const c_void,
        SysMemPitch: width * 4,
        SysMemSlicePitch: (width * height * 4) as u32,
    };
    let mut texture = None;
    unsafe {
        device
            .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
            .context("creating the 200px source texture")?;
    }
    texture.context("CreateTexture2D returned no texture")
}

pub(super) fn create_target_float(device: &ID3D11Device) -> Result<Target> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: SIZE,
        Height: SIZE,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture = None;
    unsafe {
        device
            .CreateTexture2D(&desc, None, Some(&mut texture))
            .context("creating a 200px RGBA16F target")?;
    }
    let texture = texture.context("CreateTexture2D returned no target")?;
    let srv = create_srv(device, &texture)?;
    let mut rtv = None;
    unsafe {
        device
            .CreateRenderTargetView(&texture, None, Some(&mut rtv))
            .context("creating a render target view")?;
    }
    Ok(Target {
        _texture: texture,
        srv,
        rtv: rtv.context("CreateRenderTargetView returned no view")?,
    })
}

pub(super) fn create_target_present(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    hdr_16f: bool,
) -> Result<(ID3D11Texture2D, ID3D11RenderTargetView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        // BGRA8 matches the SDR swap chain; RGBA16F preserves full precision
        // end-to-end when GPUI runs on a scRGB HDR swap chain.
        Format: if hdr_16f {
            DXGI_FORMAT_R16G16B16A16_FLOAT
        } else {
            DXGI_FORMAT_B8G8R8A8_UNORM
        },
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture = None;
    unsafe {
        device
            .CreateTexture2D(&desc, None, Some(&mut texture))
            .context("creating the present target")?;
    }
    let texture = texture.context("CreateTexture2D returned no present target")?;
    let mut rtv = None;
    unsafe {
        device
            .CreateRenderTargetView(&texture, None, Some(&mut rtv))
            .context("creating the present render target view")?;
    }
    Ok((texture, rtv.context("no present rtv")?))
}

pub(super) fn create_staging(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: windows::Win32::Graphics::Direct3D11::D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut texture = None;
    unsafe {
        device
            .CreateTexture2D(&desc, None, Some(&mut texture))
            .context("creating a staging texture")?;
    }
    texture.context("CreateTexture2D returned no staging texture")
}

pub(super) fn create_srv(device: &ID3D11Device, texture: &ID3D11Texture2D) -> Result<ID3D11ShaderResourceView> {
    let mut view = None;
    unsafe {
        device
            .CreateShaderResourceView(texture, None, Some(&mut view))
            .context("creating a shader resource view")?;
    }
    view.context("CreateShaderResourceView returned no view")
}

pub(super) fn create_sampler(device: &ID3D11Device) -> Result<ID3D11SamplerState> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        MipLODBias: 0.0,
        MaxAnisotropy: 1,
        ComparisonFunc: windows::Win32::Graphics::Direct3D11::D3D11_COMPARISON_ALWAYS,
        BorderColor: [0.0; 4],
        MinLOD: 0.0,
        MaxLOD: f32::MAX,
    };
    let mut sampler = None;
    unsafe {
        device
            .CreateSamplerState(&desc, Some(&mut sampler))
            .context("creating the linear/clamp sampler")?;
    }
    sampler.context("CreateSamplerState returned no sampler")
}

pub(super) fn create_params(device: &ID3D11Device) -> Result<ID3D11Buffer> {
    crate::d3d::create_dynamic_constant_buffer(
        device,
        PARAMS_BYTES as u32,
        "background constant buffer",
    )
}

pub(super) fn create_blend(
    device: &ID3D11Device,
    alpha: bool,
) -> Result<windows::Win32::Graphics::Direct3D11::ID3D11BlendState> {
    let rt = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: alpha.into(),
        SrcBlend: if alpha {
            D3D11_BLEND_SRC_ALPHA
        } else {
            windows::Win32::Graphics::Direct3D11::D3D11_BLEND_ONE
        },
        DestBlend: if alpha {
            D3D11_BLEND_INV_SRC_ALPHA
        } else {
            windows::Win32::Graphics::Direct3D11::D3D11_BLEND_ZERO
        },
        BlendOp: D3D11_BLEND_OP_ADD,
        // Keep destination alpha clamped to 1.0 on both BGRA8 and unclamped RGBA16F HDR targets.
        SrcBlendAlpha: D3D11_BLEND_ONE,
        DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0] = rt;
    let mut state = None;
    unsafe {
        device
            .CreateBlendState(&desc, Some(&mut state))
            .context("creating a blend state")?;
    }
    state.context("CreateBlendState returned no state")
}

/// `CULL_NONE`, solid fill: WebGL starts with `CULL_FACE` disabled and D3D11
/// does not, so the default state would drop half of every mesh quad.
pub(super) fn create_rasterizer(device: &ID3D11Device) -> Result<ID3D11RasterizerState> {
    let desc = D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_SOLID,
        CullMode: D3D11_CULL_NONE,
        FrontCounterClockwise: false.into(),
        DepthBias: 0,
        DepthBiasClamp: 0.0,
        SlopeScaledDepthBias: 0.0,
        DepthClipEnable: true.into(),
        ScissorEnable: false.into(),
        MultisampleEnable: false.into(),
        AntialiasedLineEnable: false.into(),
    };
    let mut state = None;
    unsafe {
        device
            .CreateRasterizerState(&desc, Some(&mut state))
            .context("creating the rasterizer state")?;
    }
    state.context("CreateRasterizerState returned no state")
}

// ------------------------------------------------------------------ shaders

#[cfg(not(oly_precompiled_shaders))]
pub(super) fn compile(entry: &str, target: &str) -> Result<windows::Win32::Graphics::Direct3D::ID3DBlob> {
    crate::d3d::compile_hlsl(SHADER_SRC, c"background.hlsl", entry, target)
}

#[cfg(not(oly_precompiled_shaders))]
use crate::d3d::blob_bytes;

#[cfg(oly_precompiled_shaders)]
pub(super) struct BgBytecode;

#[cfg(oly_precompiled_shaders)]
impl BgBytecode {
    const QUAD_VS: &'static [u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bg_quad_vs.dxbc"));
    const FINAL_VS: &'static [u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bg_final_vs.dxbc"));
    const MESH_VS: &'static [u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bg_mesh_vs.dxbc"));
    const LAYER_PS: &'static [u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bg_layer_ps.dxbc"));
    const BLUR_PS: &'static [u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bg_blur_ps.dxbc"));
    const MIX_PS: &'static [u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bg_mix_ps.dxbc"));
    const FINAL_PS: &'static [u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bg_final_ps.dxbc"));
    const COPY_PS: &'static [u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bg_copy_ps.dxbc"));
}

impl Pipelines {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        #[cfg(not(oly_precompiled_shaders))]
        let (quad_vs_blob, final_vs_blob, mesh_vs_blob, layer_blob, blur_blob, mix_blob, final_blob, copy_blob) = (
            compile("quad_vertex", "vs_4_1")?,
            compile("final_vertex", "vs_4_1")?,
            compile("mesh_vertex", "vs_4_1")?,
            compile("layer_fragment", "ps_4_1")?,
            compile("blur_fragment", "ps_4_1")?,
            compile("mix_fragment", "ps_4_1")?,
            compile("final_fragment", "ps_4_1")?,
            compile("copy_fragment", "ps_4_1")?,
        );
        #[cfg(not(oly_precompiled_shaders))]
        let (quad_vs_b, final_vs_b, mesh_vs_b, layer_b, blur_b, mix_b, final_b, copy_b) = (
            blob_bytes(&quad_vs_blob),
            blob_bytes(&final_vs_blob),
            blob_bytes(&mesh_vs_blob),
            blob_bytes(&layer_blob),
            blob_bytes(&blur_blob),
            blob_bytes(&mix_blob),
            blob_bytes(&final_blob),
            blob_bytes(&copy_blob),
        );
        #[cfg(oly_precompiled_shaders)]
        let (quad_vs_b, final_vs_b, mesh_vs_b, layer_b, blur_b, mix_b, final_b, copy_b) = (
            BgBytecode::QUAD_VS,
            BgBytecode::FINAL_VS,
            BgBytecode::MESH_VS,
            BgBytecode::LAYER_PS,
            BgBytecode::BLUR_PS,
            BgBytecode::MIX_PS,
            BgBytecode::FINAL_PS,
            BgBytecode::COPY_PS,
        );

        let vertex = |bytes: &[u8]| -> Result<ID3D11VertexShader> {
            let mut shader = None;
            unsafe {
                device
                    .CreateVertexShader(bytes, None, Some(&mut shader))
                    .context("creating a vertex shader")?;
            }
            shader.context("no vertex shader")
        };
        let fragment = |bytes: &[u8]| -> Result<ID3D11PixelShader> {
            let mut shader = None;
            unsafe {
                device
                    .CreatePixelShader(bytes, None, Some(&mut shader))
                    .context("creating a pixel shader")?;
            }
            shader.context("no pixel shader")
        };

        let mesh_layout = {
            let semantic_uv = c"TEXCOORD";
            let mut elements = [
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR::from_raw(semantic_uv.as_ptr() as *const u8),
                    SemanticIndex: 0,
                    Format: DXGI_FORMAT_R32G32_FLOAT,
                    InputSlot: 0,
                    AlignedByteOffset: 8,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                },
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR::from_raw(semantic_uv.as_ptr() as *const u8),
                    SemanticIndex: 1,
                    Format: DXGI_FORMAT_R32G32_FLOAT,
                    InputSlot: 0,
                    AlignedByteOffset: 16,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                },
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR::from_raw(semantic_uv.as_ptr() as *const u8),
                    SemanticIndex: 2,
                    Format: DXGI_FORMAT_R32G32_FLOAT,
                    InputSlot: 0,
                    AlignedByteOffset: 24,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                },
            ];
            let mut layout = None;
            unsafe {
                device
                    .CreateInputLayout(
                        &mut elements,
                        mesh_vs_b,
                        Some(&mut layout),
                    )
                    .context("creating the mesh input layout")?;
            }
            layout.context("no input layout")
        };

        let (mesh_vertices, mesh_indices, index_count) = create_mesh_buffers(device)?;

        Ok(Self {
            quad_vs: vertex(quad_vs_b)?,
            final_vs: vertex(final_vs_b)?,
            mesh_vs: vertex(mesh_vs_b)?,
            layer_ps: fragment(layer_b)?,
            blur_ps: fragment(blur_b)?,
            mix_ps: fragment(mix_b)?,
            final_ps: fragment(final_b)?,
            copy_ps: fragment(copy_b)?,
            mesh_layout: mesh_layout?,
            mesh_vertices,
            mesh_indices,
            index_count,
        })
    }
}

/// The 6x6 warped grid from `shaders.ts`, with `FROM`/`TO` copied verbatim.
pub(super) fn create_mesh_buffers(device: &ID3D11Device) -> Result<(ID3D11Buffer, ID3D11Buffer, u32)> {
    const GRID: usize = 6;
    let mut vertices = Vec::with_capacity(GRID * GRID * 8);
    for i in 0..GRID {
        for j in 0..GRID {
            let gx = -1.0 + 2.0 * j as f32 / (GRID - 1) as f32;
            let gy = -1.0 + 2.0 * i as f32 / (GRID - 1) as f32;
            let k = i * GRID + j;
            vertices.extend_from_slice(&[gx, gy]);
            vertices.extend_from_slice(&[(gx + 1.0) / 2.0, (gy + 1.0) / 2.0]);
            vertices.extend_from_slice(&MESH_FROM[k]);
            vertices.extend_from_slice(&MESH_TO[k]);
        }
    }
    let mut indices: Vec<u16> = Vec::with_capacity(150);
    for i in 0..GRID - 1 {
        for j in 0..GRID - 1 {
            let a = (i * GRID + j) as u16;
            let b = (i * GRID + j + 1) as u16;
            let c = ((i + 1) * GRID + j) as u16;
            let d = ((i + 1) * GRID + j + 1) as u16;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    let vertex_buffer = create_buffer(
        device,
        &vertices
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<u8>>(),
        D3D11_BIND_VERTEX_BUFFER.0 as u32,
        "mesh vertices",
    )?;
    let index_buffer = create_buffer(
        device,
        &indices
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<u8>>(),
        D3D11_BIND_INDEX_BUFFER.0 as u32,
        "mesh indices",
    )?;
    Ok((vertex_buffer, index_buffer, indices.len() as u32))
}

pub(super) fn create_buffer(
    device: &ID3D11Device,
    bytes: &[u8],
    bind: u32,
    what: &str,
) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes.len() as u32,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: bytes.as_ptr() as *const c_void,
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let mut buffer = None;
    unsafe {
        device
            .CreateBuffer(&desc, Some(&data), Some(&mut buffer))
            .with_context(|| format!("creating the {what} buffer"))?;
    }
    buffer.context("CreateBuffer returned no buffer")
}

// ------------------------------------------------------------------ half

/// IEEE 754 binary16 to binary32. `f16` is still unstable, and the field
/// readback only needs this one direction.
pub(super) fn half_to_f32(h: u16) -> f32 {
    let sign = (h >> 15) & 1;
    let exponent = (h >> 10) & 0x1f;
    let mantissa = h & 0x3ff;
    let magnitude = if exponent == 0 {
        // Subnormal: value = mantissa * 2^-24.
        f32::from(mantissa) * 5.960_464_5e-8
    } else if exponent == 0x1f {
        if mantissa == 0 {
            f32::INFINITY
        } else {
            f32::NAN
        }
    } else {
        (1.0 + f32::from(mantissa) / 1024.0) * (2.0f32).powi(i32::from(exponent) - 15)
    };
    if sign == 1 { -magnitude } else { magnitude }
}

/// The warped grid, verbatim from `shaders.ts` (`FROM`).
#[rustfmt::skip]
pub(super) const MESH_FROM: [[f32; 2]; 36] = [
    [-1.0, 1.0], [-0.6, 1.0], [-0.2, 1.0], [0.2, 1.0], [0.6, 1.0], [1.0, 1.0],
    [-1.0, 0.6], [-0.347, 0.2322], [-0.2, 0.6], [-0.076, 0.3152], [0.366, 0.4406], [1.0, 0.6],
    [-1.0, 0.2], [-0.6, 0.2], [-0.2, 0.2], [0.2, 0.0194], [0.3148, 0.0194], [1.2714, 0.2],
    [-1.2346, 0.0806], [-0.2458, 0.1232], [0.283, -0.1894], [0.6508, -0.387], [0.8668, -0.1724], [1.0, -0.2],
    [-1.0874, -0.3066], [-0.6, -0.3236], [0.366, -0.4724], [0.6278, -0.666], [0.8208, -0.617], [1.0, -0.6],
    [-1.0, -1.0], [-0.6, -1.0], [-0.2, -1.0], [0.2, -1.0], [0.6, -1.0], [1.0, -1.0],
];

/// The warped grid, verbatim from `shaders.ts` (`TO`). Identical to
/// [`MESH_FROM`] except at indices 7, 13, 14, 15, 16, 19 and 20.
#[rustfmt::skip]
pub(super) const MESH_TO: [[f32; 2]; 36] = [
    [-1.0, 1.0], [-0.6, 1.0], [-0.2, 1.0], [0.2, 1.0], [0.6, 1.0], [1.0, 1.0],
    [-1.0, 0.6], [-0.5126, 0.1216], [-0.2, 0.6], [-0.076, 0.3152], [0.366, 0.4406], [1.0, 0.6],
    [-1.0, 0.2], [-0.7012, 0.0426], [-0.2, -0.0126], [0.3932, -0.032], [0.6278, 0.1044], [1.2714, 0.2],
    [-1.2346, 0.0806], [-0.5126, -0.217], [0.2828, -0.1512], [0.6508, -0.387], [0.8668, -0.1724], [1.0, -0.2],
    [-1.0874, -0.3066], [-0.6, -0.3236], [0.366, -0.4724], [0.6278, -0.666], [0.8208, -0.617], [1.0, -0.6],
    [-1.0, -1.0], [-0.6, -1.0], [-0.2, -1.0], [0.2, -1.0], [0.6, -1.0], [1.0, -1.0],
];
