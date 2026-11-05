//! Saved GUI settings, in the same config.json the Python app uses
//! (%APPDATA%\SatMasker on Windows, ~/Library/Application Support/SatMasker
//! on macOS). "model_path" means the same to both apps; a "threshold" saved
//! by the Python app is kept but no longer used here (the threshold slider
//! was removed). Unknown keys are preserved.
//! The Input / Output folders are deliberately NOT saved: every launch starts
//! with both empty.

use satmasker::pipeline::ExtendMode;
use serde_json::{Map, Value};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq, Copy)]
pub enum ThemeChoice {
    System,
    Dark,
    Light,
}

#[derive(Clone, Debug)]
pub struct Config {
    /// None = the bundled default model.
    pub model_path: Option<PathBuf>,
    /// Current session only — never saved.
    pub input_dir: String,
    pub output_dir: String,
    pub watch: bool,
    /// Trail extension: off or verified ("Enhance faint trails").
    pub extend: ExtendMode,
    /// Master dark file or folder of darks for detection ("" = none). Saved:
    /// it usually stays the same for a camera.
    pub master_dark: String,
    pub theme: ThemeChoice,
    extra: Map<String, Value>,
}

fn path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("SatMasker").join("config.json"))
}

impl Config {
    pub fn load() -> Config {
        let map: Map<String, Value> = path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            // Tolerate a UTF-8 byte-order mark (some editors add one).
            .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default();
        let s = |k: &str| map.get(k).and_then(|v| v.as_str()).map(str::to_string);
        Config {
            // Only honor a saved model that still exists.
            model_path: s("model_path").map(PathBuf::from).filter(|p| p.is_file()),
            input_dir: String::new(),
            output_dir: String::new(),
            watch: map.get("watch").and_then(|v| v.as_bool()).unwrap_or(false),
            // The app only offers "verified"; an "edge" saved by 1.3.5 reads as off.
            extend: match s("extend").as_deref().and_then(ExtendMode::parse) {
                Some(ExtendMode::Verified) => ExtendMode::Verified,
                _ => ExtendMode::Off,
            },
            master_dark: s("master_dark").unwrap_or_default(),
            theme: match s("theme").as_deref() {
                Some("dark") => ThemeChoice::Dark,
                Some("light") => ThemeChoice::Light,
                _ => ThemeChoice::System,
            },
            extra: map,
        }
    }

    /// Best-effort save; failures just mean settings don't persist.
    pub fn save(&self) {
        let Some(p) = path() else { return };
        let mut map = self.extra.clone();
        match &self.model_path {
            Some(m) => map.insert("model_path".into(), m.display().to_string().into()),
            None => map.remove("model_path"),
        };
        // Drop folders saved by earlier versions.
        map.remove("input_dir");
        map.remove("output_dir");
        map.insert("watch".into(), self.watch.into());
        map.insert("extend".into(), self.extend.as_str().into());
        if self.master_dark.trim().is_empty() {
            map.remove("master_dark");
        } else {
            map.insert("master_dark".into(), self.master_dark.trim().into());
        }
        let theme = match self.theme {
            ThemeChoice::System => "system",
            ThemeChoice::Dark => "dark",
            ThemeChoice::Light => "light",
        };
        map.insert("theme".into(), theme.into());
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string_pretty(&Value::Object(map)) {
            let _ = std::fs::write(p, text);
        }
    }
}
