//! Glyph shapes in the TrueType format.

use super::Font;
use super::reader::{i16_at, slice, u16_at, u32_at};
use super::variations::{self, EXTRA_POINTS};
use crate::drawing::Point;
use crate::path::Path;

/// Glyphs can be made of other glyphs. These limits stop hostile fonts.
const MAX_DEPTH: u32 = 8;
const MAX_PARTS: u32 = 256;

/// The points of a glyph.
#[derive(Default)]
struct Shape {
    points: Vec<Point>,
    /// Whether they are on the curve. The others are control points.
    on_curve: Vec<bool>,
    /// The last point of each contour.
    ends: Vec<usize>,
    /// Where the glyph starts, and how much wider than by default it is.
    start: f64,
    wider: f64,
}

/// A 2×2 matrix and an offset.
#[derive(Clone, Copy)]
struct Placement {
    xx: f64,
    yx: f64,
    xy: f64,
    yy: f64,
    offset: Point,
}

impl Placement {
    fn apply(&self, p: Point) -> Point {
        Point {
            x: p.x * self.xx + p.y * self.xy + self.offset.x,
            y: p.x * self.yx + p.y * self.yy + self.offset.y,
        }
    }
}

/// A glyph that is a part of another.
struct Part {
    glyph: u16,
    flags: u16,
    /// How far to move it, or which points have to be in the same place.
    values: (i16, i16),
    placement: Placement,
}

/// What the flags of a part mean.
const WORDS: u16 = 0x0001;
const IS_OFFSET: u16 = 0x0002;
const HAS_SCALE: u16 = 0x0008;
const HAS_MORE: u16 = 0x0020;
const HAS_SCALES: u16 = 0x0040;
const HAS_MATRIX: u16 = 0x0080;
const SETS_WIDTH: u16 = 0x0200;
const SCALES_OFFSET: u16 = 0x0800;

impl Font {
    /// The outline of a glyph, and how much wider than by default it is.
    pub(super) fn glyf_outline(&self, glyph: u16) -> Option<(Path, f64)> {
        let shape = self.glyf_shape(glyph, 0, &mut 0)?;
        let mut path = Path::default();
        let mut start = 0;
        for end in shape.ends {
            let range = start..end + 1;
            start = end + 1;
            let points = shape.points.get(range.clone());
            let Some((points, on_curve)) = points.zip(shape.on_curve.get(range)) else {
                continue;
            };
            let points = points.iter().zip(on_curve).map(|(p, is_on_curve)| {
                let x = p.x - shape.start;
                (Point { x, y: p.y }, *is_on_curve)
            });
            add_contour(&points.collect::<Vec<_>>(), &mut path);
        }
        Some((path, shape.wider))
    }

    fn glyph_data(&self, glyph: u16) -> Option<&[u8]> {
        let loca = self.table(b"loca")?;
        let offset = |i: usize| {
            if self.long_offsets {
                u32_at(loca, 4 * i).map(|v| v as usize)
            } else {
                u16_at(loca, 2 * i).map(|v| 2 * usize::from(v))
            }
        };
        let start = offset(usize::from(glyph))?;
        let table = self.table(b"glyf")?;
        let end = offset(usize::from(glyph) + 1)?.min(table.len());
        table.get(start..end)
    }

    /// The space to the left of a glyph.
    fn left_space(&self, glyph: u16) -> Option<i16> {
        let table = self.table(b"hmtx")?;
        let glyph = usize::from(glyph);
        match glyph.checked_sub(self.advance_count) {
            None => i16_at(table, 4 * glyph + 2),
            // The last glyphs all have the same width.
            Some(rest) => i16_at(table, 4 * self.advance_count + 2 * rest),
        }
    }

