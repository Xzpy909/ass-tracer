//! Shapes made of lines and curves, and what can be done with them.

use crate::drawing::{DrawCommand, Point};

/// How far a flattened curve may be from the real one, in pixels.
pub(crate) const TOLERANCE: f64 = 0.05;

/// Coordinates beyond this are pulled back, so that sums stay harmless.
const LIMIT: f64 = 1e7;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Segment {
    Move(Point),
    Line(Point),
    /// A curve with one control point.
    Quad(Point, Point),
    /// A curve with two.
    Curve(Point, Point, Point),
}

impl Segment {
    pub(crate) fn map(self, map: impl Fn(Point) -> Point) -> Self {
        match self {
            Self::Move(p) => Self::Move(map(p)),
            Self::Line(p) => Self::Line(map(p)),
            Self::Quad(a, p) => Self::Quad(map(a), map(p)),
            Self::Curve(a, b, p) => Self::Curve(map(a), map(b), map(p)),
        }
    }
}

/// A shape. Every contour is closed when it is filled.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Path {
    pub(crate) segments: Vec<Segment>,
}

/// The smallest rectangle around something.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Bounds {
    pub(crate) min: Point,
    pub(crate) max: Point,
}

impl Bounds {
    /// Makes the rectangle around some points.
    pub(crate) fn around(points: impl IntoIterator<Item = Point>) -> Option<Self> {
        let mut points = points.into_iter();
        let first = points.next()?;
        let mut bounds = Self {
            min: first,
            max: first,
        };
        for p in points {
            bounds.min.x = bounds.min.x.min(p.x);
            bounds.min.y = bounds.min.y.min(p.y);
            bounds.max.x = bounds.max.x.max(p.x);
            bounds.max.y = bounds.max.y.max(p.y);
        }
        Some(bounds)
    }

    pub(crate) fn moved(self, by: Point) -> Self {
        Self {
            min: self.min.moved(by),
            max: self.max.moved(by),
        }
    }

    /// The largest of all coordinates.
    pub(crate) fn reach(&self) -> f64 {
        let ends = [self.min.x, self.min.y, self.max.x, self.max.y];
        ends.into_iter().fold(0.0, |most, v| most.max(v.abs()))
    }
}

fn mix(a: Point, b: Point, t: f64) -> Point {
    Point {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
    }
}

impl Path {
    /// How far it goes in each direction, forth and back. Curves are taken to
    /// go through all of their points.
    pub(crate) fn length(&self) -> Point {
        let (mut length, mut last) = (Point::default(), Point::default());
        for segment in &self.segments {
            let (is_drawn, points): (bool, &[Point]) = match segment {
                Segment::Move(p) => (false, &[*p]),
                Segment::Line(p) => (true, &[*p]),
                Segment::Quad(a, p) => (true, &[*a, *p]),
                Segment::Curve(a, b, p) => (true, &[*a, *b, *p]),
            };
            for p in points {
                if is_drawn {
                    length.x += (p.x - last.x).abs();
                    length.y += (p.y - last.y).abs();
                }
                last = *p;
            }
        }
        length
    }

    pub(crate) fn move_to(&mut self, p: Point) {
        self.segments.push(Segment::Move(p));
    }

    pub(crate) fn line_to(&mut self, p: Point) {
        self.segments.push(Segment::Line(p));
    }

    pub(crate) fn quad_to(&mut self, control: Point, p: Point) {
        self.segments.push(Segment::Quad(control, p));
    }

    pub(crate) fn curve_to(&mut self, a: Point, b: Point, p: Point) {
        self.segments.push(Segment::Curve(a, b, p));
    }

    /// Scales, then moves.
    pub(crate) fn placed(&self, scale: Point, offset: Point) -> Self {
        let map = |p: Point| Point {
            x: p.x * scale.x + offset.x,
            y: p.y * scale.y + offset.y,
        };
        Self {
            segments: self.segments.iter().map(|part| part.map(map)).collect(),
        }
    }

    /// The rectangle around all points, control points included.
    pub(crate) fn bounds(&self) -> Option<Bounds> {
        Bounds::around(self.segments.iter().flat_map(|segment| match *segment {
            Segment::Move(p) | Segment::Line(p) => [p, p, p],
            Segment::Quad(a, p) => [a, p, p],
            Segment::Curve(a, b, p) => [a, b, p],
        }))
    }

