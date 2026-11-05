//! Trail extension — port of `_extend_lines` and its helpers in the Python
//! app. A dim trail is often found only where it is brightest; the straight
//! lines the line filter keeps are extended along their direction, either
//! always to the frame edges or as far as the image still shows the trail.

use crate::grid::{Image, Mask};
use crate::pipeline::{ExtendMode, Settings};

/// A line kept by the line filter: a point on it, its unit direction, the
/// kept stretch [ta, tb] along it from that point, and its half-width (px).
#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub cy: f64,
    pub cx: f64,
    pub uy: f64,
    pub ux: f64,
    pub ta: f64,
    pub tb: f64,
    pub half: f64,
}

/// numpy.arange(start, stop, step) for a positive step.
fn arange(start: f64, stop: f64, step: f64) -> impl Iterator<Item = f64> {
    let n = ((stop - start) / step).ceil().max(0.0) as usize;
    (0..n).map(move |i| start + i as f64 * step)
}

/// numpy-style median of f64 values. Reorders `v`.
fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

/// Distance from (cy, cx) along (dy, dx) to the last pixel inside the frame.
fn edge_distance(cy: f64, cx: f64, dy: f64, dx: f64, h: usize, w: usize) -> f64 {
    let mut t = f64::INFINITY;
    for (c, d, size) in [(cy, dy, h), (cx, dx, w)] {
        if d > 1e-12 {
            t = t.min((size as f64 - 1.0 - c) / d);
        } else if d < -1e-12 {
            t = t.min(-c / d);
        }
    }
    t.max(0.0)
}

/// The geometry of one end of a line being extended.
struct Ray {
    cy: f64,
    cx: f64,
    dy: f64,
    dx: f64,
    ny: f64,
    nx: f64,
}

impl Ray {
    fn at(&self, t: f64, o: f64) -> (f64, f64) {
        ((self.cy + t * self.dy + o * self.ny).round_ties_even(), (self.cx + t * self.dx + o * self.nx).round_ties_even())
    }
}

/// Set the pixels of a band t0..t1 along the ray, `half` px either side.
fn paint_band(mask: &mut Mask, r: &Ray, t0: f64, t1: f64, half: f64) {
    let (h, w) = (mask.h as f64, mask.w as f64);
    let os: Vec<f64> = arange(-half, half + 0.25, 0.5).collect();
    for t in arange(t0, t1 + 0.25, 0.5) {
        for &o in &os {
            let (y, x) = r.at(t, o);
            if y >= 0.0 && y < h && x >= 0.0 && x < w {
                mask.set(y as usize, x as usize, true);
            }
        }
    }
}

/// Brightness sums from t0 to t1 along the ray, `center` px to the side:
/// (band sum, band count, flank sum, flank count), see `_segment_sums`.
fn segment_sums(img: &Image, r: &Ray, t0: f64, t1: f64, core: i64, center: f64, s: &Settings) -> Option<[f64; 4]> {
    let (h, w) = (img.h as f64, img.w as f64);
    let ts: Vec<f64> = arange(t0, t1, 1.0).collect();
    let sample = |offsets: &[f64]| -> Vec<f64> {
        let mut v = Vec::with_capacity(ts.len() * offsets.len());
        for &t in &ts {
            for &o in offsets {
                let (y, x) = r.at(t, center + o);
                if y >= 0.0 && y < h && x >= 0.0 && x < w {
                    let p = *img.get(y as usize, x as usize) as f64;
                    if p.is_finite() {
                        v.push(p);
                    }
                }
            }
        }
        v
    };
    let band_off: Vec<f64> = (-core..=core).map(|o| o as f64).collect();
    let near = core as f64 + s.extend_flank_gap;
    let out: Vec<f64> = arange(near, near + s.extend_flank_width, 1.0).collect();
    let flank_off: Vec<f64> = out.iter().rev().map(|o| -o).chain(out.iter().copied()).collect();
    let band = sample(&band_off);
    let flank = sample(&flank_off);
    if band.len() < 10 || flank.len() < 10 {
        return None;
    }
    let fmed = median(&mut flank.clone());
    let mut dev: Vec<f64> = flank.iter().map(|v| (v - fmed).abs()).collect();
    let sigma = 1.4826 * median(&mut dev);
    if sigma <= 0.0 {
        return None;
    }
    let lim = s.extend_clip * sigma;
    let keep = |v: &&f64| (**v - fmed).abs() <= lim;
    let (bs, bn) = band.iter().filter(keep).fold((0.0, 0usize), |(a, n), v| (a + v, n + 1));
    let (fs, fnn) = flank.iter().filter(keep).fold((0.0, 0usize), |(a, n), v| (a + v, n + 1));
    if bn == 0 || fnn == 0 {
        return None;
    }
    Some([bs, bn as f64, fs, fnn as f64])
}

