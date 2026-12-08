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
    println!("cargo:rustc-check-cfg=cfg(oly_precompiled_shaders)");
    println!("cargo:rerun-if-changed=shaders/glass.hlsl");
    println!("cargo:rerun-if-changed=shaders/specular.hlsl");

    let Ok(out_dir) = env::var("OUT_DIR").map(PathBuf::from) else {
        return;
    };
    let Some(fxc) = find_fxc() else {
        return;
    };

    let jobs: &[(&str, &str, &str, &str)] = &[
        ("shaders/glass.hlsl", "quad_vertex", "vs_4_1", "glass_quad_vs.dxbc"),
        ("shaders/glass.hlsl", "glass_fragment", "ps_4_1", "glass_ps.dxbc"),
        ("shaders/specular.hlsl", "specular_vs", "vs_4_1", "specular_vs.dxbc"),
        ("shaders/specular.hlsl", "specular_ps", "ps_4_1", "specular_ps.dxbc"),
    ];

    let all_ok = jobs.iter().all(|(src, entry, target, out)| {
        compile_hlsl(&fxc, Path::new(src), entry, target, &out_dir.join(out))
    });
    if all_ok {
        println!("cargo:rustc-cfg=oly_precompiled_shaders");
    }
}