    fn glyf_shape(&self, glyph: u16, depth: u32, count: &mut u32) -> Option<Shape> {
        let data = self.glyph_data(glyph)?;
        // Whatever the points say, the glyph starts that far to the right.
        let left = self.left_space(glyph).map(f64::from);
        let x_min = i16_at(data, 2).map(f64::from);
        let start = x_min.zip(left).map_or(0.0, |(x_min, left)| x_min - left);
        let contours = i16_at(data, 0)?;
        if let Ok(contours) = usize::try_from(contours) {
            let mut shape = simple(data, contours)?;
            shape.start = start;
            let Shape { points, ends, .. } = &shape;
            if let Some(changes) = self.point_changes(glyph, points, ends) {
                for (point, change) in shape.points.iter_mut().zip(&changes) {
                    point.x += change.x;
                    point.y += change.y;
                }
                shape.change_width(&changes);
            }
            return Some(shape);
        }
        let mut parts = parts(data)?;
        let mut whole = Shape {
            start,
            ..Shape::default()
        };
        let places: Vec<Point> = parts.iter().map(|part| part.placement.offset).collect();
        if let Some(changes) = self.point_changes(glyph, &places, &[]) {
            for (part, change) in parts.iter_mut().zip(&changes) {
                part.placement.offset.x += change.x;
                part.placement.offset.y += change.y;
            }
            whole.change_width(&changes);
        }
        for part in parts {
            *count += 1;
            if depth >= MAX_DEPTH || *count > MAX_PARTS {
                break;
            }
            let Some(shape) = self.glyf_shape(part.glyph, depth + 1, count) else {
                continue;
            };
            let mut placement = part.placement;
            if part.flags & IS_OFFSET == 0 {
                // The numbers of points count from zero in both.
                let number = |value: i16| {
                    let is_long = part.flags & WORDS != 0;
                    usize::from(value as u16 & if is_long { 0xffff } else { 0xff })
                };
                placement.offset = Point::default();
                let to = whole.points.get(number(part.values.0));
                let from = shape.points.get(number(part.values.1));
                let Some((to, from)) = to.zip(from) else {
                    continue;
                };
                let from = placement.apply(*from);
                placement.offset = Point {
                    x: to.x - from.x,
                    y: to.y - from.y,
                };
            } else if part.flags & SCALES_OFFSET != 0 {
                placement.offset.x *= placement.xx.hypot(placement.xy);
                placement.offset.y *= placement.yy.hypot(placement.yx);
            }
            if part.flags & SETS_WIDTH != 0 {
                (whole.start, whole.wider) = (shape.start, shape.wider);
            }
            let before = whole.points.len();
            let points = shape.points.into_iter();
            whole.points.extend(points.map(|p| placement.apply(p)));
            whole.on_curve.extend(shape.on_curve);
            let ends = shape.ends.into_iter();
            whole.ends.extend(ends.map(|end| before + end));
        }
        Some(whole)
    }

    /// How the points of a glyph move in this form of the font. There are more
    /// at the end for the width.
    fn point_changes(&self, glyph: u16, points: &[Point], ends: &[usize]) -> Option<Vec<Point>> {
        if self.place.is_empty() {
            return None;
        }
        let gvar = self.table(b"gvar")?;
        let mut points = points.to_vec();
        points.extend([Point::default(); EXTRA_POINTS]);
        variations::point_changes(gvar, glyph, &self.place, &points, ends)
    }
}

impl Shape {
    /// The points after those of the glyph are its start and end.
    fn change_width(&mut self, changes: &[Point]) {
        if let Some([start, end, ..]) = changes.last_chunk::<EXTRA_POINTS>() {
            self.start += start.x;
            self.wider = end.x - start.x;
        }
    }
}

