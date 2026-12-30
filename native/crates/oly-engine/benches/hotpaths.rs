use std::hint::black_box;
use std::time::Instant;

use oly_engine::matching::{compare_track, to_simplified};
use oly_engine::parsers::{is_placeholder, parse_lrc, parse_lrc_time, parse_ttml, parse_ttml_time};
use oly_engine::types::{Candidate, Track};

fn bench<F: FnMut()>(name: &str, iters: u64, mut f: F) {
    for _ in 0..(iters / 10).clamp(10, 2_000) {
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

fn sample_lrc() -> String {
    let mut s = String::from("[ti:Test Song]\n[ar:Test Artist]\n[offset:0]\n");
    for i in 0..80 {
        let min = (i * 3) / 60;
        let sec = (i * 3) % 60;
        s.push_str(&format!("[{min:02}:{sec:02}.25]Sample lyric line number {i} with CJK 測試歌詞内容\n"));
    }
    s
}

fn sample_ttml() -> String {
    let mut s = String::from(r#"<tt xmlns="http://www.w3.org/ns/ttml"><body><div>"#);
    for i in 0..60 {
        let b = i * 3;
        let e = b + 2;
        s.push_str(&format!(
            r#"<p begin="00:{bm:02}:{bs:02}.100" end="00:{em:02}:{es:02}.900"><span begin="00:{bm:02}:{bs:02}.100" end="00:{bm:02}:{bs:02}.800">Hello </span><span begin="00:{bm:02}:{bs:02}.800" end="00:{em:02}:{es:02}.900">world {i} &amp; 測試</span></p>"#,
            bm = b / 60, bs = b % 60, em = e / 60, es = e % 60
        ));
    }
    s.push_str("</div></body></tt>");
    s
}

fn main() {
    let lrc = sample_lrc();
    let ttml = sample_ttml();

    bench("parse_lrc_time", 200_000, || {
        black_box(parse_lrc_time("02:34.567"));
        black_box(parse_lrc_time("01:05:42"));
    });

    bench("parse_ttml_time", 200_000, || {
        black_box(parse_ttml_time("00:02:34.567"));
        black_box(parse_ttml_time("154.5s"));
    });

    bench("is_placeholder", 500_000, || {
        black_box(is_placeholder("///"));
        black_box(is_placeholder("hello world"));
    });

    bench("parse_lrc_80lines", 2_000, || {
        black_box(parse_lrc(&lrc));
    });

    bench("parse_ttml_60lines", 1_000, || {
        black_box(parse_ttml(&ttml));
    });

    let trad = "這是一段用來測試繁體轉簡體性能的中文歌詞標題與歌手名稱";
    bench("to_simplified_26chars", 50_000, || {
        black_box(to_simplified(trad));
    });

    let q = Track {
        title: "夜に駆ける (Into The Night)".into(),
        artist: Some("YOASOBI".into()),
        album: Some("THE BOOK".into()),
        duration_ms: Some(261_000.0),
        ..Track::default()
    };
    let c = Candidate {
        title: "夜に駆ける".into(),
        artist: Some("YOASOBI".into()),
        album: Some("THE BOOK".into()),
        duration_sec: Some(261.5),
        ..Candidate::default()
    };
    bench("compare_track", 50_000, || {
        black_box(compare_track(&q, &c));
    });
}
