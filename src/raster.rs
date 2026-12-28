//! Turning polygons into pixels.
//!
//! Each line of a polygon says how much of the pixels below it is inside: more
//! where the line goes to the right, less where it goes to the left. Adding
//! that up from top to bottom gives the exact share of every pixel. A point is
//! inside if the lines around it do not cancel out.

use std::cmp::Ordering;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};

use crate::buffer::{Buffer, Pool};
use crate::drawing::Point;
use crate::path::{Bounds, Polygons};

/// Rows of masks are made of whole blocks, which can be worked on at once.
pub(crate) const BLOCK: usize = 16;

/// Areas with more pixels than this get a list of the rows that lines touch.
const LARGE: usize = 1 << 15;

/// The depth of shapes on top of each other that small numbers can count.
const DEEP: usize = 120;

/// A rectangle of whole pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Area {
    pub(crate) x0: i32,
    pub(crate) y0: i32,
    pub(crate) x1: i32,
    pub(crate) y1: i32,
}

impl Area {
    /// All pixels that a rectangle touches.
    pub(crate) fn around(bounds: Bounds) -> Self {
        Self {
            x0: bounds.min.x.floor() as i32,
            y0: bounds.min.y.floor() as i32,
            x1: bounds.max.x.ceil() as i32,
            y1: bounds.max.y.ceil() as i32,
        }
    }

    pub(crate) fn width(&self) -> usize {
        usize::try_from(i64::from(self.x1) - i64::from(self.x0)).unwrap_or(0)
    }

    pub(crate) fn height(&self) -> usize {
        usize::try_from(i64::from(self.y1) - i64::from(self.y0)).unwrap_or(0)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    /// The number of pixels.
    pub(crate) fn size(&self) -> usize {
        self.width().saturating_mul(self.height())
    }

    /// The area with some space added on every side.
    pub(crate) fn grown(&self, x: i32, y: i32) -> Self {
        Self {
            x0: self.x0.saturating_sub(x),
            y0: self.y0.saturating_sub(y),
            x1: self.x1.saturating_add(x),
            y1: self.y1.saturating_add(y),
        }
    }

    /// The area with one more column and row, for something that does not have
    /// to start at a whole pixel.
    pub(crate) fn with_room(&self) -> Self {
        if self.is_empty() {
            return *self;
        }
        Self {
            x1: self.x1.saturating_add(1),
            y1: self.y1.saturating_add(1),
            ..*self
        }
    }

    pub(crate) fn moved(&self, x: i32, y: i32) -> Self {
        Self {
            x0: self.x0.saturating_add(x),
            y0: self.y0.saturating_add(y),
            x1: self.x1.saturating_add(x),
            y1: self.y1.saturating_add(y),
        }
    }

    pub(crate) fn intersect(&self, other: &Self) -> Self {
        Self {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        }
    }

    /// The smallest area around both. What is empty does not count.
    pub(crate) fn union(&self, other: &Self) -> Self {
        if self.is_empty() {
            *other
        } else if other.is_empty() {
            *self
        } else {
            Self {
                x0: self.x0.min(other.x0),
                y0: self.y0.min(other.y0),
                x1: self.x1.max(other.x1),
                y1: self.y1.max(other.y1),
            }
        }
    }

    /// The area with enough columns on the right for whole blocks.
    fn whole_blocks(&self) -> Self {
        if self.is_empty() {
            return Self::default();
        }
        let width = self.width().next_multiple_of(BLOCK);
        Self {
            x1: (i64::from(self.x0) + width as i64) as i32,
            ..*self
        }
    }
}

/// How much of each pixel is covered, from 0 to 255.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Mask {
    /// Its width is a multiple of [`BLOCK`].
    pub(crate) area: Area,
    pub(crate) data: Buffer<u8>,
    number: Number,
}

/// What others know a mask by. Only those that are asked for it get one.
#[derive(Debug, Default)]
struct Number(OnceLock<u64>);

/// A copy is there to be changed.
impl Clone for Number {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl PartialEq for Number {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Mask {
    /// A mask that covers nothing yet. It can be wider than the area.
    pub(crate) fn new(area: Area, pool: Option<&Arc<Pool>>) -> Self {
        let area = area.whole_blocks();
        Self::with_data(area, Buffer::zeros(area.size(), pool))
    }

