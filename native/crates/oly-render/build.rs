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
    println!("cargo:rerun-if-changed=shaders/background.hlsl");
    println!("cargo:rerun-if-changed=shaders/fusion.hlsl");
    println!("cargo:rerun-if-changed=shaders/video.hlsl");

    let Ok(out_dir) = env::var("OUT_DIR").map(PathBuf::from) else {
        return;
    };
    let Some(fxc) = find_fxc() else {
        return;
    };

    let jobs: &[(&str, &str, &str, &str)] = &[
        ("shaders/background.hlsl", "quad_vertex", "vs_4_1", "bg_quad_vs.dxbc"),
        ("shaders/background.hlsl", "final_vertex", "vs_4_1", "bg_final_vs.dxbc"),
        ("shaders/background.hlsl", "mesh_vertex", "vs_4_1", "bg_mesh_vs.dxbc"),
        ("shaders/background.hlsl", "layer_fragment", "ps_4_1", "bg_layer_ps.dxbc"),
        ("shaders/background.hlsl", "blur_fragment", "ps_4_1", "bg_blur_ps.dxbc"),
        ("shaders/background.hlsl", "mix_fragment", "ps_4_1", "bg_mix_ps.dxbc"),
        ("shaders/background.hlsl", "final_fragment", "ps_4_1", "bg_final_ps.dxbc"),
        ("shaders/background.hlsl", "copy_fragment", "ps_4_1", "bg_copy_ps.dxbc"),
        ("shaders/video.hlsl", "video_vertex", "vs_4_0", "video_vs.dxbc"),
        ("shaders/video.hlsl", "video_fragment", "ps_4_0", "video_ps.dxbc"),
        ("shaders/fusion.hlsl", "vs_main", "vs_4_1", "fusion_vs.dxbc"),
        ("shaders/fusion.hlsl", "ps_poster_blend", "ps_4_1", "fusion_ps.dxbc"),
        ("shaders/fusion.hlsl", "ps_copy", "ps_4_1", "fusion_copy_ps.dxbc"),
        ("shaders/fusion.hlsl", "ps_ext_prep", "ps_4_1", "fusion_ext_prep_ps.dxbc"),
        ("shaders/fusion.hlsl", "ps_ext_blur_h", "ps_4_1", "fusion_ext_blur_h_ps.dxbc"),
        ("shaders/fusion.hlsl", "ps_ext_blur_v", "ps_4_1", "fusion_ext_blur_v_ps.dxbc"),
        ("shaders/fusion.hlsl", "ps_ext_amb_prep", "ps_4_1", "fusion_ext_amb_prep_ps.dxbc"),
        ("shaders/fusion.hlsl", "ps_ext_field_gpu", "ps_4_1", "fusion_ext_field_gpu_ps.dxbc"),
        ("shaders/fusion.hlsl", "ps_ext_field_gpu_v", "ps_4_1", "fusion_ext_field_gpu_v_ps.dxbc"),
        ("shaders/fusion.hlsl", "ps_ext_temporal", "ps_4_1", "fusion_ext_temporal_ps.dxbc"),
        ("shaders/fusion.hlsl", "ps_ext_left_edge", "ps_4_1", "fusion_ext_left_edge_ps.dxbc"),
    ];

    let all_ok = jobs.iter().all(|(src, entry, target, out)| {
        compile_hlsl(&fxc, Path::new(src), entry, target, &out_dir.join(out))
    });
    if all_ok {
        println!("cargo:rustc-cfg=oly_precompiled_shaders");
    }
}