/// The parts that a glyph is made of.
fn parts(data: &[u8]) -> Option<Vec<Part>> {
    let mut parts = Vec::new();
    let mut at = 10;
    while parts.len() < MAX_PARTS as usize {
        let flags = u16_at(data, at)?;
        let glyph = u16_at(data, at + 2)?;
        at += 4;
        let values = if flags & WORDS != 0 {
            at += 4;
            (i16_at(data, at - 4)?, i16_at(data, at - 2)?)
        } else {
            at += 2;
            let bytes = slice(data, at - 2, 2)?;
            (
                i16::from(bytes[0].cast_signed()),
                i16::from(bytes[1].cast_signed()),
            )
        };
        let mut placement = Placement {
            xx: 1.0,
            yx: 0.0,
            xy: 0.0,
            yy: 1.0,
            offset: Point {
                x: f64::from(values.0),
                y: f64::from(values.1),
            },
        };
        let mut fraction = || {
            at += 2;
            i16_at(data, at - 2).map(|v| f64::from(v) / 16384.0)
        };
        if flags & HAS_SCALE != 0 {
            placement.xx = fraction()?;
            placement.yy = placement.xx;
        } else if flags & HAS_SCALES != 0 {
            placement.xx = fraction()?;
            placement.yy = fraction()?;
        } else if flags & HAS_MATRIX != 0 {
            placement.xx = fraction()?;
            placement.yx = fraction()?;
            placement.xy = fraction()?;
            placement.yy = fraction()?;
        }
        parts.push(Part {
            glyph,
            flags,
            values,
            placement,
        });
        if flags & HAS_MORE == 0 {
            break;
        }
    }
    Some(parts)
}

/// Reads a glyph that consists of contours.
fn simple(data: &[u8], contours: usize) -> Option<Shape> {
    if contours == 0 {
        return Some(Shape::default());
    }
    let ends: Vec<usize> = (0..contours)
        .map(|i| u16_at(data, 10 + 2 * i).map(usize::from))
        .collect::<Option<_>>()?;
    if !ends.is_sorted() {
        return None;
    }
    let count = ends.last()? + 1;
    let instructions = 10 + 2 * contours;
    let mut pos = instructions + 2 + usize::from(u16_at(data, instructions)?);
    let mut flags = Vec::with_capacity(count);
    while flags.len() < count {
        let flag = *data.get(pos)?;
        pos += 1;
        flags.push(flag);
        if flag & 0x08 != 0 {
            let repeat = usize::from(*data.get(pos)?).min(count - flags.len());
            pos += 1;
            flags.extend(std::iter::repeat_n(flag, repeat));
        }
    }
    let mut coordinates = |short: u8, same: u8| {
        let mut value = 0i32;
        flags
            .iter()
            .map(|flag| {
                if flag & short != 0 {
                    let step = i32::from(*data.get(pos)?);
                    pos += 1;
                    value += if flag & same != 0 { step } else { -step };
                } else if flag & same == 0 {
                    value += i32::from(i16_at(data, pos)?);
                    pos += 2;
                }
                Some(f64::from(value))
            })
            .collect::<Option<Vec<f64>>>()
    };
    let xs = coordinates(0x02, 0x10)?;
    let ys = coordinates(0x04, 0x20)?;
    let points = xs.into_iter().zip(ys).map(|(x, y)| Point { x, y });
    Some(Shape {
        points: points.collect(),
        on_curve: flags.iter().map(|flag| flag & 1 != 0).collect(),
        ends,
        ..Shape::default()
    })
}

/// Adds a contour of points that are either on the curve or control points.
/// Between two control points there is a point on the curve halfway.
fn add_contour(points: &[(Point, bool)], path: &mut Path) {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return;
    };
    let halfway = |a: Point, b: Point| Point {
        x: f64::midpoint(a.x, b.x),
        y: f64::midpoint(a.y, b.y),
    };
    let start = match (first.1, last.1) {
        (true, _) => first.0,
        (false, true) => last.0,
        (false, false) => halfway(first.0, last.0),
    };
    path.move_to(start);
    let mut control: Option<Point> = None;
    for &(p, on_curve) in points.iter().chain(std::iter::once(&(start, true))) {
        match (control, on_curve) {
            (None, true) => path.line_to(p),
            (None, false) => {}
            (Some(c), true) => path.quad_to(c, p),
            (Some(c), false) => path.quad_to(c, halfway(c, p)),
        }
        control = (!on_curve).then_some(p);
    }
}
