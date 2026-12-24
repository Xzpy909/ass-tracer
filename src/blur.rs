//! Making masks soft.

use crate::raster::{Area, Mask};

/// Up to this size every neighbour is weighted on its own. Above it, moving
/// averages give nearly the same result much faster.
const SMALL: f32 = 3.0;

/// More passes than this take long and make no visible difference.
const MAX_PASSES: u32 = 127;

/// How far a blur with this standard deviation reaches.
pub(crate) fn reach(sigma: f64) -> i32 {
    if sigma > 0.0 {
        (3.0 * sigma).ceil() as i32 + 3
    } else {
        0
    }
}

/// Blurs with a normal distribution. The standard deviations are in pixels.
pub(crate) fn gaussian(mask: &Mask, sigma_x: f64, sigma_y: f64) -> Mask {
    // Less than this cannot be seen.
    if mask.data.is_empty() || (sigma_x < 0.03 && sigma_y < 0.03) {
        return mask.clone();
    }
    let area = Area {
        x0: mask.area.x0 - reach(sigma_x),
        y0: mask.area.y0 - reach(sigma_y),
        x1: mask.area.x1 + reach(sigma_x),
        y1: mask.area.y1 + reach(sigma_y),
    };
    let padded = padded(mask, area);
    let mut data: Vec<f32> = padded.data.iter().map(|v| f32::from(*v)).collect();
    blur_rows(&mut data, area.width(), sigma_x as f32);
    let data = blur_columns(data, area.width(), sigma_y as f32);
    Mask {
        area,
        data: data.into_iter().map(|v| (v + 0.5) as u8).collect(),
    }
}

/// Averages each pixel with its neighbours several times. The steps of 1/64
/// between passes are how the original renderer did it.
pub(crate) fn edges(mask: &Mask, passes: u32) -> Mask {
    if passes == 0 || mask.data.is_empty() {
        return mask.clone();
    }
    let passes = passes.min(MAX_PASSES);
    let space = match passes {
        1..=3 => passes as i32,
        4..=7 => 4,
        _ => 5,
    };
    let mut mask = padded(mask, mask.area.grown(space));
    let width = mask.area.width();
    if passes > 1 {
        for v in &mut mask.data {
            *v = (*v / 2).div_ceil(2);
        }
        for _ in 1..passes {
            average(&mut mask.data, width);
        }
        for v in &mut mask.data {
            *v = ((u32::from(*v) * 255 + 32) / 64) as u8;
        }
    }
    average(&mut mask.data, width);
    mask
}

/// The same mask with empty space around it.
fn padded(mask: &Mask, area: Area) -> Mask {
    let mut result = Mask {
        area,
        data: vec![0; area.width() * area.height()],
    };
    let Area { x0, y0, x1, y1 } = mask.area;
    for y in y0..y1 {
        result
            .row_mut(y, x0, x1)
            .copy_from_slice(mask.row(y, x0, x1));
    }
    result
}

/// One pass with the weights 1, 2, 1 in both directions. The width has to be
/// at least two.
fn average(data: &mut [u8], width: usize) {
    let sums = |row: &[u8], out: &mut [u16]| {
        let sum = |a: u8, b: u8, c: u8| u16::from(a) + 2 * u16::from(b) + u16::from(c);
        for (out, v) in out[1..].iter_mut().zip(row.windows(3)) {
            *out = sum(v[0], v[1], v[2]);
        }
        out[0] = sum(0, row[0], row[1]);
        out[width - 1] = sum(row[width - 2], row[width - 1], 0);
    };
    // Only three rows are needed at a time.
    let mut above = vec![0; width];
    let mut here = vec![0; width];
    let mut below = vec![0; width];
    sums(&data[..width], &mut here);
    for start in (0..data.len()).step_by(width) {
        let (row, rest) = data[start..].split_at_mut(width);
        match rest.get(..width) {
            Some(next) => sums(next, &mut below),
            None => below.fill(0),
        }
        for (((v, a), b), c) in row.iter_mut().zip(&above).zip(&here).zip(&below) {
            *v = ((a + 2 * b + c) >> 4) as u8;
        }
        std::mem::swap(&mut above, &mut here);
        std::mem::swap(&mut here, &mut below);
    }
}

