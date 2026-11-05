//! Optional master dark for detection. Subtracting a matching dark before
//! detection removes amp glow, hot pixels and the bias pattern, which the
//! network can otherwise mistake for trails. It is used for detection only:
//! the cleaned output is the untouched frame with just the trail pixels set
//! to 0.
//!
//! The dark is a master file (FITS or XISF, e.g. a PixInsight master) or a
//! folder of raw darks that is combined here: a per-pixel mean with the
//! highest and lowest value left out (cosmic rays, outliers), built one
//! frame at a time so memory stays at three frames' worth.

use crate::grid::Image;
use crate::io::{self, Source};
use crate::support::scan_input_dir;
use anyhow::{Context, Result, bail};
use std::path::Path;

/// Largest value of a frame stored normalized to [0, 1] (PixInsight masters,
/// calibrated frames); camera frames are in ADU up to 65535.
const UNIT_MAX: f32 = 1.0 + 1e-6;
const ADU_FULL_SCALE: f32 = 65535.0;

pub struct MasterDark {
    pub image: Image,
    /// Exposure time (s) from the EXPTIME / EXPOSURE keyword, when present.
    pub exposure: Option<f64>,
    /// Stored normalized to [0, 1] rather than in ADU.
    normalized: bool,
    /// What was loaded, for the log and the TRAILDRK keyword.
    pub description: String,
}

/// Exposure time (s) of a loaded frame, from EXPTIME or EXPOSURE.
pub fn exposure(src: &Source) -> Option<f64> {
    let get = |k: &str| match src {
        Source::Fits(f) => f.keyword_f64(k),
        Source::Xisf(x) => x.keyword_f64(k),
    };
    get("EXPTIME").or_else(|| get("EXPOSURE")).filter(|v| v.is_finite() && *v > 0.0)
}

/// True when every finite pixel is within [0, 1] (checked on a sample).
fn looks_normalized(img: &Image) -> bool {
    let step = (img.data.len() / 2_000_000).max(1);
    img.data.iter().step_by(step).filter(|v| v.is_finite()).all(|&v| v <= UNIT_MAX)
}

impl MasterDark {
    /// A master dark file, or a folder of darks to combine.
    pub fn load(path: &Path) -> Result<MasterDark> {
        if path.is_dir() { Self::build(path) } else { Self::load_file(path) }
    }

    fn load_file(path: &Path) -> Result<MasterDark> {
        let (image, src) = io::load(path).with_context(|| format!("reading master dark {}", path.display()))?;
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        Ok(MasterDark { normalized: looks_normalized(&image), exposure: exposure(&src), image, description: name })
    }

    /// Combine the darks in `dir` (files named "master…" and SatMasker's own
    /// "sat_…" outputs are skipped).
    fn build(dir: &Path) -> Result<MasterDark> {
        let files: Vec<_> = scan_input_dir(dir, true)
            .into_iter()
            .filter(|p| {
                !p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_ascii_lowercase().contains("master"))
            })
            .collect();
        if files.is_empty() {
            bail!("no dark frames (FITS / XISF) in {}", dir.display());
        }
        let (mut sum, mut lo, mut hi): (Vec<f32>, Vec<f32>, Vec<f32>) = (Vec::new(), Vec::new(), Vec::new());
        let (mut w, mut h, mut exposure) = (0, 0, None);
        for (k, f) in files.iter().enumerate() {
            let (img, src) = io::load(f).with_context(|| format!("reading dark {}", f.display()))?;
            if k == 0 {
                (w, h, exposure) = (img.w, img.h, self::exposure(&src));
                sum = img.data.clone();
                lo = img.data.clone();
                hi = img.data;
                continue;
            }
            if (img.w, img.h) != (w, h) {
                bail!(
                    "dark {} is {}x{}, the others are {w}x{h}",
                    f.file_name().unwrap_or_default().to_string_lossy(),
                    img.w,
                    img.h
                );
            }
            for (i, &v) in img.data.iter().enumerate() {
                sum[i] += v;
                lo[i] = lo[i].min(v);
                hi[i] = hi[i].max(v);
            }
        }
        let n = files.len();
        let data: Vec<f32> = if n >= 3 {
            (0..w * h).map(|i| (sum[i] - lo[i] - hi[i]) / (n - 2) as f32).collect()
        } else {
            sum.iter().map(|v| v / n as f32).collect()
        };
        let image = Image::from_vec(w, h, data);
        Ok(MasterDark {
            normalized: looks_normalized(&image),
            exposure,
            image,
            description: format!("{n} darks combined from {}", dir.display()),
        })
    }

    /// The frame to run detection on: `raw` minus this dark, matched in
    /// scale (normalized vs ADU) and in exposure time when both are known.
    pub fn subtract_from(&self, raw: &Image, raw_exposure: Option<f64>) -> Result<Image> {
        if (raw.w, raw.h) != (self.image.w, self.image.h) {
            bail!(
                "the master dark is {}x{} but the frame is {}x{}",
                self.image.w,
                self.image.h,
                raw.w,
                raw.h
            );
        }
        let mut scale = 1.0f32;
        match (self.normalized, looks_normalized(raw)) {
            (true, false) => scale *= ADU_FULL_SCALE,
            (false, true) => scale /= ADU_FULL_SCALE,
            _ => {}
        }
        if let (Some(fe), Some(de)) = (raw_exposure, self.exposure) {
            scale *= (fe / de) as f32;
        }
        let data = raw.data.iter().zip(&self.image.data).map(|(&v, &d)| v - scale * d).collect();
        Ok(Image::from_vec(raw.w, raw.h, data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dark(values: Vec<f32>, exposure: Option<f64>) -> MasterDark {
        let image = Image::from_vec(2, 2, values);
        MasterDark { normalized: looks_normalized(&image), exposure, image, description: String::new() }
    }

    #[test]
    fn matches_scale_and_exposure() {
        let raw = Image::from_vec(2, 2, vec![1000.0, 2000.0, 3000.0, 4000.0]);
        // A normalized (PixInsight) master against an ADU frame: x 65535.
        let d = dark(vec![100.0 / 65535.0; 4], Some(300.0));
        let out = d.subtract_from(&raw, Some(300.0)).unwrap();
        assert!((out.data[0] - 900.0).abs() < 1e-2, "{}", out.data[0]);
        // Same units, half the exposure: the dark is scaled up 2x.
        let d = dark(vec![100.0; 4], Some(150.0));
        let out = d.subtract_from(&raw, Some(300.0)).unwrap();
        assert!((out.data[3] - 3800.0).abs() < 1e-3);
        // Unknown exposures: subtracted as is.
        let out = d.subtract_from(&raw, None).unwrap();
        assert!((out.data[1] - 1900.0).abs() < 1e-3);
        // A size mismatch is an error.
        let small = Image::from_vec(1, 1, vec![5.0]);
        assert!(d.subtract_from(&small, None).is_err());
    }
}
