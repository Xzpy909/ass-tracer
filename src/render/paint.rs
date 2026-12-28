//! Painting masks in their colours, and only where something has changed.

use std::sync::{Arc, OnceLock};

use super::Frame;
use super::threads::{self, share};
use crate::color::Rgb;
use crate::raster::{Area, BLOCK, Mask};

/// The picture is painted in bands of this many rows.
const BAND: usize = 16;

/// A mask that is painted in one colour.
#[derive(Clone, Debug)]
pub(super) struct Layer {
    pub(super) mask: Arc<Mask>,
    /// Where the zero point of the mask is on the screen.
    pub(super) x: i32,
    pub(super) y: i32,
    /// The part of the screen to paint, which is inside of the mask.
    pub(super) area: Area,
    /// A mask to paint in, or not to paint in if the flag is set.
    pub(super) shape: Option<(Arc<Mask>, bool)>,
    pub(super) color: Rgb,
    /// 255 is opaque.
    pub(super) opacity: u8,
    /// The mask and the shape in one, if somebody asked for it.
    pub(super) clipped: OnceLock<Arc<Mask>>,
}

/// Whether two masks are the same.
pub(super) fn is_same(a: &Arc<Mask>, b: &Arc<Mask>) -> bool {
    Arc::ptr_eq(a, b) || a == b
}

impl Layer {
    /// Whether everything is the same, apart from the part that is painted.
    fn is_like(&self, other: &Self) -> bool {
        let same_shape = match (&self.shape, &other.shape) {
            (None, None) => true,
            (Some((a, a_inverse)), Some((b, b_inverse))) => a_inverse == b_inverse && is_same(a, b),
            _ => false,
        };
        (self.x, self.y, self.color, self.opacity) == (other.x, other.y, other.color, other.opacity)
            && same_shape
            && is_same(&self.mask, &other.mask)
    }

    /// Uses what was made for the layer that was here before, if nothing is
    /// different.
    pub(super) fn follow(&mut self, before: &Self) {
        if self.area == before.area && self.is_like(before) {
            self.clipped = before.clipped.clone();
        }
    }

    /// Whether there is anything to see.
    pub(super) fn is_visible(&self) -> bool {
        self.opacity > 0 && !self.area.is_empty()
    }

    fn visible_area(&self) -> Area {
        if self.opacity > 0 {
            self.area
        } else {
            Area::default()
        }
    }

    /// Paints some columns of a row. The pixels start with the first of them.
    fn paint(&self, pixels: &mut [u8], y: i32, (x0, x1): (i32, i32), row: &mut Vec<u8>) {
        let coverage = self.mask.row(y - self.y, x0 - self.x, x1 - self.x);
        let Rgb { r, g, b } = self.color;
        let color = [r, g, b, 255];
        let Some((shape, inverse)) = &self.shape else {
            blend(pixels, coverage, color, self.opacity);
            return;
        };
        row.clear();
        row.extend_from_slice(coverage);
        clip(row, shape, *inverse, y, x0);
        blend(pixels, row, color, self.opacity);
    }

    /// The mask without what the shape hides, and where its zero point is.
    pub(super) fn clipped(&self) -> (Arc<Mask>, (i32, i32)) {
        let Some((shape, inverse)) = &self.shape else {
            return (Arc::clone(&self.mask), (self.x, self.y));
        };
        let mask = self.clipped.get_or_init(|| {
            let area = self.area;
            let mut mask = Mask::new(area);
            for y in area.y0..area.y1 {
                let row = mask.row_mut(y, area.x0, area.x1);
                row.copy_from_slice(
                    self.mask
                        .row(y - self.y, area.x0 - self.x, area.x1 - self.x),
                );
                clip(row, shape, *inverse, y, area.x0);
            }
            Arc::new(mask)
        });
        (Arc::clone(mask), (0, 0))
    }
}

/// Leaves only what is inside of a shape, or outside of it.
fn clip(row: &mut [u8], shape: &Mask, inverse: bool, y: i32, x: i32) {
    let area = shape.area;
    let end = x + row.len() as i32;
    let (x0, x1) = (area.x0.clamp(x, end), area.x1.clamp(x, end));
    if y < area.y0 || y >= area.y1 || x0 >= x1 {
        if !inverse {
            row.fill(0);
        }
        return;
    }
    let (start, stop) = ((x0 - x) as usize, (x1 - x) as usize);
    let inside = &mut row[start..stop];
    for (v, part) in inside.iter_mut().zip(shape.row(y, x0, x1)) {
        let part = if inverse { 255 - part } else { *part };
        *v = divide(u16::from(*v) * u16::from(part));
    }
    if !inverse {
        row[..start].fill(0);
        row[stop..].fill(0);
    }
}

