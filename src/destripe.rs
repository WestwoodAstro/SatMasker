//! Row / column pattern removal — port of `_destripe` / `_block_background`
//! in the Python app. CMOS sensors add a small offset to each row (and
//! column) that changes from frame to frame: horizontal banding. A slightly
//! bright band looks like a faint horizontal trail, so before detection each
//! row's and then each column's offset is measured on the frame minus its
//! large-scale background and subtracted. This is done separately for each
//! position of a 2x2 color filter pattern: a raw color frame's rows mix two
//! colors whose levels can differ a lot, which makes a full row's median
//! jump between them and would create banding instead of removing it. On
//! mono frames the result is the same. Detection only: the cleaned output
//! is written from the untouched frame.

use crate::grid::Image;
use rayon::prelude::*;

/// numpy-style median of the finite values (mean of the two middle ones for
/// an even count); None when there are none. Reorders `v`.
fn finite_median(v: &mut Vec<f64>) -> Option<f64> {
    v.retain(|x| x.is_finite());
    if v.is_empty() {
        return None;
    }
    // Select the middle value(s) instead of sorting everything.
    let n = v.len();
    let (left, &mut hi, _) = v.select_nth_unstable_by(n / 2, |a, b| a.total_cmp(b));
    Some(if n % 2 == 1 { hi } else { (left.iter().copied().fold(f64::NEG_INFINITY, f64::max) + hi) / 2.0 })
}

/// Cell index pair and weight along one axis, for interpolating between the
/// centers of `cells` blocks of `block` px (constant beyond the outer ones).
fn axis(n: usize, cells: usize, block: usize) -> Vec<(usize, usize, f64)> {
    (0..n)
        .map(|i| {
            let f = ((i as f64 - (0.5 * block as f64 - 0.5)) / block as f64).clamp(0.0, (cells - 1) as f64);
            let i0 = f.floor() as usize;
            (i0, (i0 + 1).min(cells - 1), f - i0 as f64)
        })
        .collect()
}

/// Large-scale background: the median of each `block` px square, bilinearly
/// interpolated between square centers.
fn block_background(img: &Image, block: usize) -> Vec<f64> {
    let (w, h) = (img.w, img.h);
    let (by, bx) = (h.div_ceil(block), w.div_ceil(block));
    let cells: Vec<f64> = (0..by * bx)
        .into_par_iter()
        .map(|k| {
            let (i, j) = (k / bx, k % bx);
            let mut buf = Vec::with_capacity(block * block);
            for y in i * block..((i + 1) * block).min(h) {
                buf.extend(img.row(y)[j * block..((j + 1) * block).min(w)].iter().map(|&v| v as f64));
            }
            finite_median(&mut buf).unwrap_or(0.0)
        })
        .collect();
    let (ay, ax) = (axis(h, by, block), axis(w, bx, block));
    let c = |i: usize, j: usize| cells[i * bx + j];
    let mut bg = vec![0f64; w * h];
    bg.par_chunks_mut(w).zip(ay.par_iter()).for_each(|(row, &(y0, y1, wy))| {
        for (v, &(x0, x1, wx)) in row.iter_mut().zip(&ax) {
            let top = c(y0, x0) * (1.0 - wx) + c(y0, x1) * wx;
            let bottom = c(y1, x0) * (1.0 - wx) + c(y1, x1) * wx;
            *v = top * (1.0 - wy) + bottom * wy;
        }
    });
    bg
}