    /// A mask with one number for each pixel of an area, whose width is a
    /// multiple of [`BLOCK`].
    pub(crate) fn with_data(area: Area, data: Buffer<u8>) -> Self {
        Self {
            area,
            data,
            number: Number::default(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// No other mask has the same number.
    pub(crate) fn number(&self) -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        *self.number.0.get_or_init(|| NEXT.fetch_add(1, Relaxed))
    }

    /// The smallest area around everything that is covered.
    pub(crate) fn ink(&self) -> Area {
        let width = self.area.width();
        let (mut ink, mut x0, mut x1) = (Area::default(), width, 0);
        if width == 0 {
            return ink;
        }
        for (y, row) in (self.area.y0..).zip(self.data.chunks_exact(width)) {
            let Some(first) = row.iter().position(|v| *v > 0) else {
                continue;
            };
            let last = row.iter().rposition(|v| *v > 0).unwrap_or(first);
            (x0, x1) = (x0.min(first), x1.max(last + 1));
            if ink.y1 == ink.y0 {
                ink.y0 = y;
            }
            ink.y1 = y + 1;
        }
        ink.x0 = self.area.x0 + x0 as i32;
        ink.x1 = self.area.x0 + x1 as i32;
        ink
    }

    /// The coverage of one row, for a range of columns inside the mask.
    pub(crate) fn row(&self, y: i32, x0: i32, x1: i32) -> &[u8] {
        let start = (y - self.area.y0) as usize * self.area.width();
        let column = |x: i32| start + (x - self.area.x0) as usize;
        &self.data[column(x0)..column(x1)]
    }

    /// The coverage of each row in a part of the mask.
    pub(crate) fn rows(&self, part: Area) -> impl Iterator<Item = &[u8]> {
        let (whole, width) = (self.area.width(), part.width());
        let above = (part.y0 - self.area.y0) as usize * whole;
        let start = above + (part.x0 - self.area.x0) as usize;
        let rows = self.data[start..].chunks(whole);
        rows.take(part.height()).map(move |row| &row[..width])
    }

    pub(crate) fn row_mut(&mut self, y: i32, x0: i32, x1: i32) -> &mut [u8] {
        let start = (y - self.area.y0) as usize * self.area.width();
        let column = |x: i32| start + (x - self.area.x0) as usize;
        &mut self.data[column(x0)..column(x1)]
    }

    /// Changes each pixel together with the one of another mask that is moved
    /// by whole pixels. What is outside of this one is left out.
    pub(crate) fn combine(
        &mut self,
        other: &Self,
        (x, y): (i32, i32),
        change: impl Fn(u8, u8) -> u8,
    ) {
        let place = other.area.moved(x, y);
        let common = place.intersect(&self.area);
        if common.is_empty() {
            return;
        }
        let whole = common.x0 == place.x0 && common.x1 == place.x1;
        for row in common.y0..common.y1 {
            let from = other.row(row - y, common.x0 - x, common.x1 - x);
            let to = self.row_mut(row, common.x0, common.x1);
            if whole {
                // The compiler makes this fast because it knows the length.
                let blocks = to.as_chunks_mut::<BLOCK>().0.iter_mut();
                for (to, from) in blocks.zip(from.as_chunks::<BLOCK>().0) {
                    *to = std::array::from_fn(|i| change(to[i], from[i]));
                }
            } else {
                for (to, from) in to.iter_mut().zip(from) {
                    *to = change(*to, *from);
                }
            }
        }
    }

    /// Covers what another mask covers. Pixels that both cover in part end up
    /// with the sum, as if the parts were next to each other.
    pub(crate) fn add(&mut self, other: &Self, by: (i32, i32)) {
        self.combine(other, by, u8::saturating_add);
    }

    /// Moves the mask to the right and down by less than a pixel, in 1/64.
    pub(crate) fn shifted(&self, right: u16, down: u16) -> Self {
        let area = Area {
            x1: self.area.x1 + i32::from(right > 0),
            y1: self.area.y1 + i32::from(down > 0),
            ..self.area
        };
        let mut result = Self::new(area, self.data.pool());
        let (from, to) = (self.area.width(), result.area.width());
        if from == 0 {
            return result;
        }
        // Rows with their part that goes on to the next column.
        let mut above = vec![0u16; to];
        let mut here = vec![0u16; to];
        let mut rows = self.data.chunks_exact(from);
        for out in result.data.chunks_exact_mut(to) {
            match rows.next() {
                Some(row) => {
                    for (here, v) in here.iter_mut().zip(row) {
                        *here = u16::from(*v) * (64 - right);
                    }
                    here[from..].fill(0);
                    if right > 0 {
                        for (here, v) in here[1..].iter_mut().zip(row) {
                            *here += u16::from(*v) * right;
                        }
                    }
                }
                None => here.fill(0),
            }
            for ((out, above), here) in out.iter_mut().zip(&above).zip(&here) {
                let sum =
                    u32::from(*above) * u32::from(down) + u32::from(*here) * u32::from(64 - down);
                *out = ((sum + 2048) >> 12) as u8;
            }
            std::mem::swap(&mut above, &mut here);
        }
        result
    }
}

/// A corner of a polygon in 1/256 of a pixel, from the corner of a canvas.
#[derive(Clone, Copy, Debug, Default)]
struct Dot {
    x: i32,
    y: i32,
}

/// Memory for filling shapes, which can be used again.
#[derive(Debug, Default)]
pub(crate) struct Canvas {
    small: Cells<i16>,
    large: Cells<i32>,
    /// Where the memory of the masks is from.
    pub(crate) pool: Arc<Pool>,
}

impl Canvas {
    /// Covers everything that is inside of some shapes. Those with the flag
    /// are taken away from the others. `depth` is how many of their parts may
    /// lie on top of each other. The mask can be wider than the area.
    ///
    /// Returns which way the lines go around what is inside as well.
    pub(crate) fn fill(
        &mut self,
        area: Area,
        shapes: &[(&Polygons, bool)],
        offset: Point,
        depth: usize,
    ) -> (Mask, Turns) {
        let area = area.whole_blocks();
        if area.is_empty() {
            return Default::default();
        }
        let data = Buffer::new(area.size(), Some(&self.pool));
        let mut mask = Mask::with_data(area, data);
        let turns = if depth > DEEP {
            self.large.fill(&mut mask, shapes, offset)
        } else {
            self.small.fill(&mut mask, shapes, offset)
        };
        (mask, turns)
    }
}

/// The ways in which lines go around what is inside of a shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Turns {
    /// Like the hands of a clock.
    pub(crate) clockwise: bool,
    /// The other way.
    pub(crate) counterclockwise: bool,
}

/// A number that counts how much is covered, where 256 is a whole pixel.
trait Cell: Copy + Default + Ord {
    /// Less than this can also be an error from rounding.
    const LEAST: Self;
    const MOST: Self;

