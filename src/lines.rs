//! Straight-line filter — port of `_keep_straight_lines` and its helpers in
//! the Python app. Keeps only the straight, trail-like lines in the mask;
//! curved or short detections such as nebula filaments and galaxy dust
//! lanes are dropped. A trail crossing a filament keeps its trail pixels.

use crate::extend::Line;
use crate::grid::Mask;
use crate::morph::label8;
use crate::pipeline::Settings;

/// numpy-style median of f64 values (mean of the two middle values for even
/// lengths). Reorders `v`.
fn median64(v: &mut [f64]) -> f64 {
    let n = v.len();
    if n == 0 {
        return f64::NAN;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

fn mean(v: impl Iterator<Item = f64>) -> f64 {
    let (mut s, mut n) = (0.0, 0usize);
    for x in v {
        s += x;
        n += 1;
    }
    s / n as f64
}

/// Centroid and unit direction (uy, ux) of the points' principal axis
/// (`_principal_axis`). Returns (cy, cx, uy, ux).
fn principal_axis(ys: &[f64], xs: &[f64]) -> (f64, f64, f64, f64) {
    let cy = mean(ys.iter().copied());
    let cx = mean(xs.iter().copied());
    let syy = mean(ys.iter().map(|&y| (y - cy) * (y - cy)));
    let sxx = mean(xs.iter().map(|&x| (x - cx) * (x - cx)));
    let sxy = mean(ys.iter().zip(xs).map(|(&y, &x)| (x - cx) * (y - cy)));
    let a = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    (cy, cx, a.sin(), a.cos())
}

/// Peak of a straight-line Hough transform (1-degree angles, 2 px distance
/// bins) as (py, px, uy, ux): a point on the line and its unit direction
/// (`_strongest_line`). Ties go to the first angle / distance bin.
fn strongest_line(ys: &[f64], xs: &[f64]) -> (f64, f64, f64, f64) {
    let (mut best, mut best_k, mut best_b) = (-1i64, 0usize, 0i64);
    let mut bins = vec![0i64; ys.len()];
    let mut counts: Vec<i64> = Vec::new();
    for k in 0..180usize {
        let th = (k as f64).to_radians();
        let (c, s) = (th.cos(), th.sin());
        let (mut lo, mut hi) = (i64::MAX, i64::MIN);
        for (b, (&y, &x)) in bins.iter_mut().zip(ys.iter().zip(xs)) {
            *b = ((x * c + y * s) / 2.0).floor() as i64;
            lo = lo.min(*b);
            hi = hi.max(*b);
        }
        counts.clear();
        counts.resize((hi - lo + 1) as usize, 0);
        for &b in &bins {
            counts[(b - lo) as usize] += 1;
        }
        let (mut i, mut ci) = (0usize, counts[0]);
        for (j, &v) in counts.iter().enumerate() {
            if v > ci {
                i = j;
                ci = v;
            }
        }
        if ci > best {
            best = ci;
            best_k = k;
            best_b = i as i64 + lo;
        }
    }
    let th = (best_k as f64).to_radians();
    let rho = (best_b as f64 + 0.5) * 2.0;
    (rho * th.sin(), rho * th.cos(), th.cos(), -th.sin())
}

/// RMS and largest deviation (px) of the center line from a fitted straight
/// line (`_centerline_wander`). `t` must be sorted ascending.
fn centerline_wander(t: &[f64], s: &[f64], bin: f64) -> (f64, f64) {
    let t0 = t.iter().copied().fold(f64::INFINITY, f64::min);
    let (mut tc, mut cen) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < t.len() {
        let b = ((t[i] - t0) / bin).floor();
        let mut j = i;
        while j < t.len() && ((t[j] - t0) / bin).floor() == b {
            j += 1;
        }
        if j - i >= 5 {
            tc.push(mean(t[i..j].iter().copied()));
            cen.push(median64(&mut s[i..j].to_vec()));
        }
        i = j;
    }
    if tc.len() < 3 {
        return (0.0, 0.0);
    }
    let tm = mean(tc.iter().copied());
    let cm = mean(cen.iter().copied());
    let num: f64 = tc.iter().zip(&cen).map(|(&a, &b)| (a - tm) * (b - cm)).sum();
    let den: f64 = tc.iter().map(|&a| (a - tm) * (a - tm)).sum();
    let slope = num / den.max(1e-12);
    let r: Vec<f64> = tc.iter().zip(&cen).map(|(&a, &b)| b - (cm + slope * (a - tm))).collect();
    let rms = mean(r.iter().map(|v| v * v)).sqrt();
    let dev = r.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    (rms, dev)
}

/// Returns (filtered mask, regions dropped entirely, the kept lines).
pub fn keep_straight_lines(mask: &Mask, s: &Settings) -> (Mask, usize, Vec<Line>) {
    let (w, h) = (mask.w, mask.h);
    let (labels, n) = label8(mask);
    let mut out = Mask::new(w, h, false);
    let mut lines = Vec::new();
    if n == 0 {
        return (out, 0, lines);
    }
    // Pixels of each region in raster order, like regionprops' coords.
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); n + 1];
    for (i, &l) in labels.iter().enumerate() {
        if l != 0 {
            members[l as usize].push(i);
        }
    }
    let m = s.line_edge_margin;
    let bin = s.line_bin;
    let mut n_removed = 0;
    for pix in members.iter().skip(1) {
        let ys: Vec<f64> = pix.iter().map(|&i| (i / w) as f64).collect();
        let xs: Vec<f64> = pix.iter().map(|&i| (i % w) as f64).collect();
        let oy = ys.iter().copied().fold(f64::INFINITY, f64::min);
        let ox = xs.iter().copied().fold(f64::INFINITY, f64::min);
        let ly: Vec<f64> = ys.iter().map(|&y| y - oy).collect();
        let lx: Vec<f64> = xs.iter().map(|&x| x - ox).collect();
        let np = pix.len();
        let mut pool = vec![true; np];
        let mut kept = false;
        let reaches_edge = |sel: Vec<usize>| {
            sel.into_iter().any(|k| {
                let (y, x) = (ys[k], xs[k]);
                y <= m || y >= (h - 1) as f64 - m || x <= m || x >= (w - 1) as f64 - m
            })
        };
        for _ in 0..s.line_max_per_region {
            let idx: Vec<usize> = (0..np).filter(|&k| pool[k]).collect();
            if idx.len() < s.line_min_pixels {
                break;
            }
            let sy: Vec<f64> = idx.iter().map(|&k| ly[k]).collect();
            let sx: Vec<f64> = idx.iter().map(|&k| lx[k]).collect();
            let (mut py, mut px, mut uy, mut ux) = strongest_line(&sy, &sx);
            // Refine on the pixels close to the line (2 passes).
            for _ in 0..2 {
                let near: Vec<usize> = (0..np)
                    .filter(|&k| pool[k] && ((lx[k] - px) * -uy + (ly[k] - py) * ux).abs() <= 10.0)
                    .collect();
                if near.len() < 50 {
                    break;
                }
                let ny: Vec<f64> = near.iter().map(|&k| ly[k]).collect();
                let nx: Vec<f64> = near.iter().map(|&k| lx[k]).collect();
                (py, px, uy, ux) = principal_axis(&ny, &nx);
            }
            let t: Vec<f64> = (0..np).map(|k| (lx[k] - px) * ux + (ly[k] - py) * uy).collect();
            let sd: Vec<f64> = (0..np).map(|k| (lx[k] - px) * -uy + (ly[k] - py) * ux).collect();
            // Line width: pixels per `bin` px of length, median over its length.
            let mut nb: Vec<i64> = (0..np)
                .filter(|&k| pool[k] && sd[k].abs() <= 60.0)
                .map(|k| (t[k] / bin).floor() as i64)
                .collect();
            if nb.is_empty() {
                break;
            }
            nb.sort_unstable();
            let mut counts: Vec<f64> = Vec::new();
            let mut i = 0;
            while i < nb.len() {
                let mut j = i;
                while j < nb.len() && nb[j] == nb[i] {
                    j += 1;
                }
                counts.push((j - i) as f64);
                i = j;
            }
            let half = 0.5 * median64(&mut counts) / bin + 2.0;
            let mut band: Vec<bool> = (0..np).map(|k| pool[k] && sd[k].abs() <= half).collect();
            let mut order: Vec<usize> = (0..np).filter(|&k| band[k]).collect();
            if order.is_empty() {
                break;
            }
            // Longest stretch without a gap over line_max_gap px.
            order.sort_by(|&a, &b| t[a].total_cmp(&t[b])); // stable
            let tt: Vec<f64> = order.iter().map(|&k| t[k]).collect();
            let (mut best_a, mut best_b, mut a) = (0usize, 0usize, 0usize);
            let mut best_ext = f64::NEG_INFINITY;
            for i in 0..tt.len() {
                let last = i + 1 == tt.len();
                if last || tt[i + 1] - tt[i] > s.line_max_gap {
                    if tt[i] - tt[a] > best_ext {
                        best_ext = tt[i] - tt[a];
                        best_a = a;
                        best_b = i;
                    }
                    a = i + 1;
                }
            }
            let run = &order[best_a..=best_b];
            let (ta, tb) = (tt[best_a], tt[best_b]);
            let rt: Vec<f64> = run.iter().map(|&k| t[k]).collect();
            let rs: Vec<f64> = run.iter().map(|&k| sd[k]).collect();
            let (rms, dev) = centerline_wander(&rt, &rs, bin);
            let edge_a = reaches_edge(run.iter().copied().filter(|&k| t[k] <= ta + bin).collect());
            let edge_b = reaches_edge(run.iter().copied().filter(|&k| t[k] >= tb - bin).collect());
            // Short lines: a corner clip, or very straight and long enough
            // (shorter when one end runs into the frame edge).
            let very_straight = rms <= s.line_short_max_rms && dev <= s.line_short_max_deviation;
            let short_min = if edge_a || edge_b { s.line_edge_min_length } else { s.line_interior_min_length };
            if rms <= s.line_max_rms
                && dev <= s.line_max_deviation
                && (tb - ta >= s.line_min_length || (edge_a && edge_b) || (very_straight && tb - ta >= short_min))
            {
                for k in 0..np {
                    if pool[k] && t[k] >= ta - bin && t[k] <= tb + bin && sd[k].abs() <= half + s.line_keep_pad {
                        out.data[pix[k]] = true;
                        band[k] = true;
                    }
                }
                kept = true;
                lines.push(Line { cy: py + oy, cx: px + ox, uy, ux, ta, tb, half });
            }
            for k in 0..np {
                if band[k] {
                    pool[k] = false;
                }
            }
        }
        if !kept {
            n_removed += 1;
        }
    }
    (out, n_removed, lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Thick line from (y0, x0) to (y1, x1), `half` px either side.
    fn draw(m: &mut Mask, (y0, x0): (f64, f64), (y1, x1): (f64, f64), half: f64) {
        let n = ((y1 - y0).hypot(x1 - x0) * 2.0) as usize;
        for i in 0..=n {
            let f = i as f64 / n as f64;
            let (cy, cx) = (y0 + f * (y1 - y0), x0 + f * (x1 - x0));
            for dy in -(half as i64)..=(half as i64) {
                for dx in -(half as i64)..=(half as i64) {
                    let (y, x) = (cy as i64 + dy, cx as i64 + dx);
                    if y >= 0 && x >= 0 && (y as usize) < m.h && (x as usize) < m.w {
                        m.set(y as usize, x as usize, true);
                    }
                }
            }
        }
    }

    /// Arc of radius `r` around (cy, cx) from angle a0 to a1 (radians).
    fn arc(m: &mut Mask, (cy, cx): (f64, f64), r: f64, a0: f64, a1: f64) {
        let steps = 200;
        for i in 0..steps {
            let (p, q) = (a0 + (a1 - a0) * i as f64 / steps as f64, a0 + (a1 - a0) * (i + 1) as f64 / steps as f64);
            draw(m, (cy + r * p.sin(), cx + r * p.cos()), (cy + r * q.sin(), cx + r * q.cos()), 5.0);
        }
    }

    #[test]
    fn keeps_trails_drops_filaments() {
        let s = Settings::default();
        // A straight trail across the frame is kept whole.
        let mut m = Mask::new(1200, 1000, false);
        draw(&mut m, (100.0, 50.0), (900.0, 1150.0), 6.0);
        let (out, removed, _) = keep_straight_lines(&m, &s);
        assert_eq!(removed, 0);
        assert_eq!(out.count(), m.count());

        // A curved filament (1000 px of arc, 30 degrees bend) is dropped.
        let mut f = Mask::new(1200, 1000, false);
        arc(&mut f, (2400.0, 600.0), 2000.0, -1.83, -1.31);
        let (out, removed, _) = keep_straight_lines(&f, &s);
        assert_eq!(removed, 1);
        assert_eq!(out.count(), 0);

        // A trail crossing the filament keeps the trail and loses the arc.
        let mut both = f.clone();
        both.or_assign(&m);
        let (out, _, _) = keep_straight_lines(&both, &s);
        let trail_kept = m.data.iter().zip(&out.data).filter(|&(&a, &b)| a && b).count();
        let arc_kept = f.data.iter().zip(&m.data).zip(&out.data).filter(|&((&a, &t), &o)| a && !t && o).count();
        assert!(trail_kept as f64 >= 0.98 * m.count() as f64, "trail kept {trail_kept} of {}", m.count());
        assert!(arc_kept as f64 <= 0.05 * f.count() as f64, "arc kept {arc_kept} of {}", f.count());
    }
}
