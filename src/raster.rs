//! Turning polygons into pixels.

use crate::drawing::Point;
use crate::path::Polygon;

/// Horizontal lines that are examined for each row of pixels.
const SAMPLES: i32 = 16;

/// A rectangle of whole pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Area {
    pub(crate) x0: i32,
    pub(crate) y0: i32,
    pub(crate) x1: i32,
    pub(crate) y1: i32,
}

impl Area {
    pub(crate) fn width(&self) -> usize {
        usize::try_from(i64::from(self.x1) - i64::from(self.x0)).unwrap_or(0)
    }

    pub(crate) fn height(&self) -> usize {
        usize::try_from(i64::from(self.y1) - i64::from(self.y0)).unwrap_or(0)
    }

    /// The area with some space added on every side.
    pub(crate) fn grown(&self, by: i32) -> Self {
        Self {
            x0: self.x0.saturating_sub(by),
            y0: self.y0.saturating_sub(by),
            x1: self.x1.saturating_add(by),
            y1: self.y1.saturating_add(by),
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
}

/// How much of each pixel is covered, from 0 to 255.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Mask {
    pub(crate) area: Area,
    pub(crate) data: Vec<u8>,
}

impl Mask {
    /// Moves the mask, also by parts of a pixel, and cuts it to the limits.
    pub(crate) fn moved(&self, by: Point, limits: Area) -> Self {
        let (x, y) = (by.x.floor(), by.y.floor());
        // How much of each pixel goes on to the next column and row, in 1/64.
        let part = |v: f64| (v * 64.0) as u32;
        let (right, down) = (part(by.x - x), part(by.y - y));
        let (x, y) = (x as i32, y as i32);
        let area = Area {
            x0: self.area.x0.saturating_add(x),
            y0: self.area.y0.saturating_add(y),
            x1: self.area.x1.saturating_add(x).saturating_add(1),
            y1: self.area.y1.saturating_add(y).saturating_add(1),
        }
        .intersect(&limits);
        if area.width() == 0 || area.height() == 0 {
            return Self::default();
        }
        let (width, height) = (self.area.width(), self.area.height());
        // A row with its part that goes on to the next column, which makes it
        // one pixel wider.
        let mix = |y: i32, out: &mut [u32]| {
            out.fill(0);
            let y = usize::try_from(y - self.area.y0)
                .ok()
                .filter(|y| *y < height);
            let Some(y) = y else {
                return;
            };
            let row = &self.data[y * width..(y + 1) * width];
            for (out, v) in out.iter_mut().zip(row) {
                *out = u32::from(*v) * (64 - right);
            }
            for (out, v) in out[1..].iter_mut().zip(row) {
                *out += u32::from(*v) * right;
            }
        };
        let mut above = vec![0; width + 1];
        let mut here = vec![0; width + 1];
        mix(area.y0 - y - 1, &mut above);
        let start = (area.x0 - x - self.area.x0) as usize;
        let columns = start..start + area.width();
        let mut data = Vec::with_capacity(area.width() * area.height());
        for to_y in area.y0..area.y1 {
            mix(to_y - y, &mut here);
            let rows = above[columns.clone()].iter().zip(&here[columns.clone()]);
            data.extend(rows.map(|(above, here)| {
                let sum = above * down + here * (64 - down);
                ((sum + 2048) >> 12) as u8
            }));
            std::mem::swap(&mut above, &mut here);
        }
        Self { area, data }
    }

    /// The mask inside the limits.
    pub(crate) fn cut(&self, limits: Area) -> Self {
        let area = self.area.intersect(&limits);
        if area == self.area || area.width() == 0 || area.height() == 0 {
            return if area == self.area {
                self.clone()
            } else {
                Self::default()
            };
        }
        let rows = area.y0..area.y1;
        Self {
            area,
            data: rows
                .flat_map(|y| self.row(y, area.x0, area.x1).iter().copied())
                .collect(),
        }
    }

    /// The coverage of one pixel, which can be outside.
    pub(crate) fn at(&self, x: i32, y: i32) -> u8 {
        let Area { x0, y0, x1, y1 } = self.area;
        if (x0..x1).contains(&x) && (y0..y1).contains(&y) {
            self.row(y, x, x + 1)[0]
        } else {
            0
        }
    }

    /// The coverage of one row, for a range of columns inside the mask.
    pub(crate) fn row(&self, y: i32, x0: i32, x1: i32) -> &[u8] {
        let start = (y - self.area.y0) as usize * self.area.width();
        let column = |x: i32| start + (x - self.area.x0) as usize;
        &self.data[column(x0)..column(x1)]
    }

