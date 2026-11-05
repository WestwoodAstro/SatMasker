//! Detection pipeline: normalization, tiled multi-scale inference, and the
//! mask post-processing chain. Mirrors `infer_and_clean_interactive.py`;
//! every default below equals the Python constant of the same name.

use crate::grid::{Image, Mask};
use crate::hough::probabilistic_hough_line;
use crate::extend::extend_lines;
use crate::lines::keep_straight_lines;
use crate::model::{Model, TILE};
use crate::morph::{close_disk, dilate_cross, draw_line, drop_short_components, label8};
use crate::spikes::drop_diffraction_spikes;
use anyhow::{Result, bail};
use rayon::prelude::*;

/// Trail extension (`EXTEND_MODE` in the Python app).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtendMode {
    /// No extension.
    Off,
    /// Always on to both frame edges.
    Edge,
    /// As far as the image still shows the trail.
    Verified,
}

impl ExtendMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ExtendMode::Off => "off",
            ExtendMode::Edge => "edge",
            ExtendMode::Verified => "verified",
        }
    }

    pub fn parse(s: &str) -> Option<ExtendMode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => Some(ExtendMode::Off),
            "edge" => Some(ExtendMode::Edge),
            "verified" => Some(ExtendMode::Verified),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Settings {
    /// Remove row / column banding before detection (`DESTRIPE`).
    pub destripe: bool,
    pub destripe_block: usize,
    pub threshold: f32,
    pub tile_stride: usize,
    pub inference_batch: usize,
    pub asinh_softening: f32,
    pub inference_scales: Vec<usize>,
    pub coarse_needs_native_seed: bool,
    pub seed_threshold: f32,
    pub closing_radius: usize,
    pub use_hough_bridging: bool,
    pub hough_threshold: i64,
    pub hough_min_length: i64,
    pub hough_max_gap: i64,
    pub hough_line_dilate: usize,
    pub min_trail_length: f64,
    pub min_trail_eccentricity: f64,
    pub use_spike_filter: bool,
    pub spike_star_min_sigma: f32,
    pub spike_max_reach: f64,
    pub spike_axis_tolerance: f64,
    pub spike_decay_ratio: f64,
    pub use_line_filter: bool,
    pub line_min_length: f64,
    pub line_max_rms: f64,
    pub line_max_deviation: f64,
    pub line_max_gap: f64,
    pub line_edge_margin: f64,
    pub line_keep_pad: f64,
    pub line_short_max_rms: f64,
    pub line_short_max_deviation: f64,
    pub line_edge_min_length: f64,
    pub line_interior_min_length: f64,
    pub line_max_per_region: usize,
    pub line_min_pixels: usize,
    pub line_bin: f64,
    pub extend_mode: ExtendMode,
    pub extend_segment: f64,
    pub extend_min_significance: f64,
    pub extend_keep_fraction: f64,
    pub extend_snap: f64,
    pub extend_controls: usize,
    pub extend_flank_gap: f64,
    pub extend_flank_width: f64,
    pub extend_clip: f64,
    pub dilation_iterations: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            destripe: true,
            destripe_block: 64,
            threshold: 0.5,
            tile_stride: 384,
            inference_batch: 16,
            asinh_softening: 2.0,
            inference_scales: vec![1, 2, 4],
            coarse_needs_native_seed: true,
            seed_threshold: 0.5,
            closing_radius: 3,
            use_hough_bridging: true,
            hough_threshold: 20,
            hough_min_length: 40,
            hough_max_gap: 80,
            hough_line_dilate: 2,
            min_trail_length: 80.0,
            min_trail_eccentricity: 0.0,
            use_spike_filter: true,
            spike_star_min_sigma: 300.0,
            spike_max_reach: 1000.0,
            spike_axis_tolerance: 6.0,
            spike_decay_ratio: 0.5,
            use_line_filter: true,
            line_min_length: 600.0,
            line_max_rms: 3.0,
            line_max_deviation: 12.0,
            line_max_gap: 40.0,
            line_edge_margin: 3.0,
            line_keep_pad: 8.0,
            line_short_max_rms: 1.0,
            line_short_max_deviation: 3.0,
            line_edge_min_length: 150.0,
            line_interior_min_length: 400.0,
            line_max_per_region: 4,
            line_min_pixels: 200,
            line_bin: 25.0,
            extend_mode: ExtendMode::Off,
            extend_segment: 100.0,
            extend_min_significance: 3.5,
            extend_keep_fraction: 0.75,
            extend_snap: 300.0,
            extend_controls: 5,
            extend_flank_gap: 4.0,
            extend_flank_width: 6.0,
            extend_clip: 5.0,
            dilation_iterations: 2,
        }
    }
}

/// numpy-style median (mean of the two middle values for even lengths).
/// Reorders `v`.
pub fn median(v: &mut [f32]) -> f32 {
    let n = v.len();
    if n == 0 {
        return f32::NAN;
    }
    let mid = n / 2;
    let (left, m, _) = v.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
    let hi = *m;
    if n % 2 == 1 {
        hi
    } else {
        let lo = left.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        (lo + hi) / 2.0
    }
}