/// Divides by 255 and rounds.
fn divide(value: u16) -> u8 {
    ((u32::from(value + 128) * 257) >> 16) as u8
}

/// Paints over pixels with a colour that covers them in part.
fn blend(pixels: &mut [u8], coverage: &[u8], color: [u8; 4], opacity: u8) {
    let (blocks, rest) = coverage.as_chunks::<BLOCK>();
    let (pixels, pixels_left) = pixels.split_at_mut(4 * BLOCK * blocks.len());
    let solid: [u8; 4 * BLOCK] = std::array::from_fn(|i| color[i % 4]);
    let pixels = pixels.as_chunks_mut::<{ 4 * BLOCK }>().0.iter_mut();
    for (pixels, coverage) in pixels.zip(blocks) {
        if *coverage == [0; BLOCK] {
            continue;
        }
        if opacity == 255 && *coverage == [255; BLOCK] {
            *pixels = solid;
            continue;
        }
        blend_block(pixels, coverage, &solid, opacity);
    }
    if !rest.is_empty() {
        let mut block = [0; 4 * BLOCK];
        let mut coverage = [0; BLOCK];
        block[..pixels_left.len()].copy_from_slice(pixels_left);
        coverage[..rest.len()].copy_from_slice(rest);
        blend_block(&mut block, &coverage, &solid, opacity);
        pixels_left.copy_from_slice(&block[..pixels_left.len()]);
    }
}

/// This is written in small steps because the compiler makes each of them fast
/// on its own.
#[inline(always)]
fn blend_block(
    pixels: &mut [u8; 4 * BLOCK],
    coverage: &[u8; BLOCK],
    color: &[u8; 4 * BLOCK],
    opacity: u8,
) {
    let opacity = u16::from(opacity);
    let divided = |v: [u16; 16]| v.map(|v| ((u32::from(v + 128) * 257) >> 16) as u16);
    let four_pixels = pixels.as_chunks_mut::<16>().0.iter_mut();
    for (pixels, coverage) in four_pixels.zip(coverage.as_chunks::<4>().0) {
        let mut alpha: [u16; 16] = std::array::from_fn(|i| u16::from(coverage[i / 4]));
        if opacity < 255 {
            alpha = divided(alpha.map(|v| v * opacity));
        }
        // Both parts together are at most 255 * 255.
        let mix = std::array::from_fn(|i| {
            u16::from(color[i]) * alpha[i] + u16::from(pixels[i]) * (255 - alpha[i])
        });
        *pixels = divided(mix).map(|v| v as u8);
    }
}

/// Where the picture has to be painted again.
#[derive(Debug, Default)]
pub(super) struct Changes {
    width: i32,
    height: i32,
    /// The columns to paint in each band.
    bands: Vec<Vec<(i32, i32)>>,
}