    fn add<const NEGATIVE: bool>(&mut self, by: i32);
    fn sum(self, other: Self) -> Self;
    fn coverage(self) -> u8;
}

impl Cell for i16 {
    const LEAST: Self = -40;
    const MOST: Self = 40;

    fn add<const NEGATIVE: bool>(&mut self, by: i32) {
        let by = by as i16;
        *self = if NEGATIVE {
            self.wrapping_sub(by)
        } else {
            self.wrapping_add(by)
        };
    }

    fn sum(self, other: Self) -> Self {
        self.wrapping_add(other)
    }

    fn coverage(self) -> u8 {
        self.unsigned_abs().min(255) as u8
    }
}

impl Cell for i32 {
    const LEAST: Self = -40;
    const MOST: Self = 40;

    fn add<const NEGATIVE: bool>(&mut self, by: i32) {
        *self = if NEGATIVE {
            self.wrapping_sub(by)
        } else {
            self.wrapping_add(by)
        };
    }

    fn sum(self, other: Self) -> Self {
        self.wrapping_add(other)
    }

    fn coverage(self) -> u8 {
        self.unsigned_abs().min(255) as u8
    }
}

/// Changes in coverage from each pixel to the one below it.
#[derive(Debug, Default)]
struct Cells<T> {
    /// Two rows more than the mask has. Everything is zero between uses.
    data: Vec<T>,
    width: usize,
    height: usize,
    sums: Vec<T>,
    row: Vec<u8>,
    dots: Vec<Dot>,
    /// How many more lines touch each row than the one above. This is empty
    /// for small areas.
    touched: Vec<i32>,
}

impl<T: Cell> Cells<T> {
    /// The mask still has no data.
    fn fill(&mut self, mask: &mut Mask, shapes: &[(&Polygons, bool)], offset: Point) -> Turns {
        (self.width, self.height) = (mask.area.width(), mask.area.height());
        let size = self.width * (self.height + 2);
        if self.data.len() < size {
            self.data.resize(size, T::default());
        }
        self.touched.clear();
        if size > LARGE {
            self.touched.resize(self.height + 3, 0);
        }
        let origin = Point {
            x: offset.x - f64::from(mask.area.x0),
            y: offset.y - f64::from(mask.area.y0),
        };
        let mut dots = std::mem::take(&mut self.dots);
        for &(polygons, negative) in shapes {
            for polygon in polygons.iter() {
                self.polygon(polygon, origin, negative, &mut dots);
            }
        }
        self.dots = dots;
        self.finish(&mut mask.data)
    }

