//! 1. Copies the ONNX Runtime libraries from `runtime/` next to the built
//!    executable, so `cargo run` / `cargo build` produce a binary that starts.
//!    (Windows: onnxruntime.dll + DirectML.dll; macOS: libonnxruntime.dylib.)
//! 2. On Windows, embeds assets/Sat_Icon.ico (16-256 px) and version details into the .exe
//!    files (the icon Explorer, the taskbar and shortcuts show).
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=runtime");
    println!("cargo:rerun-if-changed=assets/Sat_Icon.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/Sat_Icon.ico")
            .set("ProductName", "SatMasker")
            .set("FileDescription", "SatMasker - Satellite Trail Masker")
            .set("CompanyName", "WestwoodAstro.net")
            .set("LegalCopyright", "\u{a9} 2026 Loran Hughes WestwoodAstro.net");
        res.compile().expect("embedding the Windows icon / version resource (needs the Windows SDK)");
    }

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    // OUT_DIR = target/<profile>/build/<pkg>-<hash>/out -> target/<profile>
    let Some(profile_dir) = out.ancestors().nth(3) else { return };
    let Ok(entries) = fs::read_dir(manifest.join("runtime")) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_lib = matches!(path.extension().and_then(|e| e.to_str()), Some("dll" | "dylib" | "so"));
        if is_lib {
            for dir in [profile_dir.to_path_buf(), profile_dir.join("examples")] {
                let _ = fs::create_dir_all(&dir);
                let _ = fs::copy(&path, dir.join(path.file_name().unwrap()));
            }
        }
    }
}