fn blur_rows(data: &mut [f32], width: usize, sigma: f32) {
    let kernel = kernel(sigma);
    let mut other = vec![0.0; width];
    for row in data.chunks_exact_mut(width) {
        // Rows without anything stay empty.
        if row.iter().all(|v| *v == 0.0) {
            continue;
        }
        if sigma > SMALL {
            for _ in 0..3 {
                moving_average(row, &mut other, sigma);
                row.copy_from_slice(&other);
            }
            continue;
        }
        for (x, out) in other.iter_mut().enumerate() {
            let mut sum = row[x] * kernel[0];
            for (i, weight) in kernel.iter().enumerate().skip(1) {
                let left = x.checked_sub(i).map_or(0.0, |x| row[x]);
                let right = row.get(x + i).copied().unwrap_or(0.0);
                sum += (left + right) * weight;
            }
            *out = sum;
        }
        row.copy_from_slice(&other);
    }
}

/// Goes through whole rows at a time, which is much faster than one column
/// after the other.
fn blur_columns(mut data: Vec<f32>, width: usize, sigma: f32) -> Vec<f32> {
    let mut result = vec![0.0; data.len()];
    if sigma > SMALL {
        let mut sums = vec![0.0f64; width];
        for _ in 0..3 {
            moving_average_of_rows(&data, &mut result, &mut sums, sigma);
            std::mem::swap(&mut data, &mut result);
        }
        return data;
    }
    let kernel = kernel(sigma);
    for (y, out) in result.chunks_exact_mut(width).enumerate() {
        for (i, weight) in kernel.iter().enumerate() {
            let above = y.checked_sub(i).filter(|_| i > 0);
            for y in above.into_iter().chain([y + i]) {
                for (out, v) in out.iter_mut().zip(row_at(&data, width, y)) {
                    *out += v * weight;
                }
            }
        }
    }
    result
}

/// A row, or nothing if it is outside.
fn row_at(data: &[f32], width: usize, y: usize) -> &[f32] {
    data.get(y * width..(y + 1) * width).unwrap_or(&[])
}

/// The weights of a pixel and its neighbours on one side.
fn kernel(sigma: f32) -> Vec<f32> {
    if !(0.03..=SMALL).contains(&sigma) {
        return vec![1.0];
    }
    let weight = |i: i32| {
        // The average over the width of a pixel matters for narrow curves.
        let part = |k: i32| {
            let x = i as f32 + (k as f32 - 3.5) / 8.0;
            (-x * x / (2.0 * sigma * sigma)).exp()
        };
        (0..8).map(part).sum::<f32>()
    };
    let mut kernel: Vec<f32> = if sigma < 0.5 {
        (0..=2).map(weight).collect()
    } else {
        (0..=(3.0 * sigma).ceil() as i32)
            .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
            .collect()
    };
    let sum = kernel[0] + 2.0 * kernel[1..].iter().sum::<f32>();
    kernel.iter_mut().for_each(|v| *v /= sum);
    kernel
}

/// One of three passes that together are close to a normal distribution.
struct Average {
    /// How many neighbours on each side count in full.
    radius: usize,
    /// How much the next ones count, so that any width is possible.
    part: f32,
    scale: f32,
}

impl Average {
    fn new(sigma: f32) -> Self {
        let variance = sigma * sigma / 3.0;
        let radius = (((12.0 * variance + 1.0).sqrt() - 1.0) / 2.0).floor();
        let full = 2.0 * radius + 1.0;
        let part = full * (radius * (radius + 1.0) - 3.0 * variance)
            / (6.0 * (variance - (radius + 1.0) * (radius + 1.0)));
        Self {
            radius: radius as usize,
            part,
            scale: 1.0 / (full + 2.0 * part),
        }
    }
}