    fn polygon(&mut self, polygon: &[Point], origin: Point, negative: bool, dots: &mut Vec<Dot>) {
        let (width, height) = (self.width as f64, self.height as f64);
        let place = |p: &Point| Point {
            x: p.x + origin.x,
            y: p.y + origin.y,
        };
        let mut inside = true;
        dots.clear();
        dots.extend(polygon.iter().map(|p| {
            let p = place(p);
            inside &= p.x >= 0.0 && p.x <= width && p.y >= 0.0 && p.y <= height;
            dot(p)
        }));
        if inside {
            let mut last = dots.last().copied().unwrap_or_default();
            for &dot in &*dots {
                self.line(last, dot, negative);
                last = dot;
            }
        } else {
            let mut last = polygon.last().map(place).unwrap_or_default();
            for p in polygon.iter().map(place) {
                self.partial_line(last, p, negative);
                last = p;
            }
        }
    }

    /// Adds a line that can be partly or completely outside.
    fn partial_line(&mut self, a: Point, b: Point, negative: bool) {
        let (width, height) = (self.width as f64, self.height as f64);
        // What is on the left or on the right changes nothing.
        if a.x.max(b.x) <= 0.0 || a.x.min(b.x) >= width || a.x == b.x {
            return;
        }
        let at_column = |p: Point, x: f64| {
            if p.x == x {
                p
            } else {
                let y = a.y + (b.y - a.y) * ((x - a.x) / (b.x - a.x));
                Point { x, y }
            }
        };
        let (start, end) = (
            at_column(a, a.x.clamp(0.0, width)),
            at_column(b, b.x.clamp(0.0, width)),
        );
        // What is above counts for all rows, and what is below for none.
        let in_rows = |p: Point| {
            dot(Point {
                x: p.x,
                y: p.y.clamp(0.0, height),
            })
        };
        let mut pen = in_rows(start);
        let edges = if a.y < b.y {
            [0.0, height]
        } else {
            [height, 0.0]
        };
        for y in edges {
            if (start.y < y) != (end.y < y) {
                let part = (y - start.y) / (end.y - start.y);
                let x = start.x + (end.x - start.x) * part;
                let next = dot(Point {
                    x: x.clamp(0.0, width),
                    y,
                });
                self.line(pen, next, negative);
                pen = next;
            }
        }
        self.line(pen, in_rows(end), negative);
    }

    /// Adds a line that is inside.
    fn line(&mut self, a: Dot, b: Dot, negative: bool) {
        match (a.x.cmp(&b.x), negative) {
            (Ordering::Less, false) => self.rightwards::<false>(a, b),
            (Ordering::Less, true) => self.rightwards::<true>(a, b),
            (Ordering::Greater, false) => self.rightwards::<true>(b, a),
            (Ordering::Greater, true) => self.rightwards::<false>(b, a),
            (Ordering::Equal, _) => {}
        }
    }

