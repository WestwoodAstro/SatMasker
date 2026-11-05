//! Probabilistic Hough line detection — a port of scikit-image's
//! `probabilistic_hough_line` (itself after OpenCV's HoughLinesP), used to
//! bridge gaps along a detected trail. Like the original it visits mask
//! pixels in random order, so results vary slightly from run to run.

use crate::grid::Mask;
use rand::seq::SliceRandom;

const SHIFT: i64 = 16;

/// Returns line segments as ((x0, y0), (x1, y1)) in (column, row) order.
pub fn probabilistic_hough_line(
    img: &Mask,
    threshold: i64,
    line_length: i64,
    line_gap: i64,
) -> Vec<((i64, i64), (i64, i64))> {
    let (height, width) = (img.h as i64, img.w as i64);
    let nthetas = 180usize;
    let theta: Vec<f64> = (0..nthetas)
        .map(|i| -std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * i as f64 / nthetas as f64)
        .collect();
    let ctheta: Vec<f64> = theta.iter().map(|t| t.cos()).collect();
    let stheta: Vec<f64> = theta.iter().map(|t| t.sin()).collect();
    let max_distance = 2 * ((height * height + width * width) as f64).sqrt().ceil() as i64;
    let offset = max_distance / 2;
    let mut accum = vec![0i64; (max_distance as usize) * nthetas];
    let acc = |rho_idx: i64, j: usize| rho_idx as usize * nthetas + j;

    let mut mask = img.data.clone();
    let mut points: Vec<(i64, i64)> = Vec::new(); // (x, y), row-major like np.nonzero
    for (i, &v) in img.data.iter().enumerate() {
        if v {
            points.push(((i % img.w) as i64, (i / img.w) as i64));
        }
    }
    let mut order: Vec<usize> = (0..points.len()).collect();
    order.shuffle(&mut rand::rng());

    let mut lines = Vec::new();
    let mut line_end = [[0i64; 2]; 2]; // [k][0]=x, [k][1]=y
    let mi = |x: i64, y: i64| (y * width + x) as usize;

    let mut count = points.len();
    while count > 0 {
        count -= 1;
        let (x, y) = points[order[count]];
        if !mask[mi(x, y)] {
            continue;
        }
        let mut max_value = threshold - 1;
        let mut max_theta: Option<usize> = None;
        for j in 0..nthetas {
            let idx = (ctheta[j] * x as f64 + stheta[j] * y as f64).round() as i64 + offset;
            let a = acc(idx, j);
            accum[a] += 1;
            let value = accum[a];
            if value > max_value {
                max_value = value;
                max_theta = Some(j);
            }
        }
        if max_value < threshold {
            continue;
        }
        let mt = max_theta.expect("max_theta set when threshold reached");

        // Walk from the point in both directions to find the segment ends.
        let a = -stheta[mt];
        let b = ctheta[mt];
        let (mut x0, mut y0) = (x, y);
        let xflag = a.abs() > b.abs();
        let (dx0, dy0);
        if xflag {
            dx0 = if a > 0.0 { 1 } else { -1 };
            dy0 = (b * (1i64 << SHIFT) as f64 / a.abs()).round() as i64;
            y0 = (y0 << SHIFT) + (1 << (SHIFT - 1));
        } else {
            dy0 = if b > 0.0 { 1 } else { -1 };
            dx0 = (a * (1i64 << SHIFT) as f64 / b.abs()).round() as i64;
            x0 = (x0 << SHIFT) + (1 << (SHIFT - 1));
        }
        let coords = |px: i64, py: i64| if xflag { (px, py >> SHIFT) } else { (px >> SHIFT, py) };

        // Pass 1: walk the line, merging segments separated by < line_gap.
        for k in 0..2 {
            let mut gap = 0;
            let (mut px, mut py) = (x0, y0);
            let (dx, dy) = if k > 0 { (-dx0, -dy0) } else { (dx0, dy0) };
            loop {
                let (x1, y1) = coords(px, py);
                if x1 < 0 || x1 >= width || y1 < 0 || y1 >= height {
                    break;
                }
                gap += 1;
                if mask[mi(x1, y1)] {
                    gap = 0;
                    line_end[k] = [x1, y1];
                } else if gap > line_gap {
                    break;
                }
                px += dx;
                py += dy;
            }
        }
        let good_line = (line_end[1][1] - line_end[0][1]).abs() >= line_length
            || (line_end[1][0] - line_end[0][0]).abs() >= line_length;

        // Pass 2: walk again, removing the segment's points from the mask and
        // the accumulator. (scikit-image computes the accumulator index here
        // with the LAST theta rather than max_theta; kept as-is for parity.)
        for k in 0..2 {
            let (mut px, mut py) = (x0, y0);
            let (dx, dy) = if k > 0 { (-dx0, -dy0) } else { (dx0, dy0) };
            loop {
                let (x1, y1) = coords(px, py);
                if x1 < 0 || x1 >= width || y1 < 0 || y1 >= height {
                    break; // safety: the original relies on reaching line_end first
                }
                if mask[mi(x1, y1)] && good_line {
                    let jl = nthetas - 1;
                    let idx = (ctheta[jl] * x1 as f64 + stheta[jl] * y1 as f64).round() as i64 + offset;
                    accum[acc(idx, mt)] -= 1;
                    mask[mi(x1, y1)] = false;
                }
                if x1 == line_end[k][0] && y1 == line_end[k][1] {
                    break;
                }
                px += dx;
                py += dy;
            }
        }
        if good_line {
            lines.push(((line_end[0][0], line_end[0][1]), (line_end[1][0], line_end[1][1])));
        }
    }
    lines
}