/// Robust per-tile z-score, (x - median) / (1.4826 * MAD), then
/// a * asinh(z / a) — `normalize_for_model`. Writes into `out`.
pub fn normalize_into(tile: &[f32], out: &mut [f32], softening: f32, scratch: &mut Vec<f32>) {
    scratch.clear();
    scratch.extend(tile.iter().map(|&v| if v.is_finite() { v } else { 0.0 }));
    let med = median(scratch);
    for (s, &v) in scratch.iter_mut().zip(tile) {
        let v = if v.is_finite() { v } else { 0.0 };
        *s = (v - med).abs();
    }
    let mad = median(scratch);
    let sigma = if mad > 0.0 {
        (1.4826f64 * mad as f64) as f32
    } else {
        let n = tile.len() as f64;
        let vals = tile.iter().map(|&v| if v.is_finite() { v as f64 } else { 0.0 });
        let mean = vals.clone().sum::<f64>() / n;
        let sd = (vals.map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt();
        if sd == 0.0 { 1.0 } else { sd as f32 }
    };
    for (o, &v) in out.iter_mut().zip(tile) {
        let v = if v.is_finite() { v } else { 0.0 };
        let z = (v - med) / sigma;
        *o = if softening > 0.0 { softening * (z / softening).asinh() } else { z };
    }
}

fn tile_starts(length: usize, stride: usize) -> Vec<usize> {
    let mut starts: Vec<usize> = (0..=length - TILE).step_by(stride).collect();
    if starts.is_empty() || starts[starts.len() - 1] + TILE < length {
        starts.push(length - TILE);
    }
    starts
}

/// Single-scale probability map with overlap-averaged tiles (`_predict_tiled`).
pub fn predict_tiled(model: &mut Model, img: &Image, s: &Settings) -> Result<Image> {
    let (w, h) = (img.w, img.h);
    if w < TILE || h < TILE {
        bail!("Image {h}x{w} is smaller than the model's tile {TILE}. Pad it first, or resize before inference.");
    }
    let coords: Vec<(usize, usize)> = tile_starts(h, s.tile_stride)
        .into_iter()
        .flat_map(|y| tile_starts(w, s.tile_stride).into_iter().map(move |x| (y, x)))
        .collect();
    let chunks: Vec<&[(usize, usize)]> = coords.chunks(s.inference_batch.max(1)).collect();
    // The normalized network input for one batch, its tiles prepared in parallel.
    let prepare = |chunk: &[(usize, usize)]| -> Vec<f32> {
        let mut batch = vec![0f32; chunk.len() * TILE * TILE];
        batch.par_chunks_mut(TILE * TILE).zip(chunk.par_iter()).for_each(|(out, &(y, x))| {
            let mut tile = vec![0f32; TILE * TILE];
            for r in 0..TILE {
                let src = (y + r) * w + x;
                tile[r * TILE..(r + 1) * TILE].copy_from_slice(&img.data[src..src + TILE]);
            }
            let mut scratch = Vec::with_capacity(TILE * TILE);
            normalize_into(&tile, out, s.asinh_softening, &mut scratch);
        });
        batch
    };
    let mut prob_sum = vec![0f32; w * h];
    let mut weight = vec![0f32; w * h];
    let mut next = chunks.first().map(|c| prepare(c));
    for (k, chunk) in chunks.iter().enumerate() {
        let batch = next.take().expect("batch prepared");
        // The GPU runs this batch while the CPU prepares the next one.
        let (probs, prepared) =
            rayon::join(|| model.predict(&batch, chunk.len()), || chunks.get(k + 1).map(|c| prepare(c)));
        next = prepared;
        let probs = probs?;
        // Add the tiles' probabilities, rows in parallel; within a row the
        // tiles are added in the same order as before, so sums don't change.
        prob_sum.par_chunks_mut(w).zip(weight.par_chunks_mut(w)).enumerate().for_each(|(row, (ps, wt))| {
            for (i, &(y, x)) in chunk.iter().enumerate() {
                if row < y || row >= y + TILE {
                    continue;
                }
                let p = &probs[i * TILE * TILE + (row - y) * TILE..][..TILE];
                for c in 0..TILE {
                    ps[x + c] += p[c];
                    wt[x + c] += 1.0;
                }
            }
        });
    }
    let data = prob_sum.par_iter().zip(&weight).map(|(&p, &wt)| p / wt.max(1e-6)).collect();
    Ok(Image::from_vec(w, h, data))
}

/// Block-average by `factor`, edge-padding to a multiple of it (`_bin_image`).
pub fn bin_image(img: &Image, factor: usize) -> Image {
    let (bw, bh) = (img.w.div_ceil(factor), img.h.div_ceil(factor));
    let mut out = vec![0f32; bw * bh];
    let inv = 1.0 / (factor * factor) as f32;
    out.par_chunks_mut(bw).enumerate().for_each(|(by, row)| {
        for (bx, o) in row.iter_mut().enumerate() {
            let mut sum = 0f32;
            for dy in 0..factor {
                let y = (by * factor + dy).min(img.h - 1);
                for dx in 0..factor {
                    let x = (bx * factor + dx).min(img.w - 1);
                    sum += img.data[y * img.w + x];
                }
            }
            *o = sum * inv;
        }
    });
    Image::from_vec(bw, bh, out)
}

/// Keep binned-pass detections only where a native detection lies inside
/// them (`_gate_coarse`).
fn gate_coarse(coarse: &Image, native: &Image, s: &Settings) -> Image {
    let seeds = close_disk(&native.threshold(s.seed_threshold), s.closing_radius);
    let (seeds, _) = drop_short_components(&seeds, s.min_trail_length, 0.0);
    if !seeds.any() {
        return Image::new(coarse.w, coarse.h, 0.0);
    }
    let (labels, n) = label8(&coarse.threshold(s.seed_threshold));
    let mut keep = vec![false; n + 1];
    for (i, &l) in labels.iter().enumerate() {
        if l != 0 && seeds.data[i] {
            keep[l as usize] = true;
        }
    }
    let data = coarse
        .data
        .iter()
        .zip(&labels)
        .map(|(&p, &l)| if l != 0 && keep[l as usize] { p } else { 0.0 })
        .collect();
    Image::from_vec(coarse.w, coarse.h, data)
}

/// Probability map at every scale in `inference_scales`, combined with a
/// per-pixel maximum (`predict_probability_map`).
pub fn predict_probability_map(model: &mut Model, raw: &Image, s: &Settings) -> Result<Image> {
    let (w, h) = (raw.w, raw.h);
    let mut native: Option<Image> = None;
    let mut coarse: Option<Image> = None;
    for &factor in &s.inference_scales {
        if factor <= 1 {
            native = Some(predict_tiled(model, raw, s)?);
            continue;
        }
        let binned = bin_image(raw, factor);
        if binned.w < TILE || binned.h < TILE {
            continue;
        }
        let small = predict_tiled(model, &binned, s)?;
        let mut up = vec![0f32; w * h];
        up.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let src = &small.data[(y / factor) * small.w..];
            for (x, v) in row.iter_mut().enumerate() {
                *v = src[x / factor];
            }
        });
        coarse = Some(match coarse {
            None => Image::from_vec(w, h, up),
            Some(mut c) => {
                c.data.par_iter_mut().zip(&up).for_each(|(a, &b)| *a = a.max(b));
                c
            }
        });
    }
    Ok(match (native, coarse) {
        (None, None) => predict_tiled(model, raw, s)?,
        (Some(n), None) => n,
        (None, Some(c)) => c,
        (Some(mut n), Some(c)) => {
            let c = if s.coarse_needs_native_seed { gate_coarse(&c, &n, s) } else { c };
            n.data.par_iter_mut().zip(&c.data).for_each(|(a, &b)| *a = a.max(b));
            n
        }
    })
}

