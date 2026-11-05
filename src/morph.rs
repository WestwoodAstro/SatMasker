//! Binary morphology, connected components and region shape measurements.
//! Semantics follow scipy.ndimage / scikit-image as used by the Python app:
//! pixels outside the image count as background (border_value = 0).

use crate::grid::Mask;
use rayon::prelude::*;

/// 4-connected (cross) dilation repeated `iterations` times
/// (scipy `binary_dilation(mask, iterations=n)`).
pub fn dilate_cross(mask: &Mask, iterations: usize) -> Mask {
    let (w, h) = (mask.w, mask.h);
    let mut cur = mask.clone();
    for _ in 0..iterations {
        let src = &cur.data;
        let mut out = src.clone();
        out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (x, o) in row.iter_mut().enumerate() {
                let i = y * w + x;
                if src[i] {
                    continue;
                }
                if (x > 0 && src[i - 1])
                    || (x + 1 < w && src[i + 1])
                    || (y > 0 && src[i - w])
                    || (y + 1 < h && src[i + w])
                {
                    *o = true;
                }
            }
        });
        cur.data = out;
    }
    cur
}

/// Horizontal half-widths of a scikit-image `disk(radius)` per row offset.
fn disk_half_widths(radius: usize) -> Vec<(isize, usize)> {
    let r = radius as isize;
    (-r..=r)
        .map(|dy| {
            let mut hw = 0usize;
            while ((hw + 1) * (hw + 1)) as isize + dy * dy <= r * r {
                hw += 1;
            }
            (dy, hw)
        })
        .collect()
}

/// Running OR (dilate) or AND (erode) over a horizontal window of half-width
/// `hw` for every row; outside the image counts as false.
fn horizontal(mask: &[bool], w: usize, h: usize, hw: usize, erode: bool) -> Vec<bool> {
    let mut out = vec![false; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, o)| {
        let row = &mask[y * w..(y + 1) * w];
        // prefix count of true pixels
        let mut pre = vec![0u32; w + 1];
        for x in 0..w {
            pre[x + 1] = pre[x] + row[x] as u32;
        }
        for (x, v) in o.iter_mut().enumerate() {
            let lo = x as isize - hw as isize;
            let hi = x + hw;
            let a = lo.max(0) as usize;
            let b = hi.min(w - 1);
            let n = pre[b + 1] - pre[a];
            *v = if erode { lo >= 0 && hi < w && n as usize == 2 * hw + 1 } else { n > 0 };
        }
    });
    out
}

fn disk_op(mask: &[bool], w: usize, h: usize, radius: usize, erode: bool) -> Vec<bool> {
    let rows = disk_half_widths(radius);
    let mut widths: Vec<usize> = rows.iter().map(|&(_, hw)| hw).collect();
    widths.sort_unstable();
    widths.dedup();
    let passes: Vec<(usize, Vec<bool>)> =
        widths.par_iter().map(|&hw| (hw, horizontal(mask, w, h, hw, erode))).collect();
    let pass_for = |hw: usize| &passes.iter().find(|p| p.0 == hw).unwrap().1;
    let mut out = vec![erode; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, o)| {
        for &(dy, hw) in &rows {
            let p = pass_for(hw);
            let sy = y as isize + dy;
            let inside = sy >= 0 && (sy as usize) < h;
            if !inside {
                if erode {
                    o.iter_mut().for_each(|v| *v = false);
                }
                continue;
            }
            let src = &p[sy as usize * w..(sy as usize + 1) * w];
            if erode {
                for (a, &b) in o.iter_mut().zip(src) {
                    *a &= b;
                }
            } else {
                for (a, &b) in o.iter_mut().zip(src) {
                    *a |= b;
                }
            }
        }
    });
    out
}

/// scipy `binary_closing(mask, structure=disk(radius))`: dilation, then
/// erosion, both with pixels outside the image treated as background.
pub fn close_disk(mask: &Mask, radius: usize) -> Mask {
    if radius == 0 {
        return mask.clone();
    }
    let d = disk_op(&mask.data, mask.w, mask.h, radius, false);
    let e = disk_op(&d, mask.w, mask.h, radius, true);
    Mask::from_vec(mask.w, mask.h, e)
}

