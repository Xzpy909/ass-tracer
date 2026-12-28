//! Turning and slanting letters.

use super::event::Look;
use super::scale::Scale;
use crate::drawing::Point;
use crate::path::Bounds;

/// The distance of the eye from the screen, in pixels of the video.
const DISTANCE: f64 = 312.5;

/// How much closer to the eye than the middle of its letter anything can get.
const CLOSEST: f64 = 0.1;

/// Nobody sees whether something is moved by half of this many pixels.
pub(super) const PRECISION: f64 = 0.125;

/// How text with a certain look is turned around a center.
#[derive(Debug)]
pub(super) struct Turn {
    /// How far to the right, down and away from the viewer a point goes for
    /// each step to the right and down in the upright text.
    rows: [[f64; 2]; 3],
    slant: Point,
    distance: f64,
    aspect: f64,
}

/// How a letter gets from where it is upright to the screen, both seen from
/// its own start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Local {
    /// Three rows for x, y and depth. The results for x and y have to be
    /// divided by the depth.
    pub(super) rows: [[f64; 3]; 3],
}

/// The same for something with a certain size.
#[derive(Clone, Copy, Debug)]
pub(super) struct Projection {
    rows: [[f64; 3]; 3],
    /// The corners of what is turned.
    corners: [Point; 4],
    /// The least depth.
    closest: f64,
}

impl Turn {
    /// Returns `None` for upright text.
    pub(super) fn new(look: &Look, scale: Scale) -> Option<Self> {
        if look.rotation == [0.0; 3] && look.shear == Point::default() {
            return None;
        }
        let [(sin_x, cos_x), (sin_y, cos_y), (sin_z, cos_z)] = look.rotation.map(|angle| {
            let (sin, cos) = (angle % 360.0).to_radians().sin_cos();
            // Half and quarter turns should be exactly that.
            let clean = |v: f64| if v.abs() < 1e-12 { 0.0 } else { v };
            (clean(sin), clean(cos))
        });
        // Without a size there is nothing to slant.
        let ratio = |a: f64, b: f64| if b > 0.0 { a / b } else { 0.0 };
        let column = |x: f64, y: f64| {
            // Around the axis towards the viewer, where positive angles turn
            // against the clock.
            let (x, y) = (x * cos_z + y * sin_z, y * cos_z - x * sin_z);
            // Around the horizontal axis.
            let (y, z) = (y * cos_x, -y * sin_x);
            // Around the vertical axis.
            [x * cos_y - z * sin_y, y, x * sin_y + z * cos_y]
        };
        let (right, down) = (column(1.0, 0.0), column(0.0, 1.0));
        Some(Self {
            rows: std::array::from_fn(|i| [right[i], down[i]]),
            slant: Point {
                x: look.shear.x * ratio(look.scale.x, look.scale.y),
                y: look.shear.y * ratio(look.scale.y, look.scale.x),
            },
            distance: DISTANCE * scale.blur_y,
            aspect: scale.aspect,
        })
    }

    /// Finds out where a letter goes, as the distance from the center on the
    /// screen, and how it is turned there. Its place and its ascent are those
    /// of the upright text, where the place counts from the center as well.
    pub(super) fn place(&self, at: Point, ascent: f64) -> (Point, Local) {
        let Self {
            rows,
            slant,
            distance,
            aspect,
        } = self;
        let row = |i: usize, x: f64, y: f64| rows[i][0] * x + rows[i][1] * y;
        // Letters lean over from their top, not from their baseline.
        let start = (at.x + ascent * slant.x, at.y);
        let [x, y, z] = [0, 1, 2].map(|i| row(i, start.0, start.1));
        let depth = z + distance;
        // Everything is divided by this. If the start of the letter itself
        // is too close, the rest of it might still be visible.
        let unit = depth.max(distance * CLOSEST);
        let (scale_x, scale_y) = (distance * aspect / unit, distance / unit);
        let origin = Point {
            x: x * scale_x,
            y: y * scale_y,
        };
        let linear = [0, 1, 2].map(|i| [row(i, 1.0, slant.y), row(i, slant.x, 1.0)]);
        let depths = [linear[2][0] / unit, linear[2][1] / unit, depth / unit];
        let other = |linear: [f64; 2], scale: f64, start: f64, origin: f64| {
            [
                linear[0] * scale - origin * depths[0],
                linear[1] * scale - origin * depths[1],
                start * scale - origin * depths[2],
            ]
        };
        let local = Local {
            rows: [
                other(linear[0], scale_x, x, origin.x),
                other(linear[1], scale_y, y, origin.y),
                depths,
            ],
        };
        (origin, local)
    }

