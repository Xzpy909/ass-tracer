use super::Scale;
use super::format::Format;
use super::layout::Glyph;
use crate::drawing::Point;
use crate::path::Polygon;

/// The distance of the eye from the screen, in pixels of the video.
const DISTANCE: f64 = 312.5;

/// How much closer to the eye than the screen anything can get.
const CLOSEST: f64 = 1.0 / 16.0;

/// Moves a glyph from its own coordinates to the screen.
pub(super) enum Projection {
    /// Nothing but moving and stretching.
    Move { offset: Point, aspect: f64 },
    /// With rotation or slant: three rows for x, y and depth. The results for
    /// x and y have to be divided by the depth.
    Turn { rows: [[f64; 3]; 3], closest: f64 },
}

impl Projection {
    /// The center is the point that everything turns around, and like the
    /// place of the glyph it is meant before the correction of the aspect.
    pub(super) fn new(glyph: &Glyph, format: &Format, center: Point, scale: Scale) -> Self {
        let aspect = scale.aspect;
        if format.rotation == [0.0; 3] && format.shear == Point::default() {
            return Self::Move {
                offset: Point {
                    x: glyph.x * aspect,
                    y: glyph.y,
                },
                aspect,
            };
        }
        let [(sin_x, cos_x), (sin_y, cos_y), (sin_z, cos_z)] = format
            .rotation
            .map(|angle| (angle % 360.0).to_radians().sin_cos());
        // Without a size there is nothing to slant.
        let ratio = |a: f64, b: f64| if b > 0.0 { a / b } else { 0.0 };
        let slant_x = format.shear.x * ratio(format.scale.x, format.scale.y);
        let slant_y = format.shear.y * ratio(format.scale.y, format.scale.x);
        let distance = DISTANCE * scale.blur_y;
        // Each row says how a coordinate depends on x, on y, and on neither.
        // Letters lean over from their top, not from their baseline.
        let x = [1.0, slant_x, glyph.x - center.x + glyph.ascent * slant_x];
        let y = [slant_y, 1.0, glyph.y - center.y];
        let column = |i: usize| {
            // Around the axis towards the viewer, where positive angles turn
            // against the clock.
            let (x, y) = (x[i] * cos_z + y[i] * sin_z, y[i] * cos_z - x[i] * sin_z);
            // Around the horizontal axis.
            let (y, z) = (y * cos_x, -y * sin_x);
            // Around the vertical axis.
            let (x, z) = (x * cos_y - z * sin_y, x * sin_y + z * cos_y);
            let z = if i == 2 { z + distance } else { z };
            [
                z * center.x * aspect + x * distance * aspect,
                z * center.y + y * distance,
                z,
            ]
        };
        let columns = [column(0), column(1), column(2)];
        Self::Turn {
            rows: std::array::from_fn(|row| columns.map(|column| column[row])),
            closest: distance * CLOSEST,
        }
    }

    pub(super) fn apply(&self, mut polygons: Vec<Polygon>) -> Vec<Polygon> {
        for p in polygons.iter_mut().flatten() {
            *p = self.point(*p);
        }
        polygons
    }

    fn point(&self, p: Point) -> Point {
        match self {
            Self::Move { offset, aspect } => Point {
                x: p.x * aspect + offset.x,
                y: p.y + offset.y,
            },
            Self::Turn { rows, closest } => {
                let [x, y, z] = rows.map(|row| row[0] * p.x + row[1] * p.y + row[2]);
                let z = z.max(*closest);
                // Broken scripts can have infinite sizes and angles.
                let safe = |v: f64| if v.is_nan() { 0.0 } else { v.clamp(-1e7, 1e7) };
                Point {
                    x: safe(x / z),
                    y: safe(y / z),
                }
            }
        }
    }
}