    /// Adds a line that goes to the right, or takes it away.
    fn rightwards<const NEGATIVE: bool>(&mut self, a: Dot, b: Dot) {
        let (width, height) = (b.x - a.x, b.y - a.y);
        if !self.touched.is_empty() {
            let (top, bottom) = (a.y.min(b.y) >> 8, a.y.max(b.y) >> 8);
            self.touched[top as usize] += 1;
            self.touched[bottom as usize + 2] -= 1;
        }
        let (first, last) = ((a.x >> 8) as usize, ((b.x - 1) >> 8) as usize);
        let start = if first == last {
            width
        } else {
            256 - (a.x & 255)
        };
        let end = b.x - ((last as i32) << 8);
        if height == 0 {
            // What is most common of all can also be the fastest.
            let row = (a.y >> 8) as usize * self.width;
            let below = a.y & 255;
            let (above, cells) = self.data[row..].split_at_mut(self.width);
            let mut add = |column: usize, width: i32| {
                let rest = (width * below) >> 8;
                above[column].add::<NEGATIVE>(width - rest);
                cells[column].add::<NEGATIVE>(rest);
            };
            add(first, start);
            if first < last {
                (first + 1..last).for_each(|column| add(column, 256));
                add(last, end);
            }
            return;
        }
        // How far it goes to the right for each step down or up, and how far
        // down for each step to the right, in 1/65536.
        let (w, h) = (f64::from(width), f64::from(height));
        let ratio = (w / h.abs() * 65536.0) as i64;
        if first == last {
            self.column::<NEGATIVE>(first, a.y, b.y, width, ratio);
            return;
        }
        let slope = (h / w * 65536.0) as i64;
        let mut exact = (i64::from(a.y) << 16) + slope * i64::from(start);
        let mut y = (exact >> 16) as i32;
        self.column::<NEGATIVE>(first, a.y, y, start, ratio);
        for column in first + 1..last {
            exact += slope << 8;
            let next = (exact >> 16) as i32;
            self.column::<NEGATIVE>(column, y, next, 256, ratio);
            y = next;
        }
        self.column::<NEGATIVE>(last, y, b.y, end, ratio);
    }

    /// Adds the part of a line that is in one column. It starts and ends at
    /// some height and is `width` wide.
    #[inline(always)]
    fn column<const NEGATIVE: bool>(
        &mut self,
        column: usize,
        start: i32,
        end: i32,
        width: i32,
        ratio: i64,
    ) {
        let (top, bottom) = (start.min(end), start.max(end));
        let (first, last) = ((top >> 8) as usize, (bottom >> 8) as usize);
        let row = self.width;
        let cells = &mut self.data[first * row + column..];
        // Of the row that it is in, only what is below it is covered, and the
        // rest follows in the next row.
        if first == last {
            let rest = (width * ((top & 255) + (bottom & 255))) >> 9;
            cells[0].add::<NEGATIVE>(width - rest);
            cells[row].add::<NEGATIVE>(rest);
            return;
        }
        let triangle = |height: i32| ((ratio * i64::from(height * height)) >> 25) as i32;
        let above = 256 - (top & 255);
        let (start, end) = (triangle(above), triangle(bottom & 255));
        cells[0].add::<NEGATIVE>(start);
        let mut done = start;
        let mut at = row;
        if last > first + 1 {
            // In the middle of each row, it has come this far.
            let mut place = ratio * i64::from(above + 128);
            for _ in first + 1..last {
                let now = (place >> 16) as i32;
                cells[at].add::<NEGATIVE>(now - done);
                done = now;
                place += ratio << 8;
                at += row;
            }
        }
        cells[at].add::<NEGATIVE>(width - end - done);
        cells[at + row].add::<NEGATIVE>(end);
    }

