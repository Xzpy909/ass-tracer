//! Shapes made of lines and curves, and what can be done with them.

use std::f64::consts::FRAC_PI_2;

use crate::drawing::{DrawCommand, Point};

/// How far a flattened curve may be from the real one, in pixels.
const TOLERANCE: f64 = 0.05;

/// Coordinates beyond this are pulled back, so that sums stay harmless.
const LIMIT: f64 = 1e7;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Segment {
    Move(Point),
    Line(Point),
    Curve(Point, Point, Point),
}

/// A shape. Every contour is closed when it is filled.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Path {
    pub(crate) segments: Vec<Segment>,
}

/// A contour made of straight lines only.
pub(crate) type Polygon = Vec<Point>;

/// The smallest rectangle around something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bounds {
    pub(crate) min: Point,
    pub(crate) max: Point,
}

fn mix(a: Point, b: Point, t: f64) -> Point {
    Point {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
    }
}

impl Path {
    pub(crate) fn move_to(&mut self, p: Point) {
        self.segments.push(Segment::Move(p));
    }

    pub(crate) fn line_to(&mut self, p: Point) {
        self.segments.push(Segment::Line(p));
    }

    pub(crate) fn curve_to(&mut self, a: Point, b: Point, p: Point) {
        self.segments.push(Segment::Curve(a, b, p));
    }

    /// Adds a curve with one control point.
    pub(crate) fn quad_to(&mut self, from: Point, control: Point, p: Point) {
        self.curve_to(mix(from, control, 2.0 / 3.0), mix(p, control, 2.0 / 3.0), p);
    }

    pub(crate) fn rect(&mut self, min: Point, max: Point) {
        self.move_to(min);
        self.line_to(Point { x: max.x, y: min.y });
        self.line_to(max);
        self.line_to(Point { x: min.x, y: max.y });
    }

    /// Scales, then moves.
    pub(crate) fn placed(&self, scale: Point, offset: Point) -> Self {
        let map = |p: Point| Point {
            x: p.x * scale.x + offset.x,
            y: p.y * scale.y + offset.y,
        };
        let segments = self.segments.iter().map(|segment| match *segment {
            Segment::Move(p) => Segment::Move(map(p)),
            Segment::Line(p) => Segment::Line(map(p)),
            Segment::Curve(a, b, p) => Segment::Curve(map(a), map(b), map(p)),
        });
        Self {
            segments: segments.collect(),
        }
    }

    /// The rectangle around all points, control points included.
    pub(crate) fn bounds(&self) -> Option<Bounds> {
        let points = self.segments.iter().flat_map(|segment| match *segment {
            Segment::Move(p) | Segment::Line(p) => [p, p, p],
            Segment::Curve(a, b, p) => [a, b, p],
        });
        points.fold(None, |bounds, p| {
            let Bounds { min, max } = bounds.unwrap_or(Bounds { min: p, max: p });
            Some(Bounds {
                min: Point {
                    x: min.x.min(p.x),
                    y: min.y.min(p.y),
                },
                max: Point {
                    x: max.x.max(p.x),
                    y: max.y.max(p.y),
                },
            })
        })
    }

    /// Replaces the curves with lines. The path has to be in pixels.
    pub(crate) fn flatten(&self) -> Vec<Polygon> {
        let safe = |p: Point| {
            let fix = |v: f64| {
                if v.is_nan() {
                    0.0
                } else {
                    v.clamp(-LIMIT, LIMIT)
                }
            };
            Point {
                x: fix(p.x),
                y: fix(p.y),
            }
        };
        let mut polygons: Vec<Polygon> = Vec::new();
        for segment in &self.segments {
            match *segment {
                Segment::Move(p) => polygons.push(vec![safe(p)]),
                Segment::Line(p) => {
                    if let Some(polygon) = polygons.last_mut() {
                        polygon.push(safe(p));
                    }
                }
                Segment::Curve(b, c, d) => {
                    if let Some(polygon) = polygons.last_mut() {
                        let from = polygon[polygon.len() - 1];
                        flatten_curve([from, safe(b), safe(c), safe(d)], polygon);
                    }
                }
            }
        }
        for polygon in &mut polygons {
            polygon.dedup();
            while polygon.len() > 1 && polygon[0] == polygon[polygon.len() - 1] {
                polygon.pop();
            }
        }
        polygons.retain(|polygon| polygon.len() > 1);
        polygons
    }

