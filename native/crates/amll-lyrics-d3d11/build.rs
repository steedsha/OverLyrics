use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_fxc() -> Option<PathBuf> {
    if Command::new("fxc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("fxc.exe"));
    }
    for root in [
        r"D:\Windows Kits\10\bin",
        r"C:\Program Files (x86)\Windows Kits\10\bin",
    ] {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("x64").join("fxc.exe"))
            .filter(|p| p.is_file())
            .collect();
        versions.sort();
        if let Some(latest) = versions.pop() {
            return Some(latest);
        }
    }
    None
}

fn compile_hlsl(fxc: &Path, src: &Path, entry: &str, target: &str, out: &Path) -> bool {
    let status = Command::new(fxc)
        .args(["/T", target, "/E", entry, "/O3", "/Ges", "/nologo", "/Fo"])
        .arg(out)
        .arg(src)
        .status();
    matches!(status, Ok(s) if s.success()) && out.is_file()
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(amll_precompiled_shaders)");
    println!("cargo:rerun-if-changed=shaders/kawase_blur.hlsl");
    println!("cargo:rerun-if-changed=shaders/lyric_composite.hlsl");
    println!("cargo:rerun-if-changed=shaders/lyric_quad.hlsl");

    let Ok(out_dir) = env::var("OUT_DIR").map(PathBuf::from) else {
        return;
    };
    let Some(fxc) = find_fxc() else {
        return;
    };

    let jobs: &[(&str, &str, &str, &str)] = &[
        ("shaders/kawase_blur.hlsl", "vs_fullscreen", "vs_5_0", "amll_vs_fullscreen.dxbc"),
        ("shaders/kawase_blur.hlsl", "ps_kawase_down", "ps_5_0", "amll_ps_kawase_down.dxbc"),
        ("shaders/kawase_blur.hlsl", "ps_kawase_up", "ps_5_0", "amll_ps_kawase_up.dxbc"),
        ("shaders/lyric_composite.hlsl", "ps_composite", "ps_5_0", "amll_ps_composite.dxbc"),
        ("shaders/lyric_quad.hlsl", "vs_quad", "vs_5_0", "amll_vs_quad.dxbc"),
        ("shaders/lyric_quad.hlsl", "ps_quad", "ps_5_0", "amll_ps_quad.dxbc"),
    ];

    let all_ok = jobs.iter().all(|(src, entry, target, out)| {
        compile_hlsl(&fxc, Path::new(src), entry, target, &out_dir.join(out))
    });
    if all_ok {
        println!("cargo:rustc-cfg=amll_precompiled_shaders");
    }
}