    pub(crate) fn row_mut(&mut self, y: i32, x0: i32, x1: i32) -> &mut [u8] {
        let start = (y - self.area.y0) as usize * self.area.width();
        let column = |x: i32| start + (x - self.area.x0) as usize;
        &mut self.data[column(x0)..column(x1)]
    }
}

struct Edge {
    /// The samples that the edge crosses, counted from the top of the mask.
    first: i32,
    end: i32,
    /// Where it crosses the first one, and how that changes with each sample.
    x: f64,
    slope: f64,
    winding: i32,
    group: usize,
}

/// Fills everything that is inside of any group.
///
/// Within a group, the winding rule decides: a point is inside if the lines
/// around it do not cancel out. The result is no larger than `limits`.
pub(crate) fn fill(groups: &[&[Polygon]], limits: Area) -> Mask {
    let Some(area) = covered_area(groups, limits) else {
        return Mask::default();
    };
    let width = area.width();
    let mut mask = Mask {
        area,
        data: vec![0; width * area.height()],
    };
    let mut edges = edges(groups, area);
    edges.sort_unstable_by(|a, b| a.first.cmp(&b.first).then(a.x.total_cmp(&b.x)));
    let mut waiting = edges.into_iter().peekable();
    // Always in order from left to right.
    let mut active: Vec<Edge> = Vec::new();
    let mut merged: Vec<Edge> = Vec::new();
    // Changes in coverage from one pixel to the next.
    let mut changes = vec![0.0f32; width + 2];
    for (row, line) in mask.data.chunks_exact_mut(width).enumerate() {
        let top = row as i32 * SAMPLES;
        let mut touched = false;
        for sample in top..top + SAMPLES {
            active.retain(|edge| edge.end > sample);
            sort_nearly_sorted(&mut active);
            if waiting.peek().is_some_and(|edge| edge.first <= sample) {
                merged.clear();
                let mut old = active.drain(..).peekable();
                while let Some(edge) = waiting.next_if(|edge| edge.first <= sample) {
                    while let Some(old) = old.next_if(|old| old.x <= edge.x) {
                        merged.push(old);
                    }
                    merged.push(edge);
                }
                merged.extend(old);
                std::mem::swap(&mut active, &mut merged);
            }
            let mut windings = [0i32; 2];
            let mut start = 0.0;
            for edge in &mut active {
                let x = edge.x;
                edge.x += edge.slope;
                let was_inside = windings != [0, 0];
                windings[edge.group] += edge.winding;
                let inside = windings != [0, 0];
                if inside && !was_inside {
                    start = x;
                } else if was_inside && !inside {
                    add_span(&mut changes, start, x, width);
                    touched = true;
                }
            }
        }
        if touched {
            let mut sum = 0.0;
            for (pixel, change) in line.iter_mut().zip(&changes) {
                sum += change;
                *pixel = (sum * (255.0 / SAMPLES as f32) + 0.5) as u8;
            }
            changes.fill(0.0);
        }
    }
    mask
}

/// Sorts edges that change places with a neighbour at most now and then.
fn sort_nearly_sorted(edges: &mut [Edge]) {
    let mut swaps = 0;
    for end in 1..edges.len() {
        let mut i = end;
        while i > 0 && edges[i - 1].x > edges[i].x {
            edges.swap(i - 1, i);
            i -= 1;
            swaps += 1;
        }
        if swaps > 8 * edges.len() {
            edges.sort_unstable_by(|a, b| a.x.total_cmp(&b.x));
            return;
        }
    }
}

/// Records that everything between two points of a line is covered.
fn add_span(changes: &mut [f32], from: f64, to: f64, width: usize) {
    let mut edge = |x: f64, sign: f32| {
        let x = x.clamp(0.0, width as f64);
        let column = x as usize;
        let part = (x - column as f64) as f32;
        changes[column] += sign * (1.0 - part);
        changes[column + 1] += sign * part;
    };
    edge(from, 1.0);
    edge(to, -1.0);
}

fn covered_area(groups: &[&[Polygon]], limits: Area) -> Option<Area> {
    let mut points = groups.iter().copied().flatten().flatten();
    let first = points.next()?;
    let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.x, first.y);
    for p in points {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    let area = Area {
        x0: x0.floor() as i32,
        y0: y0.floor() as i32,
        x1: x1.ceil() as i32,
        y1: y1.ceil() as i32,
    }
    .intersect(&limits);
    (area.width() > 0 && area.height() > 0).then_some(area)
}

fn edges(groups: &[&[Polygon]], area: Area) -> Vec<Edge> {
    let samples = f64::from(SAMPLES);
    let last = area.height() as f64 * samples;
    let mut edges = Vec::new();
    for (group, polygons) in groups.iter().enumerate() {
        for polygon in *polygons {
            for (i, &a) in polygon.iter().enumerate() {
                let b = polygon[(i + 1) % polygon.len()];
                let (top, bottom, winding) = if a.y < b.y { (a, b, 1) } else { (b, a, -1) };
                // Samples lie in the middle of their part of the pixel.
                let index = |y: f64| {
                    let sample = (y - f64::from(area.y0)) * samples - 0.5;
                    sample.ceil().clamp(0.0, last)
                };
                let (first, end) = (index(top.y), index(bottom.y));
                if first >= end {
                    continue;
                }
                let slope = (bottom.x - top.x) / (bottom.y - top.y);
                let y = f64::from(area.y0) + (first + 0.5) / samples;
                edges.push(Edge {
                    first: first as i32,
                    end: end as i32,
                    x: top.x + (y - top.y) * slope - f64::from(area.x0),
                    slope: slope / samples,
                    winding,
                    group,
                });
            }
        }
    }
    edges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::parse_drawing;
    use crate::path::{Path, stroke};

    const LIMITS: Area = Area {
        x0: 0,
        y0: 0,
        x1: 20,
        y1: 20,
    };

    fn shape(s: &str) -> Vec<Polygon> {
        Path::from_drawing(&parse_drawing(s)).flatten()
    }

    fn total(mask: &Mask) -> f64 {
        mask.data.iter().map(|v| f64::from(*v) / 255.0).sum()
    }

    #[test]
    fn partial_pixels() {
        let mask = fill(&[&shape("m 1.5 1 l 4 1 4 2.25 1.5 2.25")], LIMITS);
        assert_eq!((mask.area.x0, mask.area.x1), (1, 4));
        assert_eq!(mask.row(1, 1, 4), [128, 255, 255]);
        assert_eq!(mask.row(2, 1, 4), [32, 64, 64]);
    }

    #[test]
    fn areas() {
        let triangle = fill(&[&shape("m 0 0 l 10 0 0 10")], LIMITS);
        assert!((total(&triangle) - 50.0).abs() < 0.3);
        // The inner square turns the other way and makes a hole.
        let ring = shape("m 0 0 l 10 0 10 10 0 10 m 2 2 l 2 8 8 8 8 2");
        assert_eq!(total(&fill(&[&ring], LIMITS)), 64.0);
        // Overlapping parts do not count twice.
        let twice = shape("m 0 0 l 10 0 10 10 0 10 m 5 5 l 15 5 15 15 5 15");
        assert_eq!(total(&fill(&[&twice], LIMITS)), 175.0);
    }

    #[test]
    fn outline_of_a_square() {
        for square in ["m 5 5 l 15 5 15 15 5 15", "m 5 5 l 5 15 15 15 15 5"] {
            let square = shape(square);
            let border = stroke(&square, Point { x: 2.0, y: 2.0 });
            let mask = fill(&[&square, &border], LIMITS);
            // The square, four sides and four quarters of a circle.
            let expected = 100.0 + 80.0 + std::f64::consts::PI * 4.0;
            assert!((total(&mask) - expected).abs() < 0.5);
        }
    }

    #[test]
    fn moving() {
        let mask = fill(&[&shape("m 2 2 l 4 2 4 4 2 4")], LIMITS);
        let whole = mask.moved(Point { x: 3.0, y: -1.0 }, LIMITS);
        assert_eq!(whole.row(1, 5, 7), [255, 255]);
        assert_eq!(total(&whole), 4.0);
        let part = mask.moved(Point { x: -0.5, y: 0.25 }, LIMITS);
        assert_eq!(part.row(2, 1, 4), [96, 191, 96]);
        assert!((total(&part) - 4.0).abs() < 0.05);
        let gone = mask.moved(Point { x: 1e12, y: 0.0 }, LIMITS);
        assert_eq!(gone, Mask::default());
        let cut = mask.moved(Point { x: -3.0, y: 0.0 }, LIMITS);
        assert_eq!(cut.row(2, 0, 1), [255]);
    }

    #[test]
    fn outside_of_the_limits() {
        let large =
            shape("m -1000000 -1000000 l 1000000 -1000000 1000000 1000000 -1000000 1000000");
        assert_eq!(total(&fill(&[&large], LIMITS)), 400.0);
        assert_eq!(
            fill(&[&shape("m 30 30 l 40 30 40 40")], LIMITS),
            Mask::default()
        );
        assert_eq!(fill(&[], LIMITS), Mask::default());
    }
}