fn hough_bridge(mask: &Mask, s: &Settings) -> (Mask, usize) {
    let lines = probabilistic_hough_line(mask, s.hough_threshold, s.hough_min_length, s.hough_max_gap);
    if lines.is_empty() {
        return (mask.clone(), 0);
    }
    let mut raster = Mask::new(mask.w, mask.h, false);
    for &((x0, y0), (x1, y1)) in &lines {
        for (r, c) in draw_line(y0, x0, y1, x1) {
            if r >= 0 && (r as usize) < mask.h && c >= 0 && (c as usize) < mask.w {
                raster.set(r as usize, c as usize, true);
            }
        }
    }
    if s.hough_line_dilate > 0 {
        raster = dilate_cross(&raster, s.hough_line_dilate);
    }
    raster.or_assign(mask);
    (raster, lines.len())
}

pub struct MaskResult {
    pub mask: Mask,
    pub n_lines: usize,
    pub n_dropped: usize,
    pub n_spikes: usize,
    pub n_curved: usize,
    pub n_extended: usize,
}

/// threshold -> closing -> Hough bridging -> shape filter -> spike filter ->
/// straight-line filter -> trail extension -> dilation (`build_trail_mask`).
pub fn build_trail_mask(prob: &Image, image: Option<&Image>, s: &Settings) -> MaskResult {
    let mut mask = close_disk(&prob.threshold(s.threshold), s.closing_radius);
    let mut n_lines = 0;
    if s.use_hough_bridging {
        (mask, n_lines) = hough_bridge(&mask, s);
    }
    let (mut mask, n_dropped) = drop_short_components(&mask, s.min_trail_length, s.min_trail_eccentricity);
    let mut n_spikes = 0;
    if s.use_spike_filter {
        if let Some(img) = image {
            (mask, n_spikes) = drop_diffraction_spikes(&mask, img, s);
        }
    }
    let mut n_curved = 0;
    let mut n_extended = 0;
    if s.use_line_filter {
        let lines;
        (mask, n_curved, lines) = keep_straight_lines(&mask, s);
        (mask, n_extended) = extend_lines(&mask, image, &lines, s);
    }
    if s.dilation_iterations > 0 {
        mask = dilate_cross(&mask, s.dilation_iterations);
    }
    MaskResult { mask, n_lines, n_dropped, n_spikes, n_curved, n_extended }
}
