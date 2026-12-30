use std::hint::black_box;
use std::time::Instant;

use oly_render::background::artwork::{RgbaImage, prepare_artwork};
use oly_render::background::extension::{ExtensionWorkingGrid, analyze_extension_from_grid};
use oly_render::background::fusion::VideoColorSync;

fn bench<F: FnMut()>(name: &str, samples: usize, batch: u64, mut f: F) {
    for _ in 0..samples.clamp(3, 10) {
        f();
    }
    let mut per_op = Vec::with_capacity(samples);
    let mut total_ns = 0.0_f64;
    for _ in 0..samples {
        let t0 = Instant::now();
        for _ in 0..batch {
            f();
        }
        let ns = t0.elapsed().as_nanos() as f64;
        total_ns += ns;
        per_op.push(ns / batch as f64);
    }
    per_op.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mean = total_ns / (samples as u64 * batch) as f64;
    let p50 = per_op[samples / 2];
    let p95 = per_op[(samples * 95) / 100];
    let p99 = per_op[(samples * 99) / 100];
    println!(
        "{name:<34} mean={mean:>10.1} p50={p50:>10.1} p95={p95:>10.1} p99={p99:>10.1} ns/op ({:.2} ms)",
        total_ns / 1_000_000.0
    );
}

fn synthetic_cover(w: u32, h: u32) -> RgbaImage {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let ty = y as f32 / h.max(1) as f32;
        for x in 0..w {
            let tx = x as f32 / w.max(1) as f32;
            let r = (24.0 + 180.0 * ty * (0.4 + 0.6 * tx)).clamp(0.0, 255.0) as u8;
            let g = (40.0 + 140.0 * (1.0 - ty) * tx).clamp(0.0, 255.0) as u8;
            let b = (72.0 + 160.0 * (1.0 - 0.5 * tx)).clamp(0.0, 255.0) as u8;
            px.extend_from_slice(&[r, g, b, 255]);
        }
    }
    RgbaImage::new(w, h, px)
}

fn main() {
    let cov1024 = synthetic_cover(1024, 1024);
    let cov2048 = synthetic_cover(2048, 2048);
    let grid = ExtensionWorkingGrid::from_rgba(&cov1024);
    let frame64 = synthetic_cover(64, 64);

    bench("extension_working_grid_1024", 40, 1, || {
        black_box(ExtensionWorkingGrid::from_rgba(&cov1024));
    });
    bench("extension_working_grid_2048", 20, 1, || {
        black_box(ExtensionWorkingGrid::from_rgba(&cov2048));
    });
    bench("analyze_extension_from_grid", 60, 2, || {
        black_box(analyze_extension_from_grid(&grid, 1.0));
    });
    bench("analyze_extension_cut_072", 60, 2, || {
        black_box(analyze_extension_from_grid(&grid, 0.72));
    });
    bench("prepare_artwork_1024", 30, 1, || {
        black_box(prepare_artwork(&cov1024));
    });

    let mut vcs = VideoColorSync::default();
    let mut t = 0.0;
    bench("video_color_sync_ingest_64", 80, 10, || {
        t += 120.0;
        black_box(vcs.ingest_frame(t, &frame64, 0.35, 0.28));
    });
}
