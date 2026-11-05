//! Helpers shared by the GUI and the CLI: default model lookup and input
//! folder scanning.

use crate::io::IMAGE_EXTENSIONS;
use std::path::{Path, PathBuf};

/// Default model file. Keep in step with DEFAULT_MODEL_NAME in appinfo.py.
pub const DEFAULT_MODEL_NAME: &str = "sat_20261023.onnx";

/// Prefix of cleaned output files.
pub const OUTPUT_PREFIX: &str = "sat_";

/// The bundled model: Models/<DEFAULT_MODEL_NAME> next to the executable,
/// in a parent folder (running from the source tree), or in a macOS app's
/// Resources folder.
pub fn default_model() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let parent = exe.parent()?.to_path_buf();
    exe.ancestors()
        .skip(1)
        .take(5)
        .map(|d| d.join("Models").join(DEFAULT_MODEL_NAME))
        .chain(std::iter::once(parent.join("../Resources/Models").join(DEFAULT_MODEL_NAME)))
        .find(|p| p.is_file())
}

pub fn is_image_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| IMAGE_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// FITS / XISF files directly inside `dir`, sorted. When `skip_outputs` is
/// set, files that look like our own output (sat_ prefix) are left out, so
/// cleaning a folder into itself doesn't re-clean the results.
pub fn scan_input_dir(dir: &Path, skip_outputs: bool) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| is_image_file(p))
                .filter(|p| {
                    !skip_outputs
                        || !p
                            .file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with(OUTPUT_PREFIX))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

/// Display name of a model path: file name without extension.
pub fn model_display_name(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "(no model selected)".into())
}