/// 8-connected component labels (0 = background), numbered in raster order
/// of each component's first pixel, like scikit-image `label`.
pub fn label8(mask: &Mask) -> (Vec<u32>, usize) {
    let (w, h) = (mask.w, mask.h);
    let mut parent: Vec<u32> = vec![0];
    let mut prov = vec![0u32; w * h];
    fn find(parent: &mut [u32], mut a: u32) -> u32 {
        while parent[a as usize] != a {
            let p = parent[a as usize];
            parent[a as usize] = parent[p as usize];
            a = p;
        }
        a
    }
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if !mask.data[i] {
                continue;
            }
            let mut best = 0u32;
            let mut neigh = [0u32; 4];
            let mut k = 0;
            if x > 0 && prov[i - 1] != 0 {
                neigh[k] = prov[i - 1];
                k += 1;
            }
            if y > 0 {
                let up = i - w;
                if x > 0 && prov[up - 1] != 0 {
                    neigh[k] = prov[up - 1];
                    k += 1;
                }
                if prov[up] != 0 {
                    neigh[k] = prov[up];
                    k += 1;
                }
                if x + 1 < w && prov[up + 1] != 0 {
                    neigh[k] = prov[up + 1];
                    k += 1;
                }
            }
            for &n in &neigh[..k] {
                let r = find(&mut parent, n);
                if best == 0 || r < best {
                    best = r;
                }
            }
            if best == 0 {
                let id = parent.len() as u32;
                parent.push(id);
                prov[i] = id;
            } else {
                for &n in &neigh[..k] {
                    let r = find(&mut parent, n);
                    if r != best {
                        parent[r as usize] = best;
                    }
                }
                prov[i] = best;
            }
        }
    }
    // Final labels in raster order of first appearance.
    let mut remap = vec![0u32; parent.len()];
    let mut next = 0u32;
    for v in prov.iter_mut() {
        if *v == 0 {
            continue;
        }
        let r = find(&mut parent, *v) as usize;
        if remap[r] == 0 {
            next += 1;
            remap[r] = next;
        }
        *v = remap[r];
    }
    (prov, next as usize)
}

/// Shape statistics of one labeled region (scikit-image regionprops subset).
#[derive(Clone, Debug, Default)]
pub struct Region {
    pub label: u32,
    pub area: usize,
    pub cy: f64,
    pub cx: f64,
    pub axis_major_length: f64,
    pub axis_minor_length: f64,
    pub eccentricity: f64,
}

pub fn regions(labels: &[u32], n: usize, w: usize) -> Vec<Region> {
    let mut acc = vec![[0f64; 6]; n + 1]; // count, sy, sx, syy, sxx, sxy
    for (i, &l) in labels.iter().enumerate() {
        if l == 0 {
            continue;
        }
        let (y, x) = ((i / w) as f64, (i % w) as f64);
        let a = &mut acc[l as usize];
        a[0] += 1.0;
        a[1] += y;
        a[2] += x;
        a[3] += y * y;
        a[4] += x * x;
        a[5] += y * x;
    }
    (1..=n)
        .map(|l| {
            let [c, sy, sx, syy, sxx, sxy] = acc[l];
            let (cy, cx) = (sy / c, sx / c);
            let vyy = syy / c - cy * cy;
            let vxx = sxx / c - cx * cx;
            let vxy = sxy / c - cy * cx;
            let mean = (vyy + vxx) / 2.0;
            let d = (((vyy - vxx) / 2.0).powi(2) + vxy * vxy).sqrt();
            let l1 = (mean + d).max(0.0);
            let l2 = (mean - d).max(0.0);
            Region {
                label: l as u32,
                area: c as usize,
                cy,
                cx,
                axis_major_length: 4.0 * l1.sqrt(),
                axis_minor_length: 4.0 * l2.sqrt(),
                eccentricity: if l1 == 0.0 { 0.0 } else { (1.0 - l2 / l1).max(0.0).sqrt() },
            }
        })
        .collect()
}