    /// Replaces the curves with lines, and adds the contours to others. The
    /// function has to bring every point to where one unit is one pixel.
    pub(crate) fn flatten(&self, out: &mut Polygons, map: impl Fn(Point) -> Point) {
        let map = |p: Point| {
            let fix = |v: f64| {
                if v.is_nan() {
                    0.0
                } else {
                    v.clamp(-LIMIT, LIMIT)
                }
            };
            let p = map(p);
            Point {
                x: fix(p.x),
                y: fix(p.y),
            }
        };
        let mut pen = Point::default();
        for segment in &self.segments {
            match *segment {
                Segment::Move(p) => {
                    out.close();
                    pen = map(p);
                    out.points.push(pen);
                }
                Segment::Line(p) => {
                    pen = map(p);
                    out.points.push(pen);
                }
                Segment::Quad(b, c) => {
                    let (a, b, c) = (pen, map(b), map(c));
                    let steps = steps(bend(a, b, c) / 4.0);
                    for i in 1..steps {
                        let t = f64::from(i) / f64::from(steps);
                        out.points.push(mix(mix(a, b, t), mix(b, c, t), t));
                    }
                    out.points.push(c);
                    pen = c;
                }
                Segment::Curve(b, c, d) => {
                    let (a, b, c, d) = (pen, map(b), map(c), map(d));
                    let steps = steps(bend(a, b, c).max(bend(b, c, d)) * 0.75);
                    for i in 1..steps {
                        let t = f64::from(i) / f64::from(steps);
                        let (ab, bc, cd) = (mix(a, b, t), mix(b, c, t), mix(c, d, t));
                        out.points.push(mix(mix(ab, bc, t), mix(bc, cd, t), t));
                    }
                    out.points.push(d);
                    pen = d;
                }
            }
        }
        out.close();
    }

    /// Makes a shape from drawing commands.
    pub(crate) fn from_drawing(commands: &[DrawCommand]) -> Self {
        let mut builder = DrawingBuilder::default();
        let mut closing = None;
        for command in commands {
            match command {
                DrawCommand::Move(_) => builder.started = false,
                DrawCommand::MoveOpen(_) => {}
                DrawCommand::Line(p) => {
                    builder.start(builder.last[3]);
                    builder.path.line_to(*p);
                }
                DrawCommand::Bezier([a, b, p]) => {
                    builder.start(builder.last[3]);
                    builder.path.curve_to(*a, *b, *p);
                }
                DrawCommand::Spline(points) => {
                    closing = Some([builder.last[3], points[0], points[1]]);
                    points[..2].iter().for_each(|p| builder.remember(*p));
                    builder.spline(points[2]);
                    continue;
                }
                DrawCommand::ExtendSpline(p) => {
                    builder.spline(*p);
                    continue;
                }
                DrawCommand::CloseSpline => {
                    let points = closing.take().into_iter().flatten();
                    points.for_each(|p| builder.spline(p));
                    continue;
                }
            }
            for p in command.points() {
                builder.remember(*p);
            }
        }
        builder.path
    }
}

#[derive(Default)]
struct DrawingBuilder {
    path: Path,
    /// The last points of the drawing. The pen is where the last one is.
    last: [Point; 4],
    /// Whether the current contour already has a point.
    started: bool,
}

impl DrawingBuilder {
    fn start(&mut self, p: Point) {
        if !self.started {
            self.path.move_to(p);
            self.started = true;
        }
    }

    fn remember(&mut self, p: Point) {
        self.last.rotate_left(1);
        self.last[3] = p;
    }

    /// Adds a part of a uniform cubic B-spline. Its control points are the
    /// last ones and this one.
    fn spline(&mut self, p: Point) {
        self.remember(p);
        let blend = |weights: [f64; 4]| {
            let sum = |get: fn(&Point) -> f64| {
                let parts = self.last.iter().zip(weights);
                parts.map(|(p, k)| get(p) * k).sum::<f64>() / 6.0
            };
            Point {
                x: sum(|p| p.x),
                y: sum(|p| p.y),
            }
        };
        let start = blend([1.0, 4.0, 1.0, 0.0]);
        let first = blend([0.0, 4.0, 2.0, 0.0]);
        let second = blend([0.0, 2.0, 4.0, 0.0]);
        let end = blend([0.0, 1.0, 4.0, 1.0]);
        self.start(start);
        self.path.curve_to(first, second, end);
    }
}