/// The frame with its row and column offsets removed, separately for each
/// position of a 2x2 color filter pattern (`_destripe`).
pub fn destripe(img: &Image, block: usize) -> Image {
    let (w, h) = (img.w, img.h);
    // The four planes are independent: clean them in parallel.
    let planes: Vec<(usize, usize, usize, Vec<f64>)> = [(0, 0), (0, 1), (1, 0), (1, 1)]
        .into_par_iter()
        .filter_map(|(dy, dx)| {
            let (pw, ph) = ((w + 1 - dx) / 2, (h + 1 - dy) / 2);
            if pw == 0 || ph == 0 {
                return None;
            }
            let data = (0..ph).flat_map(|y| (0..pw).map(move |x| (y, x))).map(|(y, x)| *img.get(2 * y + dy, 2 * x + dx));
            let plane = Image::from_vec(pw, ph, data.collect());
            Some((dy, dx, pw, destripe_plane(&plane, (block / 2).max(1))))
        })
        .collect();
    let mut out = vec![0f32; w * h];
    for (dy, dx, pw, cleaned) in planes {
        for (i, v) in cleaned.into_iter().enumerate() {
            out[(2 * (i / pw) + dy) * w + 2 * (i % pw) + dx] = v as f32;
        }
    }
    Image::from_vec(w, h, out)
}

/// One plane with its row and then column offsets removed (`_destripe_plane`).
fn destripe_plane(img: &Image, block: usize) -> Vec<f64> {
    let (w, h) = (img.w, img.h);
    let bg = block_background(img, block);
    let mut resid: Vec<f64> = img.data.iter().zip(&bg).map(|(&v, &b)| v as f64 - b).collect();
    let rows: Vec<f64> = (0..h)
        .into_par_iter()
        .map(|y| finite_median(&mut resid[y * w..(y + 1) * w].to_vec()).unwrap_or(0.0))
        .collect();
    resid.par_chunks_mut(w).zip(rows.par_iter()).for_each(|(row, r)| {
        for v in row {
            *v -= r;
        }
    });
    let cols: Vec<f64> = (0..w)
        .into_par_iter()
        .map(|x| finite_median(&mut (0..h).map(|y| resid[y * w + x]).collect()).unwrap_or(0.0))
        .collect();
    (0..w * h).map(|i| img.data[i] as f64 - rows[i / w] - cols[i % w]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_color_pattern_from_turning_into_banding() {
        // RGGB raw frame with very different color levels and no banding:
        // destriping must leave every row of each color at the same level.
        let (w, h) = (256usize, 200usize);
        let mut state = 12345u64;
        let mut noise = move || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((state >> 33) as f32 / (1u64 << 31) as f32 - 0.5) * 20.0
        };
        let level = |y: usize, x: usize| match (y % 2, x % 2) {
            (0, 0) => 300.0,
            (1, 1) => 1050.0,
            _ => 760.0,
        };
        let data = (0..w * h).map(|i| level(i / w, i % w) + noise()).collect();
        let out = destripe(&Image::from_vec(w, h, data), 64);
        // Mean of the red pixels on each even row: all within noise of each other.
        let red_rows: Vec<f32> =
            (0..h).step_by(2).map(|y| (0..w).step_by(2).map(|x| out.data[y * w + x]).sum::<f32>() / (w / 2) as f32).collect();
        let spread = red_rows.iter().fold(f32::MIN, |m, &v| m.max(v)) - red_rows.iter().fold(f32::MAX, |m, &v| m.min(v));
        assert!(spread < 3.0, "red rows spread {spread}");
    }

    #[test]
    fn removes_row_offsets_but_keeps_a_diagonal_trail() {
        let (w, h) = (256usize, 200usize);
        let mut data = vec![100f32; w * h];
        for y in 0..h {
            let band = if y % 7 == 0 { 5.0 } else { 0.0 }; // banding
            for x in 0..w {
                data[y * w + x] += band;
            }
        }
        for x in 0..w {
            let y = 20 + x * 150 / w; // a diagonal trail
            data[y * w + x] += 50.0;
        }
        let out = destripe(&Image::from_vec(w, h, data), 64);
        // Banding gone: plain-sky rows all at the same level.
        let row = |y: usize| out.data[y * w + 5];
        assert!((row(7) - row(8)).abs() < 0.5, "{} vs {}", row(7), row(8));
        // The trail is still 50 above its surroundings.
        let (x, y) = (128usize, 20 + 128 * 150 / w);
        assert!((out.data[y * w + x] - out.data[(y + 3) * w + x] - 50.0).abs() < 1.0);
    }
}
