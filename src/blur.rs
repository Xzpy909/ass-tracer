//! Making masks soft.
//!
//! Strong blur leaves nothing of the finer details. So it works on a smaller
//! copy, where few neighbours have to be looked at. Making the copy and making
//! it large again blur a little by themselves, which counts as well.

use std::sync::Arc;

use crate::buffer::{Buffer, Number, Pool};
use crate::raster::{Area, BLOCK, Mask};

/// More passes than this take long and make no visible difference.
pub(crate) const MAX_PASSES: u32 = 127;

/// The least blur that has to be left for a smaller copy. With less than that,
/// its grid would show.
const LEAST: f64 = 1.0;

/// How far a filter can look to both sides.
const PAD: usize = 16;

/// How far a blur with this standard deviation reaches.
pub(crate) fn reach(sigma: f64) -> i32 {
    match plan(sigma) {
        (0, _) => neighbours(sigma),
        _ => (3.0 * sigma).ceil() as i32 + 3,
    }
}

/// How often to halve the size, and the blur that is left for the smallest
/// copy.
fn plan(sigma: f64) -> (u32, f64) {
    let rest = |halvings: u32| {
        // Halving and doubling adds this much to the variance.
        let square = f64::from(4u32.pow(halvings));
        let variance = (sigma * sigma - 0.5 * (square - 1.0)) / square;
        variance.max(0.0).sqrt()
    };
    let halvings = (1..=10).take_while(|n| rest(*n) >= LEAST).count() as u32;
    (halvings, rest(halvings))
}

/// How many pixels on each side count without a smaller copy.
fn neighbours(sigma: f64) -> i32 {
    if is_nothing(sigma) {
        0
    } else if sigma < 0.5 {
        2
    } else {
        (2.9 * sigma - 0.5).ceil() as i32
    }
}

/// Whether a blur is too weak to be seen.
pub(crate) fn is_nothing(sigma: f64) -> bool {
    sigma < 0.03
}

/// Blurs with a normal distribution. The standard deviations are in pixels.
pub(crate) fn gaussian(mask: &Mask, sigma_x: f64, sigma_y: f64) -> Mask {
    if mask.is_empty() || (is_nothing(sigma_x) && is_nothing(sigma_y)) {
        return mask.clone();
    }
    let (x, y) = (Axis::new(sigma_x), Axis::new(sigma_y));
    let area = mask.area.grown(reach(sigma_x), reach(sigma_y));
    // The grids of the copies stay where they are, whatever the mask covers.
    let (step_x, step_y) = (1 << x.halvings, 1 << y.halvings);
    let up = |v: i32, step: i32| v.div_euclid(step) * step;
    let area = Area {
        x0: up(area.x0, step_x),
        y0: up(area.y0, step_y),
        x1: up(area.x1 + step_x - 1, step_x),
        y1: up(area.y1 + step_y - 1, step_y),
    };
    let width = area.width().next_multiple_of(BLOCK);
    let source = Plane {
        data: &mask.data[..],
        width: mask.area.width(),
        left: (mask.area.x0 - area.x0) as usize,
        top: (mask.area.y0 - area.y0) as usize,
    };
    let halvings = x.halvings.max(y.halvings);
    let halved = |level: u32| (level < x.halvings, level < y.halvings);
    // The size after some halvings, with whole blocks again.
    let size = |level: u32| {
        let (across, down) = (level.min(x.halvings), level.min(y.halvings));
        let width = (width >> across).next_multiple_of(BLOCK);
        (width, area.height() >> down)
    };
    let pool = mask.data.pool();
    let data = if halvings == 0 {
        filter(&source, size(0), &x, &y, pool)
    } else {
        let mut data = halve_mask(&source, size(1), halved(0), pool);
        for level in 1..halvings {
            let from = Plane::whole(&data, size(level).0);
            data = halve(&from, size(level + 1), halved(level), pool);
        }
        let from = Plane::whole(&data, size(halvings).0);
        data = filter(&from, size(halvings), &x, &y, pool);
        for level in (1..halvings).rev() {
            let from = Plane::whole(&data, size(level + 1).0);
            data = double(&from, size(level), halved(level), pool);
        }
        let from = Plane::whole(&data, size(1).0);
        double(&from, size(0), halved(0), pool)
    };
    let area = Area {
        x1: area.x0 + width as i32,
        ..area
    };
    Mask::with_data(area, data)
}

/// How to blur in one direction.
struct Axis {
    /// How many times the size is halved.
    halvings: u32,
    /// Half of the weight of a pixel, and then the weights of the neighbours at
    /// each distance. All of them on one side are half of 65536.
    weights: Vec<u16>,
}