impl Changes {
    pub(super) fn new(width: u32, height: u32) -> Self {
        let bands = (height as usize).div_ceil(BAND);
        Self {
            width: width as i32,
            height: height as i32,
            bands: vec![Vec::new(); bands],
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.bands.iter().all(Vec::is_empty)
    }

    pub(super) fn clear(&mut self) {
        self.bands.iter_mut().for_each(Vec::clear);
    }

    /// Notes that everything in an area has changed.
    pub(super) fn add(&mut self, area: Area) {
        let area = area.intersect(&Area {
            x0: 0,
            y0: 0,
            x1: self.width,
            y1: self.height,
        });
        if area.is_empty() {
            return;
        }
        let bands = area.y0 as usize / BAND..(area.y1 as usize).div_ceil(BAND);
        // Whole blocks are faster.
        let block = BLOCK as i32;
        let x0 = area.x0 / block * block;
        let x1 = ((area.x1 + block - 1) / block * block).min(self.width);
        for band in &mut self.bands[bands] {
            // Most of the time, this is close to what was added last.
            match band.last_mut() {
                Some(last) if last.0 <= x1 && x0 <= last.1 => {
                    *last = (last.0.min(x0), last.1.max(x1));
                }
                _ => band.push((x0, x1)),
            }
        }
    }

    /// Notes what is different between the layers of an event at two moments.
    pub(super) fn compare(&mut self, old: &[Layer], new: &[Layer]) {
        let mut old = old.iter();
        let mut new = new.iter();
        loop {
            match (old.next(), new.next()) {
                (None, None) => return,
                (Some(a), Some(b)) if a.is_like(b) => {
                    self.add_difference(a.visible_area(), b.visible_area());
                }
                (a, b) => {
                    for layer in a.into_iter().chain(b) {
                        self.add(layer.visible_area());
                    }
                }
            }
        }
    }

    /// Adds what is only in one of two areas.
    fn add_difference(&mut self, a: Area, b: Area) {
        if a == b {
            return;
        }
        let common = a.intersect(&b);
        if common.is_empty() {
            self.add(a);
            self.add(b);
            return;
        }
        let all = a.union(&b);
        for area in without(all, common) {
            self.add(area);
        }
    }

    /// The smallest rectangle around all changes.
    pub(super) fn bounds(&self) -> Area {
        let rows = |i: usize| (i * BAND) as i32;
        let bands = self.bands.iter().enumerate();
        let areas = bands.flat_map(|(i, band)| {
            band.iter().map(move |(x0, x1)| Area {
                x0: *x0,
                y0: rows(i),
                x1: *x1,
                y1: rows(i + 1).min(self.height),
            })
        });
        areas.fold(Area::default(), |all, area| all.union(&area))
    }

    /// Paints everything that has changed, and forgets the changes.
    pub(super) fn paint<'a>(
        &mut self,
        layers: impl Iterator<Item = &'a Layer>,
        frame: &mut Frame,
        is_blank: bool,
        threads: usize,
    ) {
        for band in &mut self.bands {
            join(band);
        }
        let columns = self.bands.iter().map(|band| {
            let widths = band.iter().map(|(x0, x1)| (x1 - x0) as usize);
            widths.sum()
        });
        let columns: Vec<usize> = columns.collect();
        // Which layers there are in each band, from back to front.
        let mut lists: Vec<Vec<&Layer>> = vec![Vec::new(); self.bands.len()];
        let mut effort = 0;
        for layer in layers.filter(|layer| layer.is_visible()) {
            let rows = layer.area.y0 as usize..layer.area.y1 as usize;
            for i in rows.start / BAND..rows.end.div_ceil(BAND) {
                if columns[i] > 0 {
                    lists[i].push(layer);
                    let rows = rows.end.min((i + 1) * BAND) - rows.start.max(i * BAND);
                    // A pixel takes less than a nanosecond, and many are not
                    // covered at all.
                    effort += rows * layer.area.width().min(columns[i]) / 4;
                }
            }
        }
        let threads = threads::useful(effort, threads);
        let stride = 4 * self.width as usize;
        let rows = frame.pixels.chunks_mut(BAND * stride);
        let bands = rows.zip(lists.iter().zip(&self.bands)).enumerate();
        let bands = bands.filter(|(_, (_, (_, columns)))| !columns.is_empty());
        let mut buffers = vec![Vec::new(); threads];
        share(
            bands,
            &mut buffers,
            |(i, (pixels, (layers, columns))), row| {
                paint_band(pixels, stride, i * BAND, layers, columns, is_blank, row);
            },
        );
        self.clear();
    }
}

/// Paints some columns of a band.
fn paint_band(
    pixels: &mut [u8],
    stride: usize,
    top: usize,
    layers: &[&Layer],
    columns: &[(i32, i32)],
    is_blank: bool,
    row: &mut Vec<u8>,
) {
    if !is_blank {
        for pixels in pixels.chunks_exact_mut(stride) {
            for &(x0, x1) in columns {
                pixels[4 * x0 as usize..4 * x1 as usize].fill(0);
            }
        }
    }
    let top = top as i32;
    let bottom = top + (pixels.len() / stride) as i32;
    for layer in layers {
        for &(x0, x1) in columns {
            let (x0, x1) = (x0.max(layer.area.x0), x1.min(layer.area.x1));
            if x0 >= x1 {
                continue;
            }
            for y in layer.area.y0.max(top)..layer.area.y1.min(bottom) {
                let start = (y - top) as usize * stride;
                let pixels = &mut pixels[start..start + stride];
                layer.paint(
                    &mut pixels[4 * x0 as usize..4 * x1 as usize],
                    y,
                    (x0, x1),
                    row,
                );
            }
        }
    }
}

/// Puts columns in order, and joins those that touch.
fn join(columns: &mut Vec<(i32, i32)>) {
    if columns.len() < 2 {
        return;
    }
    columns.sort_unstable();
    let mut count = 1;
    for i in 1..columns.len() {
        let next = columns[i];
        let last = &mut columns[count - 1];
        if next.0 <= last.1 {
            last.1 = last.1.max(next.1);
        } else {
            columns[count] = next;
            count += 1;
        }
    }
    columns.truncate(count);
}

/// The parts of an area around a hole: above, below, on the left and on the
/// right.
pub(super) fn without(area: Area, hole: Area) -> [Area; 4] {
    let hole = area.intersect(&hole);
    if hole.is_empty() {
        return [area, Area::default(), Area::default(), Area::default()];
    }
    [
        Area {
            y1: hole.y0,
            ..area
        },
        Area {
            y0: hole.y1,
            ..area
        },
        Area {
            x1: hole.x0,
            y0: hole.y0,
            y1: hole.y1,
            ..area
        },
        Area {
            x0: hole.x1,
            y0: hole.y0,
            y1: hole.y1,
            ..area
        },
    ]
}
