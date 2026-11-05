//! Diffraction-spike filter — port of `_drop_diffraction_spikes` /
//! `_ray_fades` in the Python app. Removes masked lines that run through a
//! bright star in both directions and fade with distance from it.

use crate::grid::{Image, Mask};
use crate::morph::{drop_short_components, label8, regions};
use crate::pipeline::{Settings, median};

/// Round half to even, like numpy.rint.
#[inline]
fn rint(v: f64) -> f64 {
    v.round_ties_even()
}

fn ray_fades(z: &Image, sy: f64, sx: f64, uy: f64, ux: f64, t0: f64, t1: f64, s: &Settings) -> bool {
    let tol = s.spike_axis_tolerance;
    let n = ((t1 - t0).max(0.0)).ceil() as usize;
    let ts: Vec<f64> = (0..n).map(|i| t0 + i as f64).filter(|&t| t < t1).collect();
    let sample = |t: f64, offset: f64| -> f32 {
        let yy = rint(sy + t * uy - offset * ux);
        let xx = rint(sx + t * ux + offset * uy);
        if yy >= 0.0 && yy < z.h as f64 && xx >= 0.0 && xx < z.w as f64 {
            *z.get(yy as usize, xx as usize)
        } else {
            f32::NAN
        }
    };
    let band: Vec<f64> = {
        let lo = -(tol as i64) - 2;
        let hi = tol as i64 + 2;
        (lo..=hi).map(|o| o as f64).collect()
    };
    let shift = 2.0 * tol + 12.0;
    let nanmax = |vals: &mut dyn Iterator<Item = f32>| -> f32 {
        let mut m = f32::NAN;
        for v in vals {
            if !v.is_nan() && (m.is_nan() || v > m) {
                m = v;
            }
        }
        m
    };
    let mut contrast: Vec<f32> = Vec::with_capacity(ts.len());
    for &t in &ts {
        let center = nanmax(&mut band.iter().map(|&o| sample(t, o)));
        let left = nanmax(&mut band.iter().map(|&o| sample(t, o - shift)));
        let right = nanmax(&mut band.iter().map(|&o| sample(t, o + shift)));
        let c = center - 0.5 * (left + right);
        if c.is_finite() {
            contrast.push(c);
        }
    }
    if contrast.len() < 15 {
        return false;
    }
    let third = contrast.len() / 3;
    let near = median(&mut contrast[..third].to_vec()) as f64;
    let len = contrast.len();
    let far = median(&mut contrast[len - third..].to_vec()) as f64;
    far < s.spike_decay_ratio * near.max(1e-6)
}

/// Principal eigenvector of [[a, b], [b, c]] (unit length).
fn principal_axis(a: f64, b: f64, c: f64) -> (f64, f64) {
    let mean = (a + c) / 2.0;
    let d = (((a - c) / 2.0).powi(2) + b * b).sqrt();
    let l1 = mean + d;
    let (vy, vx) = if b.abs() > 1e-12 {
        (l1 - c, b)
    } else if a >= c {
        (1.0, 0.0)
    } else {
        (0.0, 1.0)
    };
    let n = (vy * vy + vx * vx).sqrt();
    if n == 0.0 { (1.0, 0.0) } else { (vy / n, vx / n) }
}

/// Global robust z-score of the frame (median / MAD), like the Python filter.
pub fn global_z(image: &Image) -> Image {
    let clean: Vec<f32> = image.data.iter().map(|&v| if v.is_finite() { v } else { 0.0 }).collect();
    let med = median(&mut clean.clone());
    let mut dev: Vec<f32> = clean.iter().map(|&v| (v - med).abs()).collect();
    let mad = median(&mut dev);
    let sigma = if mad > 0.0 { 1.4826 * mad as f64 } else { std(&clean).max(1.0) };
    let sigma = sigma as f32;
    Image::from_vec(image.w, image.h, clean.iter().map(|&v| (v - med) / sigma).collect())
}

fn std(v: &[f32]) -> f64 {
    let n = v.len() as f64;
    let mean = v.iter().map(|&x| x as f64).sum::<f64>() / n;
    let var = v.iter().map(|&x| (x as f64 - mean).powi(2)).sum::<f64>() / n;
    let s = var.sqrt();
    if s == 0.0 { 1.0 } else { s }
}

