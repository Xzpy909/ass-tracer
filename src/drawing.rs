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
    /// `s`: a cubic B-spline. Its first control point is the point before it.
    Spline([Point; 3]),
    /// `p`: one more control point for the B-spline, or for a new one that
    /// starts with the three points before.
    ExtendSpline(Point),
    /// `c`: close the last B-spline.
    CloseSpline,
}

impl DrawCommand {
    /// The points as they are written.
    pub(crate) fn points(&self) -> &[Point] {
        match self {
            Self::Move(p) | Self::MoveOpen(p) | Self::Line(p) | Self::ExtendSpline(p) => {
                std::slice::from_ref(p)
            }
            Self::Bezier(points) | Self::Spline(points) => points,
            Self::CloseSpline => &[],
        }
    }
}

/// Reads drawing commands such as `m 0 0 l 100 0 100 100`.
///
/// One command letter can be followed by any number of points. What comes
/// after something else than a number is left out up to the next command, and
/// so is everything before the first `m`. A drawing that starts with `n` is
/// empty.
pub fn parse_drawing(s: &str) -> Vec<DrawCommand> {
    let mut commands = Vec::new();
    let mut rest = s;
    let mut has_move = false;
    // How many points there are, and whether there is a spline to close.
    let mut count = 0;
    let mut has_spline = false;
    while let Some(letter) = rest.chars().next() {
        rest = &rest[letter.len_utf8()..];
        if !"mnlbspc".contains(letter) {
            continue;
        }
        let points = read_points(&mut rest);
        let is_first = commands.is_empty();
        let before = commands.len();
        match letter {
            'm' => {
                has_move = true;
                commands.extend(points.into_iter().map(DrawCommand::Move));
            }
            'n' if is_first && !has_move && !points.is_empty() => return commands,
            'n' => commands.extend(points.into_iter().map(DrawCommand::MoveOpen)),
            // Everything else continues from a current point.
            _ if is_first => {}
            'l' => commands.extend(points.into_iter().map(DrawCommand::Line)),
            'b' => commands.extend(points.as_chunks().0.iter().map(|p| DrawCommand::Bezier(*p))),
            's' => {
                let start = points.first_chunk();
                has_spline = start.is_some();
                if let Some(start) = start {
                    commands.push(DrawCommand::Spline(*start));
                    commands.extend(points[3..].iter().map(|p| DrawCommand::ExtendSpline(*p)));
                }
            }
            'p' if count >= 3 => {
                commands.extend(points.into_iter().map(DrawCommand::ExtendSpline));
            }
            'c' if std::mem::take(&mut has_spline) => commands.push(DrawCommand::CloseSpline),
            _ => {}
        }
        let new = commands[before..].iter().map(|command| command.points());
        count += new.map(<[Point]>::len).sum::<usize>();
    }
    commands
}

/// Reads as many points as there are. Half of one is skipped.
fn read_points(s: &mut &str) -> Vec<Point> {
    let mut number = || {
        let (value, rest) = split_float(s.trim_start())?;
        *s = rest;
        Some(value)
    };
    std::iter::from_fn(|| {
        Some(Point {
            x: number()?,
            y: number()?,
        })
    })
    .collect()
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
                Spline([p(1.0, 0.0), p(2.0, 0.0), p(3.0, 0.0)]),
                ExtendSpline(p(4.0, 0.0)),
                ExtendSpline(p(6.0, 6.0)),
                CloseSpline,
                Move(p(9.0, 9.0)),
            ]
        );
    }

    #[test]
    fn sloppy_input() {
        let start = [Move(p(0.0, 0.0)), Line(p(1.0, 1.0))];
        for s in [
            "l 5 5 m0 0l1 1 2 b 1 1 2 2 é x s 1 1",
            "p 1 1 m m 0 0 p 2 2 l 1 1, 3 3 5 5",
            "c m 0 0 c l 1 1 c x 2 2",
        ] {
            assert_eq!(parse_drawing(s), start, "{s}");
        }
        for s in ["", "l 1 1", "n 0 0 m 0 0 l 1 1", "m 0,0 l 1,1"] {
            assert_eq!(parse_drawing(s), [], "{s}");
        }
        assert_eq!(parse_drawing("m n 0-.5"), [MoveOpen(p(0.0, -0.5))]);
    }

    #[test]
    fn splines_go_on_from_any_points() {
        let lines = [Move(p(0.0, 0.0)), Line(p(1.0, 1.0)), Line(p(2.0, 2.0))];
        let commands = parse_drawing("m 0 0 l 1 1 2 2 p 3 3");
        assert_eq!(commands[..3], lines);
        assert_eq!(commands[3..], [ExtendSpline(p(3.0, 3.0))]);
        // Only the last spline can be closed, and only once.
        let spline = Spline([p(1.0, 1.0), p(2.0, 2.0), p(3.0, 3.0)]);
        let start = Move(p(0.0, 0.0));
        assert_eq!(
            parse_drawing("m 0 0 s 1 1 2 2 3 3 c c"),
            [start.clone(), spline.clone(), CloseSpline]
        );
        assert_eq!(
            parse_drawing("m 0 0 s 1 1 2 2 3 3 s 4 4 c"),
            [start, spline]
        );
    }
}