    /// Makes a shape from drawing commands.
    pub(crate) fn from_drawing(commands: &[DrawCommand]) -> Self {
        let mut builder = DrawingBuilder::default();
        let mut spline: Vec<Point> = Vec::new();
        for command in commands {
            if !matches!(
                command,
                DrawCommand::ExtendSpline(_) | DrawCommand::CloseSpline
            ) {
                builder.spline(&std::mem::take(&mut spline));
            }
            match command {
                DrawCommand::Move(p) => {
                    builder.pen = *p;
                    builder.started = false;
                }
                DrawCommand::MoveOpen(p) => builder.pen = *p,
                DrawCommand::Line(p) => {
                    builder.start(builder.pen);
                    builder.path.line_to(*p);
                    builder.pen = *p;
                }
                DrawCommand::Bezier([a, b, p]) => {
                    builder.start(builder.pen);
                    builder.path.curve_to(*a, *b, *p);
                    builder.pen = *p;
                }
                DrawCommand::Spline(points) => {
                    spline.push(builder.pen);
                    spline.extend(points);
                }
                DrawCommand::ExtendSpline(p) => {
                    if !spline.is_empty() {
                        spline.push(*p);
                    }
                }
                DrawCommand::CloseSpline => {
                    if spline.len() > 3 {
                        spline.extend_from_within(..3);
                        builder.spline(&std::mem::take(&mut spline));
                    }
                }
            }
        }
        builder.spline(&spline);
        builder.path
    }
}

#[derive(Default)]
struct DrawingBuilder {
    path: Path,
    pen: Point,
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

    /// Adds a uniform cubic B-spline.
    fn spline(&mut self, points: &[Point]) {
        for w in points.windows(4) {
            let blend = |weights: [f64; 4]| {
                let sum = |get: fn(&Point) -> f64| {
                    w.iter().zip(weights).map(|(p, k)| get(p) * k).sum::<f64>() / 6.0
                };
                Point {
                    x: sum(|p| p.x),
                    y: sum(|p| p.y),
                }
            };
            self.start(blend([1.0, 4.0, 1.0, 0.0]));
            self.path.curve_to(
                blend([0.0, 4.0, 2.0, 0.0]),
                blend([0.0, 2.0, 4.0, 0.0]),
                blend([0.0, 1.0, 4.0, 1.0]),
            );
        }
        if let Some(last) = points.last() {
            self.pen = *last;
        }
    }
}

fn flatten_curve([a, b, c, d]: [Point; 4], out: &mut Polygon) {
    let bend =
        |p: Point, q: Point, r: Point| f64::hypot(p.x - 2.0 * q.x + r.x, p.y - 2.0 * q.y + r.y);
    let bend = bend(a, b, c).max(bend(b, c, d));
    let steps = (0.75 * bend / TOLERANCE).sqrt().ceil().clamp(1.0, 200.0);
    for i in 1..steps as u32 {
        let t = f64::from(i) / steps;
        let (ab, bc, cd) = (mix(a, b, t), mix(b, c, t), mix(c, d, t));
        out.push(mix(mix(ab, bc, t), mix(bc, cd, t), t));
    }
    out.push(d);
}