/// Returns (filtered mask, spike pairs removed).
pub fn drop_diffraction_spikes(mask: &Mask, image: &Image, s: &Settings) -> (Mask, usize) {
    let z = global_z(image);

    // Bright stars: compact blobs far above the background.
    let bright = z.threshold(s.spike_star_min_sigma);
    let (blabels, bn) = label8(&bright);
    let mut stars = Vec::new();
    for r in regions(&blabels, bn, z.w) {
        if r.area < 9 {
            continue;
        }
        let length = r.axis_major_length;
        if length > 200.0 || (length > 80.0 && r.eccentricity > 0.97) {
            continue;
        }
        stars.push((r.cy, r.cx, (r.area as f64 / std::f64::consts::PI).sqrt()));
    }
    let mut ys = Vec::new();
    let mut xs = Vec::new();
    for (i, &v) in mask.data.iter().enumerate() {
        if v {
            ys.push((i / mask.w) as f64);
            xs.push((i % mask.w) as f64);
        }
    }
    if stars.is_empty() || ys.is_empty() {
        return (mask.clone(), 0);
    }

    let tol = s.spike_axis_tolerance;
    let mut out = mask.clone();
    let mut n_spikes = 0usize;
    for &(sy, sx, radius) in &stars {
        let inner = (2.5 * radius).max(20.0);
        // Mask pixels near this star (but outside its core).
        let mut dy = Vec::new();
        let mut dx = Vec::new();
        let mut pidx = Vec::new();
        for k in 0..ys.len() {
            let (a, b) = (ys[k] - sy, xs[k] - sx);
            let rho = (a * a + b * b).sqrt();
            if rho > inner && rho <= s.spike_max_reach {
                dy.push(a);
                dx.push(b);
                pidx.push(k);
            }
        }
        if dy.len() < 60 {
            continue;
        }
        let m = dy.len();
        let mut alive = vec![true; m];
        let theta: Vec<f64> = (0..m).map(|k| dy[k].atan2(dx[k]).to_degrees().rem_euclid(180.0)).collect();
        let bins: Vec<i64> = theta.iter().map(|t| ((t / 2.0).floor() as i64).rem_euclid(90)).collect();
        let mut hist = vec![0usize; 90];
        for &b in &bins {
            hist[b as usize] += 1;
        }
        let mut order: Vec<usize> = (0..90).collect();
        order.sort_by(|&a, &b| hist[b].cmp(&hist[a]));
        for &b in order.iter().take(12) {
            if hist[b] < 60 {
                break;
            }
            let near_bin: Vec<usize> = (0..m)
                .filter(|&k| alive[k] && ((bins[k] - b as i64 + 90).rem_euclid(180) - 90).abs() <= 1)
                .collect();
            if near_bin.len() < 60 {
                continue;
            }
            let phi = (2.0 * b as f64 + 1.0).to_radians();
            let (mut uy, mut ux) = (phi.sin(), phi.cos());
            // Refine the axis: principal direction of nearby pixels, forced
            // through the star, tightening the band each pass.
            let mut refined = true;
            for width in [4.0 * tol, 2.0 * tol, tol] {
                let (mut a, mut bb, mut c, mut cnt) = (0.0, 0.0, 0.0, 0usize);
                for k in 0..m {
                    if alive[k] && (dy[k] * ux - dx[k] * uy).abs() <= width {
                        a += dy[k] * dy[k];
                        bb += dy[k] * dx[k];
                        c += dx[k] * dx[k];
                        cnt += 1;
                    }
                }
                if cnt < 60 {
                    refined = false;
                    break;
                }
                (uy, ux) = principal_axis(a, bb, c);
            }
            if !refined {
                continue;
            }
            let along: Vec<f64> = (0..m).map(|k| dy[k] * uy + dx[k] * ux).collect();
            let on_line: Vec<bool> = (0..m).map(|k| alive[k] && (dy[k] * ux - dx[k] * uy).abs() <= tol).collect();
            let mut arms: Vec<Vec<usize>> = Vec::new();
            let mut reach: Vec<f64> = Vec::new();
            for sign in [1.0f64, -1.0] {
                let mut arm: Vec<usize> = (0..m).filter(|&k| on_line[k] && sign * along[k] > 0.0).collect();
                if arm.len() < 30 {
                    break;
                }
                arm.sort_by(|&p, &q| (sign * along[p]).total_cmp(&(sign * along[q])));
                let mut t: Vec<f64> = arm.iter().map(|&k| sign * along[k]).collect();
                if t[0] > inner + 30.0 {
                    break;
                }
                if let Some(g) = (1..t.len()).find(|&i| t[i] - t[i - 1] > 40.0) {
                    arm.truncate(g);
                    t.truncate(g);
                }
                if t[t.len() - 1] - t[0] < 40.0
                    || !ray_fades(&z, sy, sx, sign * uy, sign * ux, t[0], t[t.len() - 1], s)
                {
                    break;
                }
                reach.push(t[t.len() - 1]);
                arms.push(arm);
            }
            if arms.len() == 2 {
                let (rmin, rmax) = (reach[0].min(reach[1]), reach[0].max(reach[1]));
                if rmin >= 0.4 * rmax {
                    for arm in &arms {
                        for &k in arm {
                            let p = pidx[k];
                            out.set(ys[p] as usize, xs[p] as usize, false);
                            alive[k] = false;
                        }
                    }
                    n_spikes += 1;
                }
            }
        }
    }
    if n_spikes > 0 {
        let (o, _) = drop_short_components(&out, s.min_trail_length, s.min_trail_eccentricity);
        out = o;
    }
    (out, n_spikes)
}