impl Axis {
    fn new(sigma: f64) -> Self {
        let (halvings, rest) = plan(sigma);
        let kernel = kernel(rest);
        let weight = |(i, v): (usize, &f32)| {
            let part = if i == 0 { 0.5 } else { 1.0 };
            (v * part * 65536.0 + 0.5) as u16
        };
        Self {
            halvings,
            weights: kernel.iter().enumerate().map(weight).collect(),
        }
    }
}

/// Numbers for a part of a grid. Everything around it is zero.
struct Plane<'a, T> {
    data: &'a [T],
    width: usize,
    /// Where it starts.
    left: usize,
    top: usize,
}

impl<'a, T> Plane<'a, T> {
    fn whole(data: &'a [T], width: usize) -> Self {
        Self {
            data,
            width,
            left: 0,
            top: 0,
        }
    }

    /// A row, if it is not outside.
    fn row(&self, y: Option<usize>) -> Option<&'a [T]> {
        let start = y?.checked_sub(self.top)? * self.width;
        self.data.get(start..start + self.width)
    }
}

/// A number that a filter reads or writes. In between, there are six more bits
/// than in a mask. That leaves enough room for sums in 16 bits, which the
/// compiler can do for many pixels at once.
trait Sample: Number {
    fn wide(self) -> u16;

    /// The average of four neighbours with the weights 1, 3, 3 and 1. The
    /// result has three more bits if there is room for them.
    fn average(neighbours: [Self; 4]) -> u16;

    /// The first number and a quarter of the way to the second.
    fn between(a: u16, b: u16) -> Self;
}

impl Sample for u8 {
    fn wide(self) -> u16 {
        u16::from(self) << 6
    }

    fn average(neighbours: [Self; 4]) -> u16 {
        let [a, b, c, d] = neighbours.map(u16::from);
        a + 3 * (b + c) + d
    }

    fn between(a: u16, b: u16) -> Self {
        ((3 * a + b + 128) >> 8) as u8
    }
}

impl Sample for u16 {
    fn wide(self) -> u16 {
        self
    }

    fn average([a, b, c, d]: [Self; 4]) -> u16 {
        let (outer, inner) = ((a + d + 1) >> 1, (b + c + 1) >> 1);
        (3 * inner + outer + 2) >> 2
    }

    fn between(a: u16, b: u16) -> Self {
        (3 * a + b + 2) >> 2
    }
}

/// Where memory is from.
type Source<'a> = Option<&'a Arc<Pool>>;

/// Makes the grid of a mask half as wide, half as high, or both.
fn halve_mask(
    from: &Plane<u8>,
    size: (usize, usize),
    (across, down): (bool, bool),
    pool: Source,
) -> Buffer<u16> {
    let rows = halve_rows(from, size.0, across, |v| v.wide() >> 3, pool);
    let rows = Plane {
        top: from.top,
        ..Plane::whole(&rows, size.0)
    };
    // With all these bits, nothing has to be rounded.
    let sum = |[a, b, c, d]: [u16; 4]| a + 3 * (b + c) + d;
    halve_columns(&rows, size, down, sum, |v| v << 3, pool)
}

/// The same for a grid that is already smaller.
fn halve(
    from: &Plane<u16>,
    size: (usize, usize),
    (across, down): (bool, bool),
    pool: Source,
) -> Buffer<u16> {
    let rows = halve_rows(from, size.0, across, |v| v, pool);
    let rows = Plane::whole(&rows, size.0);
    halve_columns(&rows, size, down, Sample::average, |v| v, pool)
}

fn halve_rows<T: Sample>(
    from: &Plane<T>,
    width: usize,
    across: bool,
    same: impl Fn(T) -> u16,
    pool: Source,
) -> Buffer<u16> {
    let mut data = Buffer::zeros(width * (from.data.len() / from.width), pool);
    let mut padded = vec![T::default(); 2 * width.max(from.left + from.width) + 2 * PAD];
    let rows = from.data.chunks_exact(from.width);
    for (row, out) in rows.zip(data.chunks_exact_mut(width)) {
        padded[PAD + from.left..][..from.width].copy_from_slice(row);
        if across {
            let pairs = padded[PAD - 1..].as_chunks::<2>().0;
            for ((out, [a, b]), [c, d]) in out.iter_mut().zip(pairs).zip(&pairs[1..]) {
                *out = T::average([*a, *b, *c, *d]);
            }
        } else {
            for (out, v) in out.iter_mut().zip(&padded[PAD..]) {
                *out = same(*v);
            }
        }
    }
    data
}

