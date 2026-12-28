//! Glyph shapes in the TrueType format.

use super::Font;
use super::reader::{i16_at, slice, u16_at, u32_at};
use super::variations::{self, EXTRA_POINTS};
use crate::drawing::Point;
use crate::path::Path;

/// Glyphs can be made of other glyphs. These limits stop hostile fonts.
const MAX_DEPTH: u32 = 8;
const MAX_PARTS: u32 = 256;
/// More points than this are not even possible in a glyph without parts.
const MAX_POINTS: usize = 1 << 16;

/// How much was done for a glyph so far.
#[derive(Default)]
struct Effort {
    parts: u32,
    points: usize,
    /// The same for what changes in variable fonts.
    changes: usize,
}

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
    pub(super) fn glyf_outline(&self, glyph: u16, effort: &mut usize) -> Option<(Path, f64)> {
        let mut done = Effort::default();
        let shape = self.glyf_shape(glyph, 0, &mut done);
        *effort += done.points + done.changes;
        let shape = shape?;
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

    fn glyf_shape(&self, glyph: u16, depth: u32, effort: &mut Effort) -> Option<Shape> {
        let data = self.glyph_data(glyph)?;
        // Whatever the points say, the glyph starts that far to the right.
        let left = self.left_space(glyph).map(f64::from);
        let x_min = i16_at(data, 2).map(f64::from);
        let start = x_min.zip(left).map_or(0.0, |(x_min, left)| x_min - left);
        let contours = i16_at(data, 0)?;
        if let Ok(contours) = usize::try_from(contours) {
            let mut shape = simple(data, contours)?;
            effort.points += shape.points.len();
            shape.start = start;
            let Shape { points, ends, .. } = &shape;
            if let Some(changes) = self.point_changes(glyph, points, ends, effort) {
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
        if let Some(changes) = self.point_changes(glyph, &places, &[], effort) {
            for (part, change) in parts.iter_mut().zip(&changes) {
                part.placement.offset.x += change.x;
                part.placement.offset.y += change.y;
            }
            whole.change_width(&changes);
        }
        for part in parts {
            effort.parts += 1;
            if depth >= MAX_DEPTH || effort.parts > MAX_PARTS || effort.points > MAX_POINTS {
                break;
            }
            let Some(shape) = self.glyf_shape(part.glyph, depth + 1, effort) else {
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
    fn point_changes(
        &self,
        glyph: u16,
        points: &[Point],
        ends: &[usize],
        effort: &mut Effort,
    ) -> Option<Vec<Point>> {
        if self.place.is_empty() {
            return None;
        }
        let gvar = self.table(b"gvar")?;
        let mut points = points.to_vec();
        points.extend([Point::default(); EXTRA_POINTS]);
        let changes = &mut effort.changes;
        variations::point_changes(gvar, glyph, &self.place, &points, ends, changes)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::sample::{Sample, words};
    use crate::path::Segment;

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    /// A font with these glyphs, which all start as far to the left as their
    /// points say. The first one has the number zero.
    fn font(glyphs: &[Vec<u8>]) -> Font {
        let (mut glyf, mut loca, mut hmtx) = (Vec::new(), words(&[0]), Vec::new());
        for glyph in glyphs {
            glyf.extend(glyph);
            glyf.resize(glyf.len().next_multiple_of(2), 0);
            loca.extend(words(&[glyf.len() as i32 / 2]));
            hmtx.extend([&words(&[1000])[..], &glyph[2..4]].concat());
        }
        let chars = &"abcdefgh"[1..glyphs.len()];
        let sample = Sample::new(chars).with(b"glyf", glyf);
        sample.with(b"loca", loca).with(b"hmtx", hmtx).font()
    }

    fn outline(font: &Font, glyph: u16) -> Vec<Segment> {
        font.glyf_outline(glyph, &mut 0).unwrap().0.segments
    }

    /// A triangle from 100 to 200 on both axes.
    fn triangle() -> Vec<u8> {
        let mut glyph = words(&[1, 100, 100, 200, 200, 2, 0]);
        // Steps to the right are bytes, and so is the first one up. The last
        // one is not.
        glyph.extend([0x37, 0x33, 0x11, 100, 100, 100]);
        glyph.extend(words(&[100]));
        glyph
    }

    #[test]
    fn points_have_steps_of_different_sizes() {
        let font = font(&[triangle()]);
        let [a, b, c] = [p(100.0, 100.0), p(200.0, 100.0), p(200.0, 200.0)];
        let outline = outline(&font, 0);
        assert_eq!(outline[0], Segment::Move(a));
        assert_eq!(outline[1..], [a, b, c, a].map(Segment::Line));
        assert!(font.glyf_outline(1, &mut 0).is_none());
    }

    #[test]
    fn curves_between_control_points() {
        // All four corners are control points, with one flag for all. The
        // curve goes through the middle of the edges.
        let mut circle = words(&[1, 0, 0, 200, 200, 3, 0]);
        circle.extend([0x08, 3]);
        circle.extend(words(&[0, 200, 0, -200, 0, 0, 200, 0]));
        let curve = |a, b| Segment::Quad(a, b);
        let font = font(&[circle]);
        let expected = [
            Segment::Move(p(0.0, 100.0)),
            curve(p(0.0, 0.0), p(100.0, 0.0)),
            curve(p(200.0, 0.0), p(200.0, 100.0)),
            curve(p(200.0, 200.0), p(100.0, 200.0)),
            curve(p(0.0, 200.0), p(0.0, 100.0)),
        ];
        assert_eq!(outline(&font, 0), expected);
    }

    #[test]
    fn glyphs_made_of_others() {
        const HALF: i32 = 0x2000;
        let whole = |parts: &[i32]| [words(&[-1, 100, 0, 0, 0]), words(parts)].concat();
        let [more, words_too] = [HAS_MORE, WORDS].map(i32::from);
        let [is_offset, scale, matrix] = [IS_OFFSET, HAS_SCALE, HAS_MATRIX].map(i32::from);
        let scaled = i32::from(SCALES_OFFSET);
        let font = font(&[
            triangle(),
            // As it is, and then half as large and moved.
            whole(&[
                more | words_too | is_offset,
                0,
                0,
                0,
                words_too | is_offset | scale,
                0,
                300,
                -10,
                HALF,
            ]),
            // The offset can be made smaller too.
            whole(&[words_too | is_offset | scale | scaled, 0, 300, -10, HALF]),
            // The first point of the second one is on the last of the first.
            whole(&[more | is_offset, 0, 0, 0, 0, 0x0200]),
            // Turned by 90 degrees.
            whole(&[
                words_too | is_offset | matrix,
                0,
                0,
                0,
                0,
                0x4000,
                -0x4000,
                0,
            ]),
            // Itself.
            whole(&[is_offset, 5, 0]),
        ]);
        let starts = |glyph: u16| -> Vec<Point> {
            let segments = outline(&font, glyph).into_iter();
            let start = |segment| match segment {
                Segment::Move(p) => Some(p),
                _ => None,
            };
            segments.filter_map(start).collect()
        };
        assert_eq!(starts(1), [p(100.0, 100.0), p(350.0, 40.0)]);
        assert_eq!(starts(2), [p(200.0, 45.0)]);
        assert_eq!(starts(3), [p(100.0, 100.0), p(200.0, 200.0)]);
        assert_eq!(starts(4), [p(-100.0, 100.0)]);
        assert_eq!(starts(5), []);
    }

    #[test]
    fn the_space_on_the_left_counts() {
        let sample = Sample::new("a").with(b"hmtx", words(&[1000, 0, 1000, 150]));
        let start = Segment::Move(p(150.0, 0.0));
        assert_eq!(outline(&sample.font(), 1)[0], start);
    }

    #[test]
    fn broken_glyphs() {
        // The second contour would end before the first one.
        let with_two = |last: i32| {
            let mut glyph = triangle();
            glyph.splice(12..12, words(&[last]));
            simple(&glyph, 2)
        };
        assert!(with_two(1).is_none());
        // An empty one does no harm.
        assert_eq!(with_two(2).unwrap().ends, [2, 2]);
        assert!(simple(&triangle()[..18], 1).is_none());
    }
}