/// How far a curve is from being evenly travelled along a line.
fn bend(a: Point, b: Point, c: Point) -> f64 {
    let (x, y) = (a.x - 2.0 * b.x + c.x, a.y - 2.0 * b.y + c.y);
    (x * x + y * y).sqrt()
}

/// The number of lines that a curve becomes, if a single one would be off by
/// this distance.
fn steps(error: f64) -> u32 {
    (error / TOLERANCE).sqrt().clamp(0.0, 200.0) as u32 + 1
}

/// Contours made of straight lines only.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Polygons {
    points: Vec<Point>,
    /// Where each contour ends.
    ends: Vec<usize>,
}

impl Polygons {
    pub(crate) fn clear(&mut self) {
        self.points.clear();
        self.ends.clear();
    }

    pub(crate) fn len(&self) -> usize {
        self.ends.len()
    }

    /// The number of lines in all contours.
    pub(crate) fn lines(&self) -> usize {
        self.points.len()
    }

    /// Adds contours after moving their points.
    pub(crate) fn extend(&mut self, other: &Self, map: impl Fn(Point) -> Point) {
        let start = self.points.len();
        self.points.extend(other.points.iter().copied().map(map));
        self.ends.extend(other.ends.iter().map(|end| start + end));
    }

    /// The contours, each with at least two points.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &[Point]> {
        let starts = std::iter::once(0).chain(self.ends.iter().copied());
        let ranges = starts.zip(&self.ends);
        ranges.map(|(start, end)| &self.points[start..*end])
    }

    pub(crate) fn bounds(&self) -> Option<Bounds> {
        Bounds::around(self.points.iter().copied())
    }

    pub(crate) fn rect(&mut self, min: Point, max: Point) {
        self.points.extend([
            min,
            Point { x: max.x, y: min.y },
            max,
            Point { x: min.x, y: max.y },
        ]);
        self.close();
    }

    /// Ends the contour whose points were added last. Points that follow an
    /// equal one are taken out, and so are contours with a single point.
    fn close(&mut self) {
        let start = self.ends.last().copied().unwrap_or(0);
        let mut end = start;
        for i in start..self.points.len() {
            let p = self.points[i];
            if end == start || self.points[end - 1] != p {
                self.points[end] = p;
                end += 1;
            }
        }
        while end > start + 1 && self.points[end - 1] == self.points[start] {
            end -= 1;
        }
        if end > start + 1 {
            self.points.truncate(end);
            self.ends.push(end);
        } else {
            self.points.truncate(start);
        }
    }
}

/// Moves contours to one of their sides.
///
/// If `left` is set, that is the side on the left of someone who walks along
/// the contour on a screen, where y goes downwards. A point ends up inside of
/// the result as often as it was inside of the contours, and once more for
/// each line and each corner that it is close to on that side. So nothing
/// that is close can cancel out, and the result has no holes there.
pub(crate) fn offset(polygons: &Polygons, width: Point, left: bool, out: &mut Polygons) {
    // Work in a space where the pen is a circle with radius 1.
    let pen = Point {
        x: width.x.clamp(1e-3, LIMIT),
        y: width.y.clamp(1e-3, LIMIT),
    };
    let largest = pen.x.max(pen.y);
    // Below this angle, a part of a circle looks like a line.
    let step = 2.0 * (1.0 - (TOLERANCE / largest).min(0.5)).acos().max(0.02);
    let side = Side {
        pen,
        sign: if left { 1.0 } else { -1.0 },
        step,
        turn: step.sin_cos(),
        // Corners this blunt do not have to be round.
        blunt: 1.0 - (4.0 * TOLERANCE / largest).min(0.5),
    };
    for polygon in polygons.iter() {
        let last = polygon[polygon.len() - 1];
        let mut before = Line::new(polygon[polygon.len() - 2], last, pen);
        let mut corner = last;
        for &next in polygon {
            let after = Line::new(corner, next, pen);
            side.corner(corner, before, after, &mut out.points);
            corner = next;
            before = after;
        }
        out.ends.push(out.points.len());
    }
}