/// Covers everything within a distance of the contours, on both sides and with
/// round corners. Parts can overlap, but they never cancel each other out: the
/// result is what the nonzero winding rule gives, and it is always positive.
pub(crate) fn stroke(polygons: &[Polygon], width: Point) -> Vec<Polygon> {
    // Work in a space where the pen is a circle with radius 1.
    let pen = Point {
        x: width.x.clamp(1e-3, LIMIT),
        y: width.y.clamp(1e-3, LIMIT),
    };
    let largest = pen.x.max(pen.y);
    // Below this angle, a part of a circle looks like a line.
    let step = 2.0 * (1.0 - (TOLERANCE / largest).min(0.5)).acos().max(0.02);
    let back = |p: Point| Point {
        x: p.x * pen.x,
        y: p.y * pen.y,
    };
    let mut result = Vec::with_capacity(2 * polygons.len());
    for polygon in polygons {
        let points: Vec<Point> = polygon
            .iter()
            .map(|p| Point {
                x: p.x / pen.x,
                y: p.y / pen.y,
            })
            .collect();
        // The direction and length of the line that starts at each point.
        let lines: Vec<(f64, f64)> = (0..points.len())
            .map(|i| {
                let (a, b) = (points[i], points[(i + 1) % points.len()]);
                let (x, y) = (b.x - a.x, b.y - a.y);
                (y.atan2(x), x.hypot(y))
            })
            .collect();
        // One line around each side. A rectangle along every line and a wedge
        // at every corner would cover the same; these are their edges without
        // those that two of them share.
        let mut sides = [Polygon::new(), Polygon::new()];
        for (i, &corner) in points.iter().enumerate() {
            let (before, length_before) = lines[(i + points.len() - 1) % points.len()];
            let (after, length_after) = lines[i];
            let mut turn = after - before;
            if turn > std::f64::consts::PI {
                turn -= std::f64::consts::TAU;
            } else if turn < -std::f64::consts::PI {
                turn += std::f64::consts::TAU;
            }
            for (side, quarter) in sides.iter_mut().zip([-FRAC_PI_2, FRAC_PI_2]) {
                let at = |angle: f64| {
                    let (sin, cos) = (angle + quarter).sin_cos();
                    back(Point {
                        x: corner.x + cos,
                        y: corner.y + sin,
                    })
                };
                side.push(at(before));
                if turn * quarter < 0.0 {
                    // The outer side is round.
                    let count = (turn.abs() / step).ceil() as u32;
                    for k in 1..count {
                        side.push(at(before + turn * f64::from(k) / f64::from(count)));
                    }
                } else if turn.abs() >= length_before.min(length_after) {
                    // On the inner side, short lines would end up backwards.
                    side.push(back(corner));
                }
                side.push(at(after));
            }
        }
        let [right, mut left] = sides;
        left.reverse();
        result.push(right);
        result.push(left);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::parse_drawing;

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn area(polygon: &Polygon) -> f64 {
        let next = polygon.iter().cycle().skip(1);
        polygon
            .iter()
            .zip(next)
            .map(|(a, b)| (a.x * b.y - b.x * a.y) / 2.0)
            .sum()
    }

    #[test]
    fn curves_become_close_lines() {
        // Four curves that make a circle with radius 100.
        let k = 55.228_474_983;
        let circle = Path::from_drawing(&parse_drawing(&format!(
            "m 100 0 b 100 {k} {k} 100 0 100 b -{k} 100 -100 {k} -100 0 \
             b -100 -{k} -{k} -100 0 -100 b {k} -100 100 -{k} 100 0"
        )));
        let polygons = circle.flatten();
        assert_eq!(polygons.len(), 1);
        for point in &polygons[0] {
            assert!((point.x.hypot(point.y) - 100.0).abs() < 0.05);
        }
        assert!((area(&polygons[0]) - 31416.0).abs() < 40.0);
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
        fn winding(polygons: &[Polygon], p: Point) -> i32 {
            let mut count = 0;
            for polygon in polygons {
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
        fn distance(polygon: &Polygon, p: Point) -> f64 {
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
            let polygons = Path::from_drawing(&parse_drawing(shape)).flatten();
            let sides = stroke(&polygons, p(5.0, 5.0));
            for x in -20..80 {
                for y in -20..80 {
                    let point = p(f64::from(x) / 2.0 + 0.123, f64::from(y) / 2.0 + 0.077);
                    let distance = distance(&polygons[0], point);
                    let winding = winding(&sides, point);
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
        for polygon in path.flatten() {
            assert!(polygon.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
        }
    }
}