/// How far from t0 the image still shows the trail ("verified" mode).
fn verified_reach(img: &Image, r: &Ray, t0: f64, t_edge: f64, core: i64, s: &Settings) -> f64 {
    let spacing = 2.0 * (core as f64 + s.extend_flank_gap + s.extend_flank_width);
    let mut centers = vec![0.0];
    for k in 2..2 + s.extend_controls {
        centers.push(-(k as f64) * spacing);
        centers.push(k as f64 * spacing);
    }
    let mut acc = vec![[0f64; 4]; centers.len()];
    let mut scores: Vec<(f64, f64)> = Vec::new(); // (t1, significance so far)
    let mut t = t0;
    while t < t_edge {
        let t1 = (t + s.extend_segment).min(t_edge);
        for (a, &c) in acc.iter_mut().zip(&centers) {
            if let Some(v) = segment_sums(img, r, t, t1, core, c, s) {
                for k in 0..4 {
                    a[k] += v[k];
                }
            }
        }
        t = t1;
        if acc[0][1] == 0.0 || acc[0][3] == 0.0 {
            continue;
        }
        let excess = acc[0][0] / acc[0][1] - acc[0][2] / acc[0][3];
        let ctrl: Vec<f64> =
            acc[1..].iter().filter(|a| a[1] > 0.0 && a[3] > 0.0).map(|a| a[0] / a[1] - a[2] / a[3]).collect();
        if ctrl.len() < 4 {
            continue;
        }
        let noise = (ctrl.iter().map(|v| v * v).sum::<f64>() / ctrl.len() as f64).sqrt();
        if noise > 0.0 {
            scores.push((t1, excess / noise));
        }
    }
    // The farthest point still within extend_keep_fraction of the best score:
    // a trail that continues keeps the score up, one that ends makes it fall.
    let mut reach = t0;
    let best = scores.iter().map(|&(_, sc)| sc).fold(f64::NEG_INFINITY, f64::max);
    if best >= s.extend_min_significance {
        let keep = s.extend_min_significance.max(s.extend_keep_fraction * best);
        reach = scores.iter().filter(|&&(_, sc)| sc >= keep).map(|&(t1, _)| t1).fold(t0, f64::max);
    }
    if t_edge - reach <= s.extend_snap {
        reach = t_edge;
    }
    reach
}

/// Extend each kept line toward the frame edges. Returns (mask, pixels added).
pub fn extend_lines(mask: &Mask, image: Option<&Image>, lines: &[Line], s: &Settings) -> (Mask, usize) {
    let verified = match s.extend_mode {
        ExtendMode::Off => return (mask.clone(), 0),
        ExtendMode::Edge => false,
        ExtendMode::Verified => true,
    };
    if lines.is_empty() || (verified && image.is_none()) {
        return (mask.clone(), 0);
    }
    let mut out = mask.clone();
    for l in lines {
        let core = ((l.half - 2.0).round_ties_even() as i64).max(2);
        for sign in [1.0, -1.0] {
            let r = Ray { cy: l.cy, cx: l.cx, dy: sign * l.uy, dx: sign * l.ux, ny: l.ux, nx: -l.uy };
            let t0 = if sign > 0.0 { l.tb } else { -l.ta };
            let t_edge = edge_distance(r.cy, r.cx, r.dy, r.dx, mask.h, mask.w);
            if t_edge <= t0 {
                continue;
            }
            let reach = match image {
                Some(img) if verified => verified_reach(img, &r, t0, t_edge, core, s),
                _ => t_edge,
            };
            if reach > t0 {
                paint_band(&mut out, &r, t0, reach, l.half);
            }
        }
    }
    let added = out.count() - mask.count();
    (out, added)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gaussian noise (sigma 10 around 1000), deterministic.
    fn noise(w: usize, h: usize) -> Image {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut uniform = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        };
        let data = (0..w * h)
            .map(|_| {
                let (a, b) = (uniform(), uniform());
                (1000.0 + 10.0 * (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()) as f32
            })
            .collect();
        Image::from_vec(w, h, data)
    }

    /// Add a horizontal trail along row `y`, 7 px wide, from x0 to x1.
    fn add_trail(img: &mut Image, y: usize, x0: usize, x1: usize, amp: f32) {
        for yy in y - 3..=y + 3 {
            for x in x0..x1 {
                let i = img.idx(yy, x);
                img.data[i] += amp;
            }
        }
    }

    /// The detected part: x 900..1100 of row 400, as the line filter reports it.
    fn detected(w: usize, h: usize) -> (Mask, Line) {
        let mut m = Mask::new(w, h, false);
        for y in 396..=404 {
            for x in 900..1100 {
                m.set(y, x, true);
            }
        }
        (m, Line { cy: 400.0, cx: 1000.0, uy: 0.0, ux: 1.0, ta: -100.0, tb: 100.0, half: 5.0 })
    }

    fn reaches(m: &Mask, x: usize) -> bool {
        m.get(400, x).to_owned()
    }

    #[test]
    fn follows_a_faint_trail_and_stops_at_a_real_end() {
        let (w, h) = (2000, 800);
        let verified = Settings { extend_mode: ExtendMode::Verified, ..Settings::default() };
        let (mask, line) = detected(w, h);

        // A 0.3 sigma trail across the whole frame is followed to both edges.
        let mut img = noise(w, h);
        add_trail(&mut img, 400, 0, w, 3.0);
        let (out, added) = extend_lines(&mask, Some(&img), &[line], &verified);
        assert!(added > 0);
        assert!(reaches(&out, 0) && reaches(&out, w - 1), "faint trail not followed to the edges");

        // A trail that ends just past the detected part is not extended far.
        let mut img = noise(w, h);
        add_trail(&mut img, 400, 850, 1150, 30.0);
        let (out, _) = extend_lines(&mask, Some(&img), &[line], &verified);
        assert!(!reaches(&out, 400) && !reaches(&out, 1600), "extended past the trail's end");

        // "edge" always goes to both edges, with or without an image.
        let edge = Settings { extend_mode: ExtendMode::Edge, ..Settings::default() };
        let (out, _) = extend_lines(&mask, None, &[line], &edge);
        assert!(reaches(&out, 0) && reaches(&out, w - 1));
    }
}