/// How to go along a side.
struct Side {
    pen: Point,
    /// 1 on the left and -1 on the right.
    sign: f64,
    /// The angle between two points of a round corner, and its sine and
    /// cosine.
    step: f64,
    turn: (f64, f64),
    /// The cosine of the largest angle that does not need a round corner.
    blunt: f64,
}

impl Side {
    fn corner(&self, at: Point, before: Line, after: Line, out: &mut Vec<Point>) {
        // Points at a distance from the corner.
        let place = |x: f64, y: f64| Point {
            x: at.x + x * self.pen.x,
            y: at.y + y * self.pen.y,
        };
        let sign = self.sign;
        let (mut x, mut y) = (before.y * sign, -before.x * sign);
        let (end_x, end_y) = (after.y * sign, -after.x * sign);
        // Above zero if the contour turns away from this side.
        let cross = (before.x * after.y - before.y * after.x) * sign;
        let dot = (before.x * after.x + before.y * after.y).clamp(-1.0, 1.0);
        // Where the sides of the two lines meet.
        let meet = 1.0 / (1.0 + dot);
        let is_short = |cross: f64| -cross * meet * 2.0 > before.length.min(after.length);
        if dot > self.blunt && !is_short(cross) || cross < 0.0 && !is_short(cross) {
            out.push(place((x + end_x) * meet, (y + end_y) * meet));
        } else if cross < 0.0 {
            // Between short lines that would end up backwards.
            out.extend([place(x, y), at, place(end_x, end_y)]);
        } else {
            out.push(place(x, y));
            let (sin, cos) = (self.turn.0 * sign, self.turn.1);
            let count = (dot.acos() / self.step).ceil() as u32;
            for _ in 1..count {
                (x, y) = (x * cos - y * sin, y * cos + x * sin);
                out.push(place(x, y));
            }
            out.push(place(end_x, end_y));
        }
    }
}

/// The direction and length of a line, measured with the pen.
#[derive(Clone, Copy)]
struct Line {
    x: f64,
    y: f64,
    length: f64,
}