fn moving_average(from: &[f32], to: &mut [f32], sigma: f32) {
    let Average {
        radius,
        part,
        scale,
    } = Average::new(sigma);
    let at = |i: usize| from.get(i).copied().unwrap_or(0.0);
    // More digits keep the running sum exact enough.
    let mut sum: f64 = (0..=radius).map(|i| f64::from(at(i))).sum();
    for (x, out) in to.iter_mut().enumerate() {
        let before = x.checked_sub(radius + 1).map_or(0.0, at);
        let after = at(x + radius + 1);
        *out = (sum as f32 + part * (before + after)) * scale;
        let leaving = x.checked_sub(radius).map_or(0.0, at);
        sum += f64::from(after) - f64::from(leaving);
    }
}

/// The same from top to bottom, for all columns at once.
fn moving_average_of_rows(from: &[f32], to: &mut [f32], sums: &mut [f64], sigma: f32) {
    let Average {
        radius,
        part,
        scale,
    } = Average::new(sigma);
    let width = sums.len();
    let empty = vec![0.0; width];
    let row = |y: Option<usize>| match y.map(|y| row_at(from, width, y)) {
        Some(row) if !row.is_empty() => row,
        _ => &empty,
    };
    sums.fill(0.0);
    for y in 0..=radius {
        for (sum, v) in sums.iter_mut().zip(row(Some(y))) {
            *sum += f64::from(*v);
        }
    }
    for (y, out) in to.chunks_exact_mut(width).enumerate() {
        let before = row(y.checked_sub(radius + 1));
        let after = row(Some(y + radius + 1));
        let leaving = row(y.checked_sub(radius));
        let columns = out.iter_mut().zip(sums.iter_mut());
        let rows = before.iter().zip(after).zip(leaving);
        for ((out, sum), ((before, after), leaving)) in columns.zip(rows) {
            *out = (*sum as f32 + part * (before + after)) * scale;
            *sum += f64::from(*after) - f64::from(*leaving);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(size: i32) -> Mask {
        let area = Area {
            x0: 0,
            y0: 0,
            x1: size,
            y1: size,
        };
        Mask {
            area,
            data: vec![255; (size * size) as usize],
        }
    }

    /// The sum of everything, the center, and the variance in both directions.
    fn measure(mask: &Mask) -> (f64, f64, f64, f64, f64) {
        let (mut sum, mut x1, mut y1, mut x2, mut y2) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for y in mask.area.y0..mask.area.y1 {
            let row = mask.row(y, mask.area.x0, mask.area.x1);
            for (x, v) in (mask.area.x0..).zip(row) {
                let (x, y, v) = (f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(*v));
                sum += v;
                x1 += x * v;
                y1 += y * v;
                x2 += x * x * v;
                y2 += y * y * v;
            }
        }
        let (x, y) = (x1 / sum, y1 / sum);
        (sum / 255.0, x, y, x2 / sum - x * x, y2 / sum - y * y)
    }

    #[test]
    fn blur_spreads_as_much_as_it_should() {
        for (sigma_x, sigma_y) in [(1.0, 1.0), (2.5, 0.0), (3.5, 3.5), (12.0, 7.0)] {
            let size = 60;
            let (sum, x, y, across, down) = measure(&gaussian(&block(size), sigma_x, sigma_y));
            let own = f64::from(size * size) / 12.0;
            assert!((sum / 3600.0 - 1.0).abs() < 0.005, "{sum}");
            assert!((x - 30.0).abs() < 0.05 && (y - 30.0).abs() < 0.05);
            assert!(
                (across / (own + sigma_x * sigma_x) - 1.0).abs() < 0.02,
                "{sigma_x}"
            );
            assert!(
                (down / (own + sigma_y * sigma_y) - 1.0).abs() < 0.02,
                "{sigma_y}"
            );
        }
    }

    #[test]
    fn soft_edges() {
        let once = edges(&block(4), 1);
        assert_eq!(once.area.x0, -1);
        assert_eq!(once.row(1, -1, 5), [63, 191, 255, 255, 191, 63]);
        assert!(edges(&block(4), 1000).row(1, 1, 2)[0] < 255);
        assert_eq!(edges(&block(4), 0), block(4));
    }
}