    /// Whether everything keeps its size, wherever the center is.
    pub(super) fn is_flat(&self) -> bool {
        self.rows[2] == [0.0; 2]
    }
}

/// Leaves out the last digits of a number that only has to be exact up to a
/// step.
/// Simple numbers stay as they are, because it is rounded to a power of two.
pub(super) fn rounded(value: f64, step: f64) -> f64 {
    let power = f64::from_bits(step.to_bits() & 0x7ff << 52);
    let rounded = (value / power).round() * power;
    if rounded.is_finite() { rounded } else { value }
}

impl Local {
    /// Leaves out what makes no difference for something that ends at this
    /// distance from its start, in pixels. That way, the steps of a slow
    /// movement are often equal.
    pub(super) fn rounded(self, reach: f64) -> Self {
        let step = PRECISION / reach.max(1.0);
        let [x, y, depth] = self.rows;
        let place = |[a, b, start]: [f64; 3]| {
            let start = rounded(start, PRECISION);
            [rounded(a, step), rounded(b, step), start]
        };
        let [a, b, start] = depth;
        let flat = step / reach.max(1.0);
        let depth = [rounded(a, flat), rounded(b, flat), rounded(start, step)];
        Self {
            rows: [place(x), place(y), depth],
        }
    }

    /// Gets ready to turn something that has these corners. What is behind the
    /// eye cannot be seen.
    pub(super) fn with_corners(&self, corners: [Point; 4]) -> Option<Projection> {
        let [.., depth] = self.rows;
        let middle = corners.map(|p| depth[0] * p.x + depth[1] * p.y);
        let middle = middle.into_iter().sum::<f64>() / 4.0 + depth[2];
        (middle > 0.0).then_some(Projection {
            rows: self.rows,
            corners,
            closest: middle * CLOSEST,
        })
    }
}

impl Projection {
    fn depth(&self, p: Point) -> f64 {
        let [.., z] = self.rows;
        z[0] * p.x + z[1] * p.y + z[2]
    }

    pub(super) fn apply(&self, p: Point) -> Point {
        let [x, y, z] = self.rows.map(|row| row[0] * p.x + row[1] * p.y + row[2]);
        let z = z.max(self.closest);
        // Broken scripts can have infinite sizes and angles.
        let safe = |v: f64| if v.is_nan() { 0.0 } else { v.clamp(-1e7, 1e7) };
        Point {
            x: safe(x / z),
            y: safe(y / z),
        }
    }

    /// The rectangle around everything on the screen.
    pub(super) fn bounds(&self) -> Option<Bounds> {
        // Where something gets too close, there is a bend.
        let sides = (0..4).filter_map(|i| {
            let (a, b) = (self.corners[i], self.corners[(i + 1) % 4]);
            let (near, far) = (self.depth(a) - self.closest, self.depth(b) - self.closest);
            (near * far < 0.0).then(|| {
                let t = near / (near - far);
                Point {
                    x: a.x + (b.x - a.x) * t,
                    y: a.y + (b.y - a.y) * t,
                }
            })
        });
        let points = self.corners.into_iter().chain(sides);
        Bounds::around(points.map(|p| self.apply(p)))
    }

    /// By how much lengths grow at most.
    pub(super) fn growth(&self) -> f64 {
        let [x, y, _] = self.rows;
        let depths = self.corners.map(|p| self.depth(p).max(self.closest));
        let least = depths.into_iter().fold(f64::INFINITY, f64::min);
        let longest = (x[0].hypot(y[0])).max(x[1].hypot(y[1]));
        longest / least
    }

    /// Whether it is seen from behind, which turns contours around. This is
    /// unknown if a part of it is too close.
    pub(super) fn is_mirrored(&self) -> Option<bool> {
        let [x, y, z] = self.rows;
        let turned = x[0] * (y[1] * z[2] - y[2] * z[1]) - x[1] * (y[0] * z[2] - y[2] * z[0])
            + x[2] * (y[0] * z[1] - y[1] * z[0]);
        let is_whole = self.corners.iter().all(|p| self.depth(*p) > self.closest);
        is_whole.then_some(turned < 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_numbers_are_not_rounded() {
        for value in [0.0, 1.0, -1.0, 0.5, 40.25, 1e9] {
            for step in [0.125, 0.1, 0.003, 1e-5] {
                assert_eq!(rounded(value, step), value);
            }
        }
        for i in 0..1000 {
            let (value, step) = (f64::from(i) * 0.317 - 100.0, f64::from(i + 1) * 0.0007);
            assert!((rounded(value, step) - value).abs() <= step / 2.0);
        }
        assert_eq!(rounded(1e300, 1e-300), 1e300);
        assert_eq!(rounded(0.0, 0.0), 0.0);
    }
}