impl Line {
    fn new(from: Point, to: Point, pen: Point) -> Self {
        let (x, y) = ((to.x - from.x) / pen.x, (to.y - from.y) / pen.y);
        let length = (x * x + y * y).sqrt();
        Self {
            x: x / length,
            y: y / length,
            length,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::parse_drawing;

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn area(polygon: &[Point]) -> f64 {
        let next = polygon.iter().cycle().skip(1);
        polygon
            .iter()
            .zip(next)
            .map(|(a, b)| (a.x * b.y - b.x * a.y) / 2.0)
            .sum()
    }

    fn flat(path: &Path) -> Polygons {
        let mut polygons = Polygons::default();
        path.flatten(&mut polygons, |p| p);
        polygons
    }

    #[test]
    fn curves_become_close_lines() {
        // Four curves that make a circle with radius 100.
        let k = 55.228_474_983;
        let circle = Path::from_drawing(&parse_drawing(&format!(
            "m 100 0 b 100 {k} {k} 100 0 100 b -{k} 100 -100 {k} -100 0 \
             b -100 -{k} -{k} -100 0 -100 b {k} -100 100 -{k} 100 0"
        )));
        let polygons = flat(&circle);
        assert_eq!(polygons.len(), 1);
        let circle = polygons.iter().next().unwrap();
        for point in circle {
            assert!((point.x.hypot(point.y) - 100.0).abs() < 0.05);
        }
        assert!((area(circle) - 31416.0).abs() < 40.0);
        // With one control point each, it is a little less round.
        let mut path = Path::default();
        path.move_to(p(0.0, 0.0));
        path.quad_to(p(10.0, 20.0), p(20.0, 0.0));
        let points = flat(&path);
        let points = points.iter().next().unwrap();
        assert!(points.len() > 5);
        for p in points {
            assert!((p.y - p.x * (20.0 - p.x) / 10.0).abs() < 1e-9);
        }
    }

    #[test]
    fn splines() {
        // A closed B-spline around a square stays inside it.
        let path = Path::from_drawing(&parse_drawing("m 0 0 s 90 0 90 90 0 90 c"));
        assert_eq!(path.segments.len(), 5);
        let bounds = path.bounds().unwrap();
        assert!(bounds.min.x >= 0.0 && bounds.max.x <= 90.0);
        assert_eq!(path.segments[0], Segment::Move(p(75.0, 15.0)));
        assert!(matches!(path.segments[4], Segment::Curve(_, _, end) if end == p(75.0, 15.0)));
    }

    #[test]
    fn strokes_cover_what_is_near_the_line() {
        // How often the sides go around a point.
        fn winding(polygons: &Polygons, p: Point) -> i32 {
            let mut count = 0;
            for polygon in polygons.iter() {
                for (i, a) in polygon.iter().enumerate() {
                    let b = polygon[(i + 1) % polygon.len()];
                    if (a.y <= p.y) != (b.y <= p.y) {
                        let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
                        if x > p.x {
                            count += if b.y > a.y { 1 } else { -1 };
                        }
                    }
                }
            }
            count
        }
        fn distance(polygon: &[Point], p: Point) -> f64 {
            let next = polygon.iter().cycle().skip(1);
            let each = polygon.iter().zip(next).map(|(a, b)| {
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                let t = ((p.x - a.x) * dx + (p.y - a.y) * dy) / (dx * dx + dy * dy);
                let near = mix(*a, *b, t.clamp(0.0, 1.0));
                (p.x - near.x).hypot(p.y - near.y)
            });
            each.fold(f64::INFINITY, f64::min)
        }
        for shape in [
            "m 0 0 l 30 0 30 30 0 30",
            "m 0 0 l 0 30 30 30 30 0 9 15",
            "m 0 0 l 30 1 0 2",
            "m 0 0 l 25 9",
            "m 0 0 b 30 0 30 30 0 30 b 8 20 8 10 0 0",
            "m 9 9 b 11 9 11 12 9 12 b 7 12 7 9 9 9",
        ] {
            let polygons = flat(&Path::from_drawing(&parse_drawing(shape)));
            let mut sides = [Polygons::default(), Polygons::default()];
            offset(&polygons, p(5.0, 5.0), true, &mut sides[0]);
            offset(&polygons, p(5.0, 5.0), false, &mut sides[1]);
            for x in -20..80 {
                for y in -20..80 {
                    let point = p(f64::from(x) / 2.0 + 0.123, f64::from(y) / 2.0 + 0.077);
                    let distance = distance(polygons.iter().next().unwrap(), point);
                    let own = winding(&polygons, point);
                    let [left, right] = [0, 1].map(|i| winding(&sides[i], point) - own);
                    // Each side adds something, but never takes it away.
                    assert!(left >= 0 && right <= 0, "{shape}: {point:?}");
                    let winding = left - right;
                    if distance < 4.9 {
                        assert!(winding > 0, "{shape}: {point:?} is missing");
                    } else if distance > 5.1 {
                        assert_eq!(winding, 0, "{shape}: {point:?} is too much");
                    }
                }
            }
        }
    }

    #[test]
    fn wild_numbers() {
        let mut path = Path::default();
        path.move_to(p(f64::NAN, f64::INFINITY));
        path.curve_to(p(1e300, 0.0), p(-1e300, 0.0), p(5.0, 5.0));
        let polygons = flat(&path);
        assert!(polygons.len() > 0);
        for polygon in polygons.iter() {
            assert!(polygon.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
        }
        // Points on top of each other have no direction.
        let mut path = Path::default();
        path.move_to(p(1.0, 1.0));
        path.line_to(p(1.0, 1.0));
        path.line_to(p(2.0, 1.0));
        path.line_to(p(1.0, 1.0));
        let mut side = Polygons::default();
        offset(&flat(&path), p(3.0, 1e-9), true, &mut side);
        assert!(
            side.iter()
                .flatten()
                .all(|p| p.x.is_finite() && p.y.is_finite())
        );
    }
}