fn halve_columns(
    from: &Plane<u16>,
    (width, height): (usize, usize),
    down: bool,
    average: impl Fn([u16; 4]) -> u16,
    same: impl Fn(u16) -> u16,
    pool: Source,
) -> Buffer<u16> {
    let mut data = Buffer::zeros(width * height, pool);
    let zeros = vec![0; width];
    for (y, out) in data.chunks_exact_mut(width).enumerate() {
        if !down {
            for (out, v) in out.iter_mut().zip(from.row(Some(y)).unwrap_or(&zeros)) {
                *out = same(*v);
            }
            continue;
        }
        let y = 2 * y;
        let rows = [y.checked_sub(1), Some(y), Some(y + 1), Some(y + 2)];
        let rows = rows.map(|y| from.row(y));
        if rows == [None; 4] {
            continue;
        }
        let [a, b, c, d] = rows.map(|row| row.unwrap_or(&zeros));
        for ((((out, a), b), c), d) in out.iter_mut().zip(a).zip(b).zip(c).zip(d) {
            *out = average([*a, *b, *c, *d]);
        }
    }
    data
}

/// The opposite of halving. Between two pixels of the smaller grid, each new
/// one takes most from the closer one.
fn double<T: Sample>(
    from: &Plane<u16>,
    (width, height): (usize, usize),
    (across, down): (bool, bool),
    pool: Source,
) -> Buffer<T> {
    let mut data = Buffer::zeros(width * height, pool);
    let mut padded = vec![0; from.width + 2 * PAD];
    let mut stretch = |y: usize, out: &mut [u16]| {
        let Some(row) = from.row(Some(y)) else {
            out.fill(0);
            return;
        };
        if !across {
            out.copy_from_slice(&row[..width]);
            return;
        }
        padded[PAD..PAD + from.width].copy_from_slice(row);
        let before = &padded[PAD - 1..];
        let sides = before.iter().zip(&before[1..]).zip(&before[2..]);
        for (out, ((a, b), c)) in out.as_chunks_mut().0.iter_mut().zip(sides) {
            *out = [u16::between(*b, *a), u16::between(*b, *c)];
        }
    };
    let blend = |here: &[u16], other: &[u16], out: &mut [T]| {
        for ((out, a), b) in out.iter_mut().zip(here).zip(other) {
            *out = T::between(*a, *b);
        }
    };
    let mut last = vec![0; width];
    let mut here = vec![0; width];
    let mut next = vec![0; width];
    stretch(0, &mut here);
    if !down {
        for (y, out) in data.chunks_exact_mut(width).enumerate() {
            blend(&here, &here, out);
            stretch(y + 1, &mut here);
        }
        return data;
    }
    for (y, both) in data.chunks_exact_mut(2 * width).enumerate() {
        stretch(y + 1, &mut next);
        let (first, second) = both.split_at_mut(width);
        blend(&here, &last, first);
        blend(&here, &next, second);
        std::mem::swap(&mut last, &mut here);
        std::mem::swap(&mut here, &mut next);
    }
    data
}

/// Weighs each pixel and its neighbours in both directions.
fn filter<A: Sample, B: Sample>(
    from: &Plane<A>,
    (width, height): (usize, usize),
    x: &Axis,
    y: &Axis,
    pool: Source,
) -> Buffer<B> {
    // Only the rows that have something are looked at in the first step.
    let mut across = Buffer::zeros(width * (from.data.len() / from.width), pool);
    let mut padded = vec![0; width + 2 * PAD];
    let rows = from.data.chunks_exact(from.width);
    for (row, out) in rows.zip(across.chunks_exact_mut(width)) {
        for (to, v) in padded[PAD + from.left..].iter_mut().zip(row) {
            *to = v.wide();
        }
        for (i, weight) in x.weights.iter().enumerate() {
            weigh([&padded[PAD - i..], &padded[PAD + i..]], *weight, out);
        }
        out.iter_mut().for_each(|sum| *sum = (*sum + 1) >> 1);
    }
    let across = Plane {
        top: from.top,
        ..Plane::whole(&across, width)
    };
    let mut data = Buffer::zeros(width * height, pool);
    let zeros = vec![0; width];
    let mut sums = vec![0; width];
    for (row, out) in data.chunks_exact_mut(width).enumerate() {
        sums.fill(0);
        for (i, weight) in y.weights.iter().enumerate() {
            let both = [across.row(row.checked_sub(i)), across.row(Some(row + i))];
            if both != [None; 2] {
                let both = both.map(|row| row.unwrap_or(&zeros));
                weigh(both, *weight, &mut sums);
            }
        }
        for (out, sum) in out.iter_mut().zip(&sums) {
            let sum = (sum + 1) >> 1;
            *out = B::between(sum, sum);
        }
    }
    data
}

