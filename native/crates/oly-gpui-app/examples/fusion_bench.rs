//! Offline D3D11 visual verification & calibration harness for landscape Extended Fusion.
//!
//! Usage:
//!   cargo run --manifest-path native/Cargo.toml -p oly-gpui-app --example fusion_bench -- \
//!     <out_dir> [--size WxH] [--crop-left-square] [--crop-left-frac F] [--overlay-swatch] <img1> ...

#![allow(unsafe_code)]

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use oly_render::background::artwork::{RgbaImage, prepare_artwork};
use oly_render::background::extension::{
    ExtensionWorkingGrid, analyze_extension_from_grid, compute_visible_cut_x, quantize_cut_x,
};
use oly_render::background::fusion::PosterBlendParams;
use oly_render::background::fusion_gpu::{FusionCompositor, StaticCoverTexture};
use oly_render::background::gpu::{BackgroundRenderer, Sampling};
use oly_render::background::presentation::{WindowMode, immersion_scrim};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

fn create_device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let levels = [
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
    ];
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let mut dev = None;
        let mut ctx = None;
        let hr = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )
        };
        if hr.is_ok() {
            return Ok((dev.unwrap(), ctx.unwrap()));
        }
    }
    anyhow::bail!("D3D11CreateDevice failed")
}

fn readback_rgba(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    tex: &ID3D11Texture2D,
    w: u32,
    h: u32,
) -> Result<Vec<u8>> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging = None;
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging = staging.context("no staging tex")?;
        ctx.CopyResource(&staging, tex);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let mut out = vec![0u8; (w * h * 4) as usize];
        let src = mapped.pData as *const u8;
        let pitch = mapped.RowPitch as usize;
        for y in 0..h as usize {
            let s = std::slice::from_raw_parts(src.add(y * pitch), w as usize * 4);
            let d = &mut out[y * w as usize * 4..(y + 1) * w as usize * 4];
            for (dst, bgra) in d.chunks_exact_mut(4).zip(s.chunks_exact(4)) {
                dst[0] = bgra[2];
                dst[1] = bgra[1];
                dst[2] = bgra[0];
                dst[3] = 255;
            }
        }
        ctx.Unmap(&staging, 0);
        Ok(out)
    }
}

