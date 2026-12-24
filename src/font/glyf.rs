//! Glyph shapes in the TrueType format.

use super::Font;
use super::reader::{i16_at, slice, u16_at, u32_at};
use crate::drawing::Point;
use crate::path::{Path, Segment};

/// Glyphs can be made of other glyphs. These limits stop hostile fonts.
const MAX_DEPTH: u32 = 8;
const MAX_PARTS: u32 = 256;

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

impl Font {
    pub(super) fn glyf_outline(&self, glyph: u16) -> Option<Path> {
        self.glyf_part(glyph, 0, &mut 0)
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

    fn glyf_part(&self, glyph: u16, depth: u32, parts: &mut u32) -> Option<Path> {
        let data = self.glyph_data(glyph)?;
        let contours = i16_at(data, 0)?;
        if let Ok(contours) = usize::try_from(contours) {
            return simple(data, contours);
        }
        let mut path = Path::default();
        let mut pos = 10;
        loop {
            *parts += 1;
            if depth >= MAX_DEPTH || *parts > MAX_PARTS {
                return Some(path);
            }
            let flags = u16_at(data, pos)?;
            let part = u16_at(data, pos + 2)?;
            pos += 4;
            let mut offset = Point::default();
            // Without this flag the offsets are point numbers, which hardly
            // any font uses.
            let is_offset = flags & 0x0002 != 0;
            let (x, y) = if flags & 0x0001 != 0 {
                pos += 4;
                (i16_at(data, pos - 4)?, i16_at(data, pos - 2)?)
            } else {
                pos += 2;
                let bytes = slice(data, pos - 2, 2)?;
                (
                    i16::from(bytes[0].cast_signed()),
                    i16::from(bytes[1].cast_signed()),
                )
            };
            if is_offset {
                offset = Point {
                    x: f64::from(x),
                    y: f64::from(y),
                };
            }
            let mut fraction = || {
                pos += 2;
                i16_at(data, pos - 2).map(|v| f64::from(v) / 16384.0)
            };
            let mut place = Placement {
                xx: 1.0,
                yx: 0.0,
                xy: 0.0,
                yy: 1.0,
                offset,
            };
            if flags & 0x0008 != 0 {
                place.xx = fraction()?;
                place.yy = place.xx;
            } else if flags & 0x0040 != 0 {
                place.xx = fraction()?;
                place.yy = fraction()?;
            } else if flags & 0x0080 != 0 {
                place.xx = fraction()?;
                place.yx = fraction()?;
                place.xy = fraction()?;
                place.yy = fraction()?;
            }
            if let Some(part) = self.glyf_part(part, depth + 1, parts) {
                let map = |p| place.apply(p);
                path.segments
                    .extend(part.segments.iter().map(|segment| match *segment {
                        Segment::Move(p) => Segment::Move(map(p)),
                        Segment::Line(p) => Segment::Line(map(p)),
                        Segment::Curve(a, b, p) => Segment::Curve(map(a), map(b), map(p)),
                    }));
            }
            if flags & 0x0020 == 0 {
                return Some(path);
            }
        }
    }
}

fn simple(data: &[u8], contours: usize) -> Option<Path> {
    let mut path = Path::default();
    if contours == 0 {
        return Some(path);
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
    let points: Vec<(Point, bool)> = xs
        .into_iter()
        .zip(ys)
        .zip(&flags)
        .map(|((x, y), flag)| (Point { x, y }, flag & 1 != 0))
        .collect();
    let mut start = 0;
    for end in ends {
        if let Some(contour) = points.get(start..=end) {
            add_contour(contour, &mut path);
        }
        start = end + 1;
    }
    Some(path)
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
    let mut pen = start;
    let mut control: Option<Point> = None;
    for &(p, on_curve) in points.iter().chain(std::iter::once(&(start, true))) {
        let to = match (control, on_curve) {
            (None, true) => {
                path.line_to(p);
                pen = p;
                continue;
            }
            (None, false) => {
                control = Some(p);
                continue;
            }
            (Some(_), true) => p,
            (Some(c), false) => halfway(c, p),
        };
        if let Some(c) = control {
            path.quad_to(pen, c, to);
        }
        pen = to;
        control = (!on_curve).then_some(p);
    }
}