    /// Adds everything up and starts again from zero.
    fn finish(&mut self, result: &mut Buffer<u8>) -> Turns {
        let width = self.width;
        let size = width * self.height;
        self.sums.clear();
        self.sums.resize(width, T::default());
        self.row.resize(width, 0);
        let mut lines = 0;
        let mut lowest = [T::default(); BLOCK];
        let mut highest = [T::default(); BLOCK];
        for (y, cells) in self.data[..size].chunks_exact_mut(width).enumerate() {
            if let Some(change) = self.touched.get(y) {
                lines += change;
                if lines == 0 && y > 0 {
                    // It is the same as the one above.
                    result.repeat(width);
                    continue;
                }
            }
            let cells = cells.as_chunks_mut::<BLOCK>().0.iter_mut();
            let sums = self.sums.as_chunks_mut::<BLOCK>().0;
            let row = self.row.as_chunks_mut::<BLOCK>().0;
            for ((cells, sums), out) in cells.zip(sums).zip(row) {
                *sums = std::array::from_fn(|i| sums[i].sum(cells[i]));
                *cells = [T::default(); BLOCK];
                lowest = std::array::from_fn(|i| lowest[i].min(sums[i]));
                highest = std::array::from_fn(|i| highest[i].max(sums[i]));
                *out = std::array::from_fn(|i| sums[i].coverage());
            }
            result.extend(&self.row);
        }
        self.data[size..size + 2 * width].fill(T::default());
        Turns {
            clockwise: highest.iter().any(|v| *v > T::MOST),
            counterclockwise: lowest.iter().any(|v| *v < T::LEAST),
        }
    }
}

/// Rounds to 1/256 of a pixel. Coordinates are never negative here.
fn dot(p: Point) -> Dot {
    Dot {
        x: (p.x * 256.0 + 0.5) as i32,
        y: (p.y * 256.0 + 0.5) as i32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::parse_drawing;
    use crate::path::{Path, offset};

    const LIMITS: Area = Area {
        x0: 0,
        y0: 0,
        x1: 32,
        y1: 20,
    };

    fn shape(s: &str) -> Polygons {
        let mut polygons = Polygons::default();
        Path::from_drawing(&parse_drawing(s)).flatten(&mut polygons, |p| p);
        polygons
    }

    fn fill(shapes: &[(&Polygons, bool)], limits: Area) -> Mask {
        let mut canvas = Canvas::default();
        let result = canvas.fill(limits, shapes, Point::default(), 1);
        // With larger numbers it has to be the same.
        let other = canvas.fill(limits, shapes, Point::default(), 1000);
        assert_eq!(result, other);
        result.0
    }

    fn total(mask: &Mask) -> f64 {
        mask.data.iter().map(|v| f64::from(*v) / 255.0).sum()
    }

    #[test]
    fn partial_pixels() {
        let mask = fill(&[(&shape("m 1.5 1 l 4 1 4 2.25 1.5 2.25"), false)], LIMITS);
        assert_eq!(mask.row(1, 0, 5), [0, 128, 255, 255, 0]);
        assert_eq!(mask.row(2, 0, 5), [0, 32, 64, 64, 0]);
        assert_eq!(mask.row(3, 0, 5), [0; 5]);
    }

    #[test]
    fn areas() {
        let triangle = fill(&[(&shape("m 0 0 l 10 0 0 10"), false)], LIMITS);
        assert!((total(&triangle) - 50.0).abs() < 0.3);
        // The inner square turns the other way and makes a hole.
        let ring = shape("m 0 0 l 10 0 10 10 0 10 m 2 2 l 2 8 8 8 8 2");
        assert_eq!(total(&fill(&[(&ring, false)], LIMITS)), 64.0);
        // Overlapping parts do not count twice.
        let twice = shape("m 0 0 l 10 0 10 10 0 10 m 5 5 l 15 5 15 15 5 15");
        assert_eq!(total(&fill(&[(&twice, false)], LIMITS)), 175.0);
        // One shape can be taken away from another.
        let (large, small) = (
            shape("m 0 0 l 10 0 10 10 0 10"),
            shape("m 2 2 l 8 2 8 8 2 8"),
        );
        let ring = fill(&[(&large, false), (&small, true)], LIMITS);
        assert_eq!(total(&ring), 64.0);
        // Two that meet inside of a pixel leave no gap.
        let halves = [
            shape("m 0 0 l 4.5 0 4.5 9 0 9"),
            shape("m 4.5 0 l 9 0 9 9 4.5 9"),
        ];
        let both = fill(&[(&halves[0], false), (&halves[1], false)], LIMITS);
        assert_eq!(total(&both), 81.0);
    }

    /// Compares with the share of points inside, for shapes whose parts do not
    /// overlap.
    #[test]
    fn every_pixel_is_exact() {
        for text in [
            "m 1.3 2.1 l 28.7 4.9 17.2 18.6 3.4 9.9",
            "m 2 1 l 3.5 19 5 1.5 6.1 18.2 30 17 31 3",
            "m 5 5 b 30 -4 40 30 12 18 b -9 9 3 6 5 5",
            "m 1 1 l 30.9 1.2 30.8 1.9 1.2 1.7 m 9 4 l 9.3 19 9.9 4",
            "m -9 7 l 20 -30 60 11 14 47",
            "m 8 -5 l 24 -5 12 40 9 30 -40 30",
        ] {
            let shape = shape(text);
            let mask = fill(&[(&shape, false)], LIMITS);
            let samples = 32;
            for y in 0..20 {
                // Where the lines cross each sample row.
                let mut counts = [0u32; 32];
                for sample in 0..samples {
                    let row = f64::from(y) + (f64::from(sample) + 0.5) / f64::from(samples);
                    let mut crossings = Vec::new();
                    for polygon in shape.iter() {
                        for (i, a) in polygon.iter().enumerate() {
                            let b = polygon[(i + 1) % polygon.len()];
                            if (a.y <= row) != (b.y <= row) {
                                crossings.push(a.x + (row - a.y) / (b.y - a.y) * (b.x - a.x));
                            }
                        }
                    }
                    crossings.sort_by(f64::total_cmp);
                    for pair in crossings.as_chunks::<2>().0 {
                        for (x, count) in counts.iter_mut().enumerate() {
                            for sample in 0..samples {
                                let x = x as f64 + (f64::from(sample) + 0.5) / f64::from(samples);
                                *count += u32::from(pair[0] <= x && x < pair[1]);
                            }
                        }
                    }
                }
                for (x, count) in counts.iter().enumerate() {
                    let expected = f64::from(*count) / f64::from(samples * samples) * 255.0;
                    let value = f64::from(mask.row(y, x as i32, x as i32 + 1)[0]);
                    assert!(
                        (value - expected).abs() < 6.0,
                        "{text}: {value} instead of {expected} at {x}, {y}"
                    );
                }
            }
        }
    }

    #[test]
    fn outline_of_a_square() {
        for square in ["m 5 5 l 15 5 15 15 5 15", "m 5 5 l 5 15 15 15 15 5"] {
            let square = shape(square);
            let mut sides = [Polygons::default(), Polygons::default()];
            let width = Point { x: 2.0, y: 2.0 };
            offset(&square, width, true, &mut sides[0]);
            offset(&square, width, false, &mut sides[1]);
            let mut mask = fill(&[(&sides[0], false), (&sides[1], true)], LIMITS);
            // Two sides of each line, and a full circle for the corners.
            let sides = 4.0 * (10.0 * 4.0) - 4.0 * 4.0;
            let expected = sides + std::f64::consts::PI * 4.0;
            assert!((total(&mask) - expected).abs() < 0.5, "{}", total(&mask));
            mask.add(&fill(&[(&square, false)], LIMITS), (0, 0));
            let expected = 100.0 + 80.0 + std::f64::consts::PI * 4.0;
            assert!((total(&mask) - expected).abs() < 0.5);
        }
    }

    #[test]
    fn moving() {
        let area = Area {
            x0: 2,
            y0: 2,
            x1: 4,
            y1: 4,
        };
        let mask = fill(&[(&shape("m 2 2 l 4 2 4 4 2 4"), false)], area);
        assert_eq!(mask.area.x1, 18);
        assert_eq!(mask.shifted(0, 0), mask);
        let moved = mask.shifted(32, 16);
        assert_eq!(moved.row(2, 2, 6), [96, 191, 96, 0]);
        assert_eq!(moved.row(3, 2, 6), [128, 255, 128, 0]);
        assert_eq!(moved.row(4, 2, 6), [32, 64, 32, 0]);
        assert!((total(&moved) - 4.0).abs() < 0.05);
        // A copy that is only partly inside.
        let mut other = Mask::new(LIMITS, None);
        other.add(&mask, (-3, 17));
        assert_eq!(total(&other), 1.0);
        assert_eq!(other.row(19, 0, 2), [255, 0]);
    }

    #[test]
    fn outside_of_the_limits() {
        let large =
            shape("m -1000000 -1000000 l 1000000 -1000000 1000000 1000000 -1000000 1000000");
        assert_eq!(total(&fill(&[(&large, false)], LIMITS)), 640.0);
        let outside = shape("m 40 30 l 50 30 50 40");
        assert_eq!(total(&fill(&[(&outside, false)], LIMITS)), 0.0);
        assert_eq!(total(&fill(&[], LIMITS)), 0.0);
        // Large areas take a shorter way for rows without lines.
        let area = Area {
            x0: -7,
            y0: -9,
            x1: 600,
            y1: 200,
        };
        let mask = fill(&[(&shape("m 3 5 l 590 5 590 190 3 190"), false)], area);
        assert_eq!(total(&mask), 587.0 * 185.0);
    }
}