/// Adds a part of the pixels on both sides. The sums have one bit more.
fn weigh([before, after]: [&[u16]; 2], weight: u16, sums: &mut [u16]) {
    for ((sum, a), b) in sums.iter_mut().zip(before).zip(after) {
        *sum += ((u32::from(2 * (a + b)) * u32::from(weight)) >> 16) as u16;
    }
}

/// Averages each pixel with its neighbours several times. The steps of 1/64
/// between passes are how the original renderer did it.
pub(crate) fn edges(mask: &Mask, passes: u32) -> Mask {
    let ink = mask.ink();
    if passes == 0 || ink.is_empty() {
        return mask.clone();
    }
    let passes = passes.min(MAX_PASSES);
    let space = match passes {
        1..=3 => passes as i32,
        4..=7 => 4,
        _ => 5,
    };
    let area = ink.grown(space, space);
    let mut result = Mask::new(area, mask.data.pool());
    result.add(mask, (0, 0));
    if passes > 1 {
        for v in result.data.iter_mut() {
            *v = (*v / 2).div_ceil(2);
        }
        for _ in 1..passes {
            soften(&mut result, area.width());
        }
        for v in result.data.iter_mut() {
            *v = ((u32::from(*v) * 255 + 32) / 64) as u8;
        }
    }
    soften(&mut result, area.width());
    result
}

/// One pass with the weights 1, 2, 1 in both directions, over some columns.
fn soften(mask: &mut Mask, columns: usize) {
    let width = mask.area.width();
    let mut padded = vec![0u16; columns + 2];
    let mut sums = |row: &[u8], out: &mut [u16]| {
        for (to, v) in padded[1..=columns].iter_mut().zip(row) {
            *to = u16::from(*v);
        }
        let neighbours = padded.iter().zip(&padded[1..]).zip(&padded[2..]);
        for (out, ((a, b), c)) in out.iter_mut().zip(neighbours) {
            *out = a + 2 * b + c;
        }
    };
    // Only three rows are needed at a time.
    let mut above = vec![0; columns];
    let mut here = vec![0; columns];
    let mut below = vec![0; columns];
    sums(&mask.data[..columns], &mut here);
    for start in (0..mask.data.len()).step_by(width) {
        let (row, rest) = mask.data[start..].split_at_mut(width);
        match rest.get(..columns) {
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

/// The weights of a pixel and its neighbours on one side.
fn kernel(sigma: f64) -> Vec<f32> {
    let weight = |x: f64| (-x * x / (2.0 * sigma * sigma)).exp() as f32;
    // The average over the width of a pixel matters for narrow curves.
    let average = |x: f64| -> f32 {
        let parts = (0..8).map(|k| (f64::from(k) - 3.5) / 8.0);
        parts.map(|part| weight(x + part)).sum()
    };
    let count = neighbours(sigma);
    if count == 0 {
        return vec![1.0];
    }
    let distances = (0..=count).map(f64::from);
    let mut kernel: Vec<f32> = if sigma < 0.5 {
        distances.map(average).collect()
    } else {
        distances.map(weight).collect()
    };
    let sum = kernel[0] + 2.0 * kernel[1..].iter().sum::<f32>();
    kernel.iter_mut().for_each(|v| *v /= sum);
    kernel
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
        let mut mask = Mask::new(area, None);
        for y in 0..size {
            mask.row_mut(y, 0, size).fill(255);
        }
        mask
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
        for (sigma_x, sigma_y) in [
            (0.4, 0.4),
            (1.0, 1.0),
            (1.8, 2.3),
            (2.6, 0.0),
            (3.5, 3.5),
            (12.0, 7.0),
        ] {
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
        assert_eq!(once.row(1, -1, 6), [63, 191, 255, 255, 191, 63, 0]);
        let often = edges(&block(4), 1000);
        assert!(often.row(1, 1, 2)[0] < 255);
        // It goes equally far on both sides.
        let row: Vec<u8> = edges(&block(4), 7).row(1, -4, 10).to_vec();
        assert!(row[1] > 0 && row[..12].iter().eq(row[..12].iter().rev()));
        assert_eq!(row[12..], [0, 0]);
        assert_eq!(edges(&block(4), 0), block(4));
    }
}