fn fill_rect_alpha(
    rgba: &mut [u8],
    w: u32,
    h: u32,
    rx: u32,
    ry: u32,
    rw: u32,
    rh: u32,
    rgb: [f32; 3],
    alpha: f32,
) {
    let x1 = (rx + rw).min(w);
    let y1 = (ry + rh).min(h);
    let a = alpha.clamp(0.0, 1.0);
    for y in ry..y1 {
        let row = (y * w) as usize;
        for x in rx..x1 {
            let off = (row + x as usize) * 4;
            for c in 0..3 {
                let dst = rgba[off + c] as f32 / 255.0;
                let out = dst * (1.0 - a) + rgb[c].clamp(0.0, 1.0) * a;
                rgba[off + c] = (out * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

fn load_cover_rgba(path: &Path, crop_square: bool, crop_frac: Option<f32>) -> Result<RgbaImage> {
    let mut img = image::open(path)
        .with_context(|| format!("opening {}", path.display()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    if let Some(f) = crop_frac {
        let cw = ((w as f32 * f.clamp(0.2, 1.0)).round() as u32).clamp(1, w);
        img = image::imageops::crop_imm(&img, 0, 0, cw, h).to_image();
    } else if crop_square && w > h {
        img = image::imageops::crop_imm(&img, 0, 0, h, h).to_image();
    }
    let (cw, ch) = img.dimensions();
    Ok(RgbaImage::new(cw, ch, img.into_raw()))
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let out_dir = PathBuf::from(args.next().context("missing <out_dir>")?);
    std::fs::create_dir_all(&out_dir)?;

    let mut out_w = 1920u32;
    let mut out_h = 1080u32;
    let mut crop_square = false;
    let mut crop_frac = None;
    let mut overlay_swatch = false;
    let mut debug_seam = false;
    let mut motion_mode = false;
    let mut portrait_mode = false;
    let mut classic_mode = false;
    let mut inputs = Vec::new();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--crop-left-square" => crop_square = true,
            "--crop-left-frac" => {
                crop_frac = Some(args.next().context("--crop-left-frac value")?.parse()?);
            }
            "--size" => {
                let s = args.next().context("--size WxH")?;
                let (ws, hs) = s.split_once('x').context("--size must be WxH")?;
                out_w = ws.parse()?;
                out_h = hs.parse()?;
            }
            "--overlay-swatch" => overlay_swatch = true,
            "--debug-seam" => debug_seam = true,
            "--motion-mode" => motion_mode = true,
            "--portrait" => {
                portrait_mode = true;
                out_w = 760;
                out_h = 1300;
            }
            "--classic" => {
                classic_mode = true;
                out_w = 1272;
                out_h = 843;
            }
            _ => inputs.push(PathBuf::from(arg)),
        }
    }
    if inputs.is_empty() {
        anyhow::bail!("no input images provided");
    }

    let (device, context) = create_device()?;
    let mut bg = BackgroundRenderer::from_device(device.clone(), context.clone())?;
    bg.set_hdr_precision(true)?;
    bg.resize(out_w.min(1280), out_h.min(720))?;
    let mut comp = FusionCompositor::new(device.clone(), context.clone(), out_w, out_h)?;
    let sampling = Sampling {
        sample_y: 0.21875,
        sample_height: 0.5625,
        scrim: immersion_scrim(WindowMode::Window),
        ..Sampling::default()
    };

    for (idx, path) in inputs.iter().enumerate() {
        let rgba = load_cover_rgba(path, crop_square, crop_frac)?;
        let grid = ExtensionWorkingGrid::from_rgba(&rgba);
        let lyrics_x = 0.520f32;
        let cut_x = quantize_cut_x(compute_visible_cut_x(
            out_w as f32,
            out_h as f32,
            rgba.width as f32,
            rgba.height as f32,
            lyrics_x,
        ));
        let ext = analyze_extension_from_grid(&grid, cut_x);
        let prepared = prepare_artwork(&rgba);
        let top_right_luma = if classic_mode {
            prepared.stage_luma_srgb.min(0.76)
        } else if portrait_mode {
            ext.metrics.portrait_top_right_luma_srgb
        } else {
            ext.metrics.top_right_luma_srgb
        };

        bg.clear();
        bg.set_artwork(&prepared)?;
        let mut t = 0.0;
        while !bg.is_ready() && bg.has_work() {
            bg.tick(&[], t, sampling)?;
            t += 16.0;
        }
        bg.tick(&[t], t, sampling)?;

        let cover_tex = StaticCoverTexture::from_rgba(&device, &context, &rgba)?;
        comp.reset_temporal_history();
        comp.upload_extension(&ext);
        let m = ext.metrics;
        let params = PosterBlendParams {
            dims: [
                out_w as f32,
                out_h as f32,
                rgba.width as f32,
                rgba.height as f32,
            ],
            motion: [0.0, 0.0, 0.0, 0.0],
            blend: [
                if classic_mode { 0.0 } else { 1.0 },
                cover_tex.avg_luma,
                if motion_mode { 1.0 } else { 0.0 },
                cover_tex.bottom_luma,
            ],
            spill: [0.0; 4],
            layout: [
                if portrait_mode { -0.555 } else { lyrics_x },
                0.0,
                0.0,
                if classic_mode { 0.0 } else { 1.0 },
            ],
            poster_b_dims: [
                rgba.width as f32,
                rgba.height as f32,
                if classic_mode { 0.0 } else { 1.0 },
                0.0,
            ],
            ext_style: [
                m.grain_strength,
                m.drift_allowance,
                m.edge_inset_x,
                if classic_mode { 0.0 } else { 1.0 },
            ],
            ext_gpu: [
                cut_x,
                if motion_mode { 0.115 } else { m.uniform_seam_fw },
                1.0,
                if motion_mode { 1.0 } else { 0.0 },
            ],
            ext_morandi: [
                m.morandi_rgb[0],
                m.morandi_rgb[1],
                m.morandi_rgb[2],
                if classic_mode {
                    0.0
                } else if portrait_mode {
                    m.portrait_white_paper_conf
                } else {
                    m.white_paper_conf
                },
            ],
        };
        comp.render(cover_tex.srv(), bg.present_srv(), None, params)?;
        let mut out_rgba = readback_rgba(&device, &context, comp.output_texture(), out_w, out_h)?;

        if classic_mode {
            // Blit crisp classic square cover card on left so Classic fluid bg can be judged in context.
            let card_s = (out_h as f32 * 0.52).round() as u32;
            let cx0 = (out_w as f32 * 0.075).round() as u32;
            let cy0 = (out_h as f32 * 0.16).round() as u32;
            let src_img = image::RgbaImage::from_raw(rgba.width, rgba.height, rgba.pixels.clone())
                .context("rebuild rgba")?;
            let resized = image::imageops::resize(
                &src_img,
                card_s,
                card_s,
                image::imageops::FilterType::Triangle,
            );
            for y in 0..card_s {
                for x in 0..card_s {
                    let p = resized.get_pixel(x, y);
                    let dx = cx0 + x;
                    let dy = cy0 + y;
                    if dx < out_w && dy < out_h {
                        let off = ((dy * out_w + dx) * 4) as usize;
                        out_rgba[off] = p[0];
                        out_rgba[off + 1] = p[1];
                        out_rgba[off + 2] = p[2];
                        out_rgba[off + 3] = 255;
                    }
                }
            }
        }

        if overlay_swatch {
            // Simulated pure-white shadowless active + inactive lyric bars.
            let (lx, bar_w, bar_h, y_active, y_idle) = if portrait_mode {
                (
                    (out_w as f32 * 0.08) as u32,
                    (out_w as f32 * 0.78) as u32,
                    (out_h as f32 * 0.024) as u32,
                    (out_h as f32 * 0.68) as u32,
                    (out_h as f32 * 0.76) as u32,
                )
            } else {
                (
                    (out_w as f32 * 0.53) as u32,
                    (out_w as f32 * 0.36) as u32,
                    (out_h as f32 * 0.032) as u32,
                    (out_h as f32 * 0.35) as u32,
                    (out_h as f32 * 0.45) as u32,
                )
            };
            fill_rect_alpha(
                &mut out_rgba,
                out_w,
                out_h,
                lx,
                y_active,
                bar_w,
                bar_h,
                [1.0, 1.0, 1.0],
                0.95,
            );
            fill_rect_alpha(
                &mut out_rgba,
                out_w,
                out_h,
                lx,
                y_idle,
                (bar_w as f32 * 0.85) as u32,
                bar_h,
                [1.0, 1.0, 1.0],
                0.42,
            );
            if !portrait_mode {
                fill_rect_alpha(
                    &mut out_rgba,
                    out_w,
                    out_h,
                    (out_w as f32 * 0.19) as u32,
                    (out_h as f32 * 0.89) as u32,
                    (out_w as f32 * 0.12) as u32,
                    (out_h as f32 * 0.022) as u32,
                    [1.0, 1.0, 1.0],
                    0.94,
                );
            }
        }

        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("cover");
        let out_path = out_dir.join(format!("{:02}_{}_{}x{}.png", idx + 1, stem, out_w, out_h));
        image::save_buffer(
            &out_path,
            &out_rgba,
            out_w,
            out_h,
            image::ColorType::Rgba8,
        )?;
        let max_clutter = ext
            .seam_lut
            .iter()
            .map(|r| r[0])
            .fold(0.0f32, f32::max);
        println!(
            "[{:02}] {} ({}x{}) -> {} | cut={:.2} inset={:.3} right_L={:.2} topR_L={:.2} white_p={:.2} grain={:.2} drift={:.2} max_clutter={:.2}",
            idx + 1,
            stem,
            rgba.width,
            rgba.height,
            out_path.display(),
            cut_x,
            m.edge_inset_x,
            m.right_luma_srgb,
            top_right_luma,
            if portrait_mode { m.portrait_white_paper_conf } else { m.white_paper_conf },
            m.grain_strength,
            m.drift_allowance,
            max_clutter,
        );
        if debug_seam {
            for r in (0..64).step_by(4) {
                let s = ext.seam_lut[r];
                let u0 = ext.field[r * 64];
                let u32c = ext.field[r * 64 + 32];
                println!(
                    "   r={:02} (y={:4}) seam=[fg={:.2} fw={:.3} bias={:.2} dof={:.2}] u0=({:.2},{:.2},{:.2}) u32=({:.2},{:.2},{:.2})",
                    r,
                    r * out_h as usize / 64,
                    s[0],
                    s[1],
                    s[2],
                    s[3],
                    u0[0].powf(1.0 / 2.2),
                    u0[1].powf(1.0 / 2.2),
                    u0[2].powf(1.0 / 2.2),
                    u32c[0].powf(1.0 / 2.2),
                    u32c[1].powf(1.0 / 2.2),
                    u32c[2].powf(1.0 / 2.2),
                );
            }
        }
    }
    Ok(())
}
