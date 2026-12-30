use std::hint::black_box;
use std::time::Instant;

use oly_core::{
    LineWindow, MemoryInput, MemoryLifecycle, Spring, SpringParams, TextureCache, Timeline,
};

fn bench<F: FnMut()>(name: &str, iters: u64, mut f: F) {
    // Warmup
    for _ in 0..(iters / 10).clamp(10, 5_000) {
        f();
    }
    let samples: usize = 100;
    let batch = (iters / samples as u64).max(1);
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
        "{name:<34} mean={mean:>8.1} p50={p50:>8.1} p95={p95:>8.1} p99={p99:>8.1} ns/op ({:.2} ms)",
        total_ns / 1_000_000.0
    );
}

fn main() {
    let bounds: Vec<LineWindow> = (0..120)
        .map(|i| LineWindow::new(i as f64 * 2500.0, i as f64 * 2500.0 + 2200.0))
        .collect();

    // 1. Timeline::sync steady-state (no line transition, 99% of frames)
    let mut tl_steady = Timeline::new(bounds.clone());
    tl_steady.sync(50_100.0, true);
    let mut t = 50_100.0;
    bench("timeline_sync_steady_120rows", 200_000, || {
        t += 0.001;
        if t > 52_000.0 {
            t = 50_100.0;
            black_box(tl_steady.sync(t, true));
        } else {
            black_box(tl_steady.sync(t, false));
        }
    });

    // 2. Timeline::sync forward stepping through a full song
    let mut tl_play = Timeline::new(bounds.clone());
    let mut pt = 0.0;
    bench("timeline_sync_step_16ms", 100_000, || {
        pt += 16.666;
        if pt >= 300_000.0 {
            pt = 0.0;
            black_box(tl_play.sync(pt, true));
        } else {
            black_box(tl_play.sync(pt, false));
        }
    });

    // 3. Timeline::sync random seek
    let mut tl_seek = Timeline::new(bounds);
    let mut st = 1000.0;
    bench("timeline_sync_seek_120rows", 100_000, || {
        st = (st + 37_123.0) % 295_000.0;
        black_box(tl_seek.sync(st, true));
    });

    // 4. TextureCache insert + evict churn at 1024 entries
    let mut cache = TextureCache::new(1024, 1024 * 4096);
    for k in 0..1024u64 {
        cache.insert(k, 4096);
    }
    let mut next_key = 1024u64;
    bench("texture_cache_churn_1024", 50_000, || {
        cache.touch(next_key.wrapping_sub(500));
        black_box(cache.insert(next_key, 4096));
        next_key += 1;
    });

    // 5. Spring update 120 rows (active motion, re-targeted every 60 frames)
    let params = SpringParams::new(180.0, 29.0);
    let mut springs: Vec<Spring> = (0..120)
        .map(|i| {
            let mut s = Spring::new(i as f64 * 48.0);
            s.update_params(params);
            s.set_target_position(i as f64 * 48.0 - 120.0);
            s
        })
        .collect();
    let mut frame = 0u64;
    bench("spring_update_120rows", 20_000, || {
        frame += 1;
        if frame.is_multiple_of(60) {
            let offset = if (frame / 60).is_multiple_of(2) { 0.0 } else { -120.0 };
            for (i, s) in springs.iter_mut().enumerate() {
                s.set_target_position(i as f64 * 48.0 + offset);
            }
        }
        for s in &mut springs {
            s.update(0.016);
            black_box(s.position());
        }
    });

    // 6. MemoryLifecycle steady-state step
    let mut mem_steady = MemoryLifecycle::new();
    let mut mt = 0.0;
    let active_in = MemoryInput {
        visible: true,
        playing: true,
        has_track: true,
        interacting: false,
        wallpaper_occluded: false,
    };
    bench("memory_lifecycle_step_steady", 500_000, || {
        mt += 16.0;
        black_box(mem_steady.step(mt, active_in));
    });

    // 7. MemoryLifecycle full tier cycle
    let mut mem_cycle = MemoryLifecycle::new();
    let mut ct = 0.0;
    let hidden_in = MemoryInput {
        visible: false,
        playing: false,
        has_track: false,
        interacting: false,
        wallpaper_occluded: false,
    };
    bench("memory_lifecycle_step_cycle", 200_000, || {
        ct += 1_500.0;
        black_box(mem_cycle.step(ct, hidden_in));
        ct += 6_000.0;
        black_box(mem_cycle.step(ct, hidden_in));
        ct += 16.0;
        black_box(mem_cycle.step(ct, active_in));
    });
}