/// Drop components whose fitted-ellipse major axis is shorter than
/// `min_length` or whose eccentricity is below `min_eccentricity`
/// (the app's shape filter). Returns (filtered mask, components dropped).
pub fn drop_short_components(mask: &Mask, min_length: f64, min_eccentricity: f64) -> (Mask, usize) {
    if min_length <= 0.0 && min_eccentricity <= 0.0 {
        return (mask.clone(), 0);
    }
    let (labels, n) = label8(mask);
    if n == 0 {
        return (mask.clone(), 0);
    }
    let mut keep = vec![false; n + 1];
    let mut dropped = 0;
    for r in regions(&labels, n, mask.w) {
        let length = if r.axis_major_length.is_finite() { r.axis_major_length } else { 0.0 };
        let ecc = if r.eccentricity.is_finite() { r.eccentricity } else { 0.0 };
        if length < min_length || ecc < min_eccentricity {
            dropped += 1;
        } else {
            keep[r.label as usize] = true;
        }
    }
    let data = labels.iter().map(|&l| l != 0 && keep[l as usize]).collect();
    (Mask::from_vec(mask.w, mask.h, data), dropped)
}

/// scikit-image `draw.line` (Bresenham) from (r0, c0) to (r1, c1).
pub fn draw_line(r0: i64, c0: i64, r1: i64, c1: i64) -> Vec<(i64, i64)> {
    let (mut r, mut c) = (r0, c0);
    let mut dr = (r1 - r0).abs();
    let mut dc = (c1 - c0).abs();
    let mut sc = if c1 - c > 0 { 1 } else { -1 };
    let mut sr = if r1 - r > 0 { 1 } else { -1 };
    let steep = dr > dc;
    if steep {
        std::mem::swap(&mut c, &mut r);
        std::mem::swap(&mut dc, &mut dr);
        std::mem::swap(&mut sc, &mut sr);
    }
    let mut d = 2 * dr - dc;
    let mut pts = Vec::with_capacity(dc as usize + 1);
    for _ in 0..dc {
        pts.push(if steep { (c, r) } else { (r, c) });
        while d >= 0 {
            r += sr;
            d -= 2 * dc;
        }
        c += sc;
        d += 2 * dr;
    }
    pts.push((r1, c1));
    pts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask(w: usize, h: usize, on: &[(usize, usize)]) -> Mask {
        let mut m = Mask::new(w, h, false);
        for &(y, x) in on {
            m.set(y, x, true);
        }
        m
    }

    #[test]
    fn closing_matches_scipy_reference() {
        // Reference values from scipy.ndimage.binary_closing(m, disk(3)).
        // 1-px line with a 3-px gap: unchanged (the gap is not bridged).
        let line: Vec<(usize, usize)> = (10..20).chain(23..33).map(|x| (20, x)).collect();
        let c = close_disk(&mask(40, 40, &line), 3);
        assert_eq!(c.count(), 20);
        assert!(!*c.get(20, 21));
        // 3-px-thick bars plus a border pixel: 63 pixels, border pixel gone
        // (erosion treats outside the image as background).
        let mut on: Vec<(usize, usize)> =
            (19..22).flat_map(|y| (10..20).chain(23..33).map(move |x| (y, x))).collect();
        on.push((0, 5));
        let c = close_disk(&mask(40, 40, &on), 3);
        assert_eq!(c.count(), 63);
        assert!(!*c.get(0, 5));
    }

    #[test]
    fn labels_follow_raster_order_and_8_connectivity() {
        let m = mask(6, 4, &[(0, 4), (1, 3), (2, 0), (3, 1)]);
        let (l, n) = label8(&m);
        assert_eq!(n, 2);
        assert_eq!(l[4], 1); // (0,4) appears first in raster order
        assert_eq!(l[6 + 3], 1); // diagonal neighbor joins it
        assert_eq!(l[2 * 6], 2);
    }

    #[test]
    fn line_matches_skimage_endpoints_and_length() {
        let pts = draw_line(0, 0, 3, 7);
        assert_eq!(pts.first(), Some(&(0, 0)));
        assert_eq!(pts.last(), Some(&(3, 7)));
        assert_eq!(pts.len(), 8);
    }

    #[test]
    fn straight_line_region_is_long_and_eccentric() {
        let m = mask(200, 10, &(0..150).map(|x| (5, x)).collect::<Vec<_>>());
        let (l, n) = label8(&m);
        let r = &regions(&l, n, 200)[0];
        assert!((r.axis_major_length - 4.0 * ((150f64 * 150.0 - 1.0) / 12.0).sqrt()).abs() < 1e-6);
        assert!(r.eccentricity > 0.999);
    }
}
