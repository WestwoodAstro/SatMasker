//! Sessions: a run's log (`satmasker_<time>.log`, plain text, in the output
//! folder) is also its session record. Opening it again (Open session…, or
//! drag & drop) brings the run's results back, so its frames can be reviewed
//! and reverted later. The log lines used:
//!
//! ```text
//! 2026-10-31 15:12:09 - Input folder: C:\Lights
//! 2026-10-31 15:12:09 - Output folder: C:\Cleaned
//! 2026-10-31 15:12:14 - SUCCESS: sat_frame.fits | Zeroed: 79493px | Pixels: 26091648 | Time: 4.9s
//! 2026-10-31 15:12:20 - FAILED: frame2.fits | <error>
//! 2026-10-31 15:13:02 - REVERTED: sat_frame.fits replaced by the original (false detection)
//! ```
//!
//! Logs from before the folder lines were added still open: the output
//! folder is then the log's own folder, and without the input folder Revert
//! isn't possible.

use super::worker::FileResult;
use satmasker::support::OUTPUT_PREFIX;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A session read back from a run log.
pub struct Loaded {
    /// None for logs that don't record it (Revert then isn't possible).
    pub input: Option<PathBuf>,
    pub output: PathBuf,
    pub started: String,
    pub results: Vec<FileResult>,
}

/// Text after `key` up to the next " | " (or the end), trimmed.
fn part<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let i = s.find(key)? + key.len();
    let rest = &s[i..];
    Some(rest[..rest.find(" | ").unwrap_or(rest.len())].trim())
}

pub fn load(path: &Path) -> Result<Loaded, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
    let (mut input, mut output, mut started) = (None, None, String::new());
    let mut rows: Vec<FileResult> = Vec::new();
    let mut reverted: HashSet<String> = HashSet::new();
    let mut is_log = false;
    for line in text.trim_start_matches('\u{feff}').lines() {
        // "YYYY-MM-DD HH:MM:SS - message"
        let Some((stamp, msg)) = line.split_once(" - ") else { continue };
        if started.is_empty() {
            started = stamp.trim().to_string();
        }
        if let Some(v) = msg.strip_prefix("Input folder: ") {
            input = Some(PathBuf::from(v.trim()));
        } else if let Some(v) = msg.strip_prefix("Output folder: ") {
            output = Some(PathBuf::from(v.trim()));
        } else if let Some(v) = msg.strip_prefix("SUCCESS: ") {
            is_log = true;
            let out_name = v[..v.find(" | ").unwrap_or(v.len())].trim();
            let name = out_name.strip_prefix(OUTPUT_PREFIX).unwrap_or(out_name).to_string();
            let num = |key: &str, unit: &str| part(v, key).map(|s| s.trim_end_matches(unit).trim().to_string());
            rows.push(FileResult {
                name,
                input: PathBuf::new(),
                output: None,
                reverted: false,
                zeroed: num("Zeroed: ", "px").and_then(|s| s.parse().ok()).unwrap_or(0),
                pixels: num("Pixels: ", "").and_then(|s| s.parse().ok()).unwrap_or(0),
                secs: num("Time: ", "s").and_then(|s| s.parse().ok()).unwrap_or(0.0),
                error: None,
            });
        } else if let Some(v) = msg.strip_prefix("FAILED: ") {
            is_log = true;
            let (name, err) = v.split_once(" | ").unwrap_or((v, "failed"));
            rows.push(FileResult {
                name: name.trim().to_string(),
                input: PathBuf::new(),
                output: None,
                reverted: false,
                zeroed: 0,
                pixels: 0,
                secs: 0.0,
                error: Some(err.trim().to_string()),
            });
        } else if let Some(v) = msg.strip_prefix("REVERTED: ") {
            // File names can contain spaces: the name ends at the fixed text.
            let out_name = v.split(" replaced by the original").next().unwrap_or("").trim();
            reverted.insert(out_name.strip_prefix(OUTPUT_PREFIX).unwrap_or(out_name).to_string());
        }
    }
    if !is_log {
        return Err("this isn't a SatMasker run log (no cleaned frames in it)".into());
    }
    // Older logs don't record the output folder: it's where the log is.
    let output = output.or_else(|| path.parent().map(Path::to_path_buf)).unwrap_or_default();
    for r in &mut rows {
        if let Some(inp) = &input {
            r.input = inp.join(&r.name);
        }
        r.reverted = reverted.contains(&r.name);
        if r.error.is_none() {
            let cleaned = output.join(format!("{OUTPUT_PREFIX}{}", r.name));
            if cleaned.is_file() {
                r.output = Some(cleaned);
            } else {
                r.error = Some(format!(
                    "{} is no longer in the output folder",
                    cleaned.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
        }
    }
    Ok(Loaded { input, output, started, results: rows })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_run_log() {
        let dir = std::env::temp_dir().join(format!("satmasker-session-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("sat_a b.fits"), b"x").unwrap();
        std::fs::write(dir.join("sat_b, c.xisf"), b"x").unwrap();
        let log = dir.join("satmasker_1.log");
        std::fs::write(
            &log,
            format!(
                "2026-10-31 15:12:09 - Inference Engine initialized: ONNX Runtime (DirectML)\n\
                 2026-10-31 15:12:09 - Input folder: C:\\Lights\n\
                 2026-10-31 15:12:09 - Output folder: {}\n\
                 2026-10-31 15:12:14 - SUCCESS: sat_a b.fits | Zeroed: 79493px | Pixels: 26091648 | Time: 4.9s\n\
                 2026-10-31 15:12:19 - SUCCESS: sat_b, c.xisf | Zeroed: 0px | Pixels: 9048064 | Time: 2.4s\n\
                 2026-10-31 15:12:20 - FAILED: d.fits | the master dark is 4144x2822 but the frame is 6248x4176\n\
                 2026-10-31 15:13:02 - REVERTED: sat_a b.fits replaced by the original (false detection)\n",
                dir.display()
            ),
        )
        .unwrap();
        let s = load(&log).unwrap();
        assert_eq!(s.started, "2026-10-31 15:12:09");
        assert_eq!(s.input.as_deref(), Some(Path::new("C:\\Lights")));
        assert_eq!(s.results.len(), 3);
        let a = &s.results[0];
        assert_eq!((a.name.as_str(), a.zeroed, a.pixels, a.reverted), ("a b.fits", 79493, 26091648, true));
        assert!((a.secs - 4.9).abs() < 1e-6 && a.output.is_some());
        assert_eq!(s.results[1].name, "b, c.xisf");
        assert!(s.results[2].error.as_deref().unwrap().starts_with("the master dark"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
