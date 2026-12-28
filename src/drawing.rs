use crate::number::split_float;

/// A position in script or drawing units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// Distance from the left.
    pub x: f64,
    /// Distance from the top.
    pub y: f64,
}

impl Point {
    pub(crate) fn moved(self, by: Self) -> Self {
        Self {
            x: self.x + by.x,
            y: self.y + by.y,
        }
    }
}

/// One step of a vector drawing.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawCommand {
    /// `m`: close the current shape and start a new one here.
    Move(Point),
    /// `n`: start a new shape here without closing the current one.
    MoveOpen(Point),
    /// `l`: a straight line to this point.
    Line(Point),
    /// `b`: a cubic Bézier curve with two control points and an end point.
    Bezier([Point; 3]),
    /// `s`: a cubic B-spline through at least three control points.
    Spline(Vec<Point>),
    /// `p`: one more control point for the B-spline.
    ExtendSpline(Point),
    /// `c`: close the B-spline.
    CloseSpline,
}

/// Reads drawing commands such as `m 0 0 l 100 0 100 100`.
///
/// One command letter can be followed by any number of points. Unknown
/// characters and incomplete points or curves are skipped, and so is
/// everything before the first `m` or `n`.
pub fn parse_drawing(s: &str) -> Vec<DrawCommand> {
    let mut commands = Vec::new();
    let mut letter = None;
    let mut numbers = Vec::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if let Some((value, after)) = split_float(rest) {
            numbers.push(value);
            rest = after;
            continue;
        }
        if "mnlbspc".contains(c) {
            finish(letter, &mut numbers, &mut commands);
            letter = Some(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    finish(letter, &mut numbers, &mut commands);
    commands
}

/// Turns one command letter and its numbers into commands.
fn finish(letter: Option<char>, numbers: &mut Vec<f64>, out: &mut Vec<DrawCommand>) {
    let points: Vec<Point> = numbers
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| Point {
            x: pair[0],
            y: pair[1],
        })
        .collect();
    numbers.clear();
    match letter {
        Some('m') => out.extend(points.into_iter().map(DrawCommand::Move)),
        Some('n') => out.extend(points.into_iter().map(DrawCommand::MoveOpen)),
        // Everything else continues from a current point.
        _ if out.is_empty() => {}
        Some('l') => out.extend(points.into_iter().map(DrawCommand::Line)),
        Some('b') => out.extend(
            points
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| DrawCommand::Bezier([p[0], p[1], p[2]])),
        ),
        Some('s') if points.len() >= 3 => out.push(DrawCommand::Spline(points)),
        Some('p') => out.extend(points.into_iter().map(DrawCommand::ExtendSpline)),
        Some('c') => out.push(DrawCommand::CloseSpline),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::DrawCommand::*;
    use super::*;

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    #[test]
    fn all_commands() {
        assert_eq!(
            parse_drawing(
                "m 0 0 l 10 0 10 -5.5 b 1 1 2 2 3 3 n 5 5 s 1 0 2 0 3 0 4 0 p 6 6 c m 9 9"
            ),
            [
                Move(p(0.0, 0.0)),
                Line(p(10.0, 0.0)),
                Line(p(10.0, -5.5)),
                Bezier([p(1.0, 1.0), p(2.0, 2.0), p(3.0, 3.0)]),
                MoveOpen(p(5.0, 5.0)),
                Spline(vec![p(1.0, 0.0), p(2.0, 0.0), p(3.0, 0.0), p(4.0, 0.0)]),
                ExtendSpline(p(6.0, 6.0)),
                CloseSpline,
                Move(p(9.0, 9.0)),
            ]
        );
    }

    #[test]
    fn sloppy_input() {
        assert_eq!(
            parse_drawing("l 5 5 m0 0l1 1 2 b 1 1 2 2 é x s 1 1"),
            [Move(p(0.0, 0.0)), Line(p(1.0, 1.0))]
        );
        assert_eq!(parse_drawing(""), []);
    }
}
