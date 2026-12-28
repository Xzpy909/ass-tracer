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

    /// Paints a part of its area. The pixels start with the first one of that
    /// part, and rows are `stride` bytes apart. If this is the `FIRST` layer,
    /// nothing is left of what was there before.
    fn paint<const FIRST: bool>(
        &self,
        pixels: &mut [u8],
        stride: usize,
        part: &Area,
        buffer: &mut Vec<u8>,
    ) {
        let ink = Ink::new(self.color, self.opacity);
        let width = part.width();
        let rows = pixels.chunks_mut(stride).zip(part.y0..part.y1);
        let coverage = self.mask.rows(part.moved(-self.x, -self.y));
        for ((pixels, y), coverage) in rows.zip(coverage) {
            let pixels = &mut pixels[..4 * width];
            if let Some((shape, inverse)) = &self.shape {
                buffer.clear();
                buffer.extend_from_slice(coverage);
                clip(buffer, shape, *inverse, y, part.x0);
                ink.paint::<FIRST>(pixels, buffer);
            } else {
                ink.paint::<FIRST>(pixels, coverage);
            }
        }
    }

    /// The mask without what the shape hides, and where its zero point is.
    pub(super) fn clipped(&self) -> (Arc<Mask>, (i32, i32)) {
        let Some((shape, inverse)) = &self.shape else {
            return (Arc::clone(&self.mask), (self.x, self.y));
        };
        let mask = self.clipped.get_or_init(|| {
            let area = self.area;
            let mut mask = Mask::new(area, self.mask.data.pool());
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

/// A colour that covers pixels in part.
struct Ink {
    /// For as many pixels as a block has.
    color: [u8; 4 * BLOCK],
    opacity: u8,
}

impl Ink {
    fn new(Rgb { r, g, b }: Rgb, opacity: u8) -> Self {
        Self {
            color: std::array::from_fn(|i| [r, g, b, 255][i % 4]),
            opacity,
        }
    }

    /// Paints over pixels, or replaces them if this is the `FIRST` layer.
    fn paint<const FIRST: bool>(&self, pixels: &mut [u8], coverage: &[u8]) {
        let (blocks, rest) = coverage.as_chunks::<BLOCK>();
        let (pixels, pixels_left) = pixels.as_chunks_mut::<{ 4 * BLOCK }>();
        for (pixels, coverage) in pixels.iter_mut().zip(blocks) {
            if *coverage == [0; BLOCK] {
                if FIRST {
                    *pixels = [0; 4 * BLOCK];
                }
            } else if self.opacity == 255 && *coverage == [255; BLOCK] {
                *pixels = self.color;
            } else {
                self.paint_block::<FIRST>(pixels, coverage);
            }
        }
        if !rest.is_empty() {
            let mut block = [0; 4 * BLOCK];
            let mut coverage = [0; BLOCK];
            block[..pixels_left.len()].copy_from_slice(pixels_left);
            coverage[..rest.len()].copy_from_slice(rest);
            self.paint_block::<FIRST>(&mut block, &coverage);
            pixels_left.copy_from_slice(&block[..pixels_left.len()]);
        }
    }

    /// This is written in small steps because the compiler makes each of them
    /// fast on its own.
    #[inline(always)]
    fn paint_block<const FIRST: bool>(&self, pixels: &mut [u8; 4 * BLOCK], coverage: &[u8; BLOCK]) {
        let color = &self.color;
        let opacity = u16::from(self.opacity);
        let divided = |v: [u16; 16]| v.map(|v| ((u32::from(v + 128) * 257) >> 16) as u16);
        let four_pixels = pixels.as_chunks_mut::<16>().0.iter_mut();
        for (pixels, coverage) in four_pixels.zip(coverage.as_chunks::<4>().0) {
            let mut alpha: [u16; 16] = std::array::from_fn(|i| u16::from(coverage[i / 4]));
            if opacity < 255 {
                alpha = divided(alpha.map(|v| v * opacity));
            }
            let mix = std::array::from_fn(|i| {
                let new = u16::from(color[i]) * alpha[i];
                // Both parts together are at most 255 * 255.
                let old = u16::from(pixels[i]) * (255 - alpha[i]);
                if FIRST { new } else { new + old }
            });
            *pixels = divided(mix).map(|v| v as u8);
        }
    }
}

/// Where the picture has to be painted again.
#[derive(Debug, Default)]
pub(super) struct Changes {
    width: i32,
    height: i32,
    /// The parts of each band that have to be painted.
    bands: Vec<Vec<Area>>,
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
        for i in bands {
            let part = Area {
                y0: area.y0.max((i * BAND) as i32),
                y1: area.y1.min(((i + 1) * BAND) as i32),
                ..area
            };
            // Most of the time, this is close to what was added last.
            match self.bands[i].last_mut() {
                Some(last) if last.x0 <= part.x1 && part.x0 <= last.x1 => {
                    *last = last.union(&part);
                }
                _ => self.bands[i].push(part),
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
        let parts = self.bands.iter().flatten();
        parts.fold(Area::default(), |all, part| all.union(part))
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
            let widths = band.iter().map(Area::width);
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
        let bands = bands.filter(|(_, (_, (_, parts)))| !parts.is_empty());
        let mut buffers = vec![Vec::new(); threads];
        share(
            bands,
            &mut buffers,
            |(i, (pixels, (layers, parts))), buffer| {
                let mut band = Band {
                    pixels,
                    stride,
                    top: (i * BAND) as i32,
                };
                for part in parts {
                    band.paint(part, layers, is_blank, buffer);
                }
            },
        );
        self.clear();
    }
}

/// Some rows of a picture.
struct Band<'a> {
    pixels: &'a mut [u8],
    /// The number of bytes in a row.
    stride: usize,
    /// The number of the first row.
    top: i32,
}

impl Band<'_> {
    /// Everything from the first pixel of an area on.
    fn from(&mut self, area: &Area) -> &mut [u8] {
        let start = (area.y0 - self.top) as usize * self.stride;
        &mut self.pixels[start + 4 * area.x0 as usize..]
    }

    fn clear(&mut self, part: &Area) {
        let (stride, width) = (self.stride, 4 * part.width());
        for row in self.from(part).chunks_mut(stride).take(part.height()) {
            row[..width].fill(0);
        }
    }

    fn paint(&mut self, part: &Area, layers: &[&Layer], is_blank: bool, buffer: &mut Vec<u8>) {
        let stride = self.stride;
        let layers = layers
            .iter()
            .map(|layer| (layer, part.intersect(&layer.area)));
        let mut layers = layers.filter(|(_, area)| !area.is_empty());
        if !is_blank {
            // Where the first layer is, nothing has to be cleared before.
            let first = layers.next();
            let hole = first.map_or(Area::default(), |(_, area)| area);
            for rest in without(*part, hole) {
                if !rest.is_empty() {
                    self.clear(&rest);
                }
            }
            if let Some((layer, area)) = first {
                layer.paint::<true>(self.from(&area), stride, &area, buffer);
            }
        }
        for (layer, area) in layers {
            layer.paint::<false>(self.from(&area), stride, &area, buffer);
        }
    }
}

/// Puts the parts of a band in order, and joins those that touch.
fn join(parts: &mut Vec<Area>) {
    if parts.len() < 2 {
        return;
    }
    parts.sort_unstable_by_key(|part| part.x0);
    let mut count = 1;
    for i in 1..parts.len() {
        let next = parts[i];
        let last = &mut parts[count - 1];
        if next.x0 <= last.x1 {
            *last = last.union(&next);
        } else {
            parts[count] = next;
            count += 1;
        }
    }
    parts.truncate(count);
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
