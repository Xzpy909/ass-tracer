//! Masks of single letters, which are made once and used again and again.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::event::Drawing;
use super::project::Local;
use crate::drawing::Point;
use crate::font::{Font, Outline, SLANT};
use crate::path::{Bounds, Path, Polygons, offset};
use crate::raster::{Area, Canvas, Mask, Turns};

/// Something that is made by the first one who needs it.
pub(super) type Later<T> = Arc<OnceLock<T>>;

/// Letters are placed in steps of this part of a pixel.
pub(super) const STEPS: i32 = 8;

/// Something that cannot be drawn as a whole.
const ENDLESS: Area = Area {
    x0: i32::MIN / 4,
    y0: i32::MIN / 4,
    x1: i32::MAX / 4,
    y1: i32::MAX / 4,
};

/// What masks of letters depend on, apart from the letter and its place.
#[derive(Clone, Debug)]
pub(super) struct Manner {
    /// The font and its number. Drawings do not need one.
    pub(super) font: Option<(usize, Arc<Font>)>,
    /// Pixels per unit of the font or drawing. Fonts have y upwards, so there
    /// it is below zero.
    pub(super) scale: Point,
    /// Whether to lean the letters over because the font is upright.
    pub(super) slanted: bool,
    /// By how much letters grow to every side to look bolder.
    pub(super) bolder: Point,
    pub(super) border: Point,
    pub(super) local: Option<Local>,
}

/// Draws letters in one manner, and keeps the masks.
#[derive(Debug)]
pub(super) struct Pen {
    /// No other pen has the same.
    pub(super) number: u32,
    manner: Manner,
    masks: Mutex<HashMap<(u32, u8), Later<Masks>>>,
    /// The size of all masks.
    bytes: AtomicUsize,
}

/// What a pen can draw.
#[derive(Clone, Debug)]
pub(super) enum Shape {
    Glyph(u16),
    Drawing(Arc<Drawing>),
}

/// The masks of a letter, which count from the pixel that it starts in.
#[derive(Clone, Debug, Default)]
pub(super) struct Masks {
    pub(super) fill: Arc<Mask>,
    /// The outline and what is inside of it, if there is one.
    pub(super) outline: Option<Arc<Mask>>,
    /// Whether lines go around the letter like the hands of a clock. This is
    /// only known if they all go the same way.
    pub(super) clockwise: Option<bool>,
}

/// Memory for drawing that can be used again.
#[derive(Debug, Default)]
pub(super) struct Tools {
    pub(super) canvas: Canvas,
    pub(super) polygons: Polygons,
    pub(super) turned: Polygons,
    pub(super) sides: [Polygons; 2],
    pub(super) around: [Polygons; 2],
}

/// The bits of numbers, where both zeros are the same.
pub(super) fn bits<const N: usize>(values: [f64; N]) -> [u64; N] {
    values.map(|v| (v + 0.0).to_bits())
}

impl Shape {
    /// Tells the shapes of a font apart, or the drawings.
    pub(super) fn number(&self) -> u32 {
        match self {
            Self::Glyph(id) => u32::from(*id),
            Self::Drawing(drawing) => drawing.number,
        }
    }
}

impl Manner {
    /// Equal for pens that draw the same.
    pub(super) fn key(&self) -> Vec<u64> {
        let font = self.font.as_ref().map_or(0, |(number, _)| number + 1);
        let mut key = Vec::with_capacity(18);
        key.push((font as u64) << 1 | u64::from(self.slanted));
        for p in [self.scale, self.bolder, self.border] {
            key.extend(bits([p.x, p.y]));
        }
        if let Some(local) = &self.local {
            key.extend(local.rows.into_iter().flat_map(bits));
            key.extend(bits([local.closest]));
        }
        key
    }

    /// Brings a point to where the letter is upright, in pixels.
    fn upright(&self, p: Point) -> Point {
        let slant = if self.slanted { SLANT } else { 0.0 };
        Point {
            x: (p.x + p.y * slant) * self.scale.x + self.bolder.x,
            y: p.y * self.scale.y - self.bolder.y,
        }
    }

    /// The corners of the upright letter after growing it.
    fn corners(&self, bounds: Bounds, by: Point) -> [Point; 4] {
        let (a, b) = (self.scale, self.bolder);
        let xs = [bounds.min.x, bounds.max.x].map(|x| x * a.x + b.x);
        let ys = [bounds.min.y, bounds.max.y].map(|y| y * a.y - b.y);
        let (x0, x1) = (xs[0].min(xs[1]) - by.x, xs[0].max(xs[1]) + by.x);
        let (y0, y1) = (ys[0].min(ys[1]) - by.y, ys[0].max(ys[1]) + by.y);
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Point { x, y })
    }

    /// The pixels that a letter can touch.
    fn area(&self, bounds: Bounds, by: Point, at: Point) -> Area {
        let mut corners = self.corners(bounds, by);
        if let Some(local) = &self.local {
            if local.is_mirrored(corners).is_none() {
                return ENDLESS;
            }
            corners = corners.map(|p| local.apply(p));
        }
        let moved = corners.map(|p| Point {
            x: p.x + at.x,
            y: p.y + at.y,
        });
        let area = Bounds::around(moved).map(Area::around);
        area.unwrap_or_default().intersect(&ENDLESS)
    }

    /// The widest that is drawn around the shape.
    fn width(&self) -> Point {
        let (a, b) = (self.border, self.bolder);
        if a == Point::default() {
            return b;
        }
        Point {
            x: a.x + b.x,
            y: a.y + b.y,
        }
    }
}

impl Pen {
    pub(super) fn new(number: u32, manner: Manner) -> Self {
        Self {
            number,
            manner,
            masks: Mutex::default(),
            bytes: AtomicUsize::new(0),
        }
    }

    pub(super) fn bytes(&self) -> usize {
        self.bytes.load(Ordering::Relaxed)
    }

    /// The path of a shape and the rectangle around it.
    fn with_path<T>(&self, shape: &Shape, action: impl FnOnce(&Path, Option<Bounds>) -> T) -> T {
        match shape {
            Shape::Drawing(drawing) => action(&drawing.path, Some(drawing.bounds)),
            Shape::Glyph(id) => {
                let font = self.manner.font.as_ref();
                let outline = font.map_or_else(Arc::<Outline>::default, |f| f.1.outline(*id));
                let bounds = if self.manner.slanted {
                    outline.slanted
                } else {
                    outline.bounds
                };
                action(&outline.path, bounds)
            }
        }
    }

    /// The pixels that a letter can touch, wherever in a pixel it starts.
    pub(super) fn area(&self, shape: &Shape, with_outline: bool) -> Area {
        let width = if with_outline {
            self.manner.width()
        } else {
            self.manner.bolder
        };
        self.with_path(shape, |_, bounds| {
            let area = bounds.map(|bounds| self.manner.area(bounds, width, Point::default()));
            area.unwrap_or_default().with_room()
        })
    }

    /// Where the left edge of a letter is, from its start.
    pub(super) fn left(&self, shape: &Shape) -> f64 {
        let manner = &self.manner;
        self.with_path(shape, |path, bounds| {
            let Some(bounds) = bounds else {
                return f64::INFINITY;
            };
            match &manner.local {
                None => manner.corners(bounds, Point::default())[0].x,
                Some(local) => {
                    let place = |p: Point| local.apply(manner.upright(p));
                    let points = path.segments.iter().map(|segment| segment.map(place));
                    let turned = Path {
                        segments: points.collect(),
                    };
                    turned.bounds().map_or(f64::INFINITY, |bounds| bounds.min.x)
                }
            }
        })
    }

    /// The masks of a letter that starts in some step of a pixel. They still
    /// have to be made if nobody needed them before.
    pub(super) fn masks(
        &self,
        shape: &Shape,
        (x, y): (i32, i32),
        with_outline: bool,
    ) -> Later<Masks> {
        let steps = (x + y * STEPS) as u8;
        let kind = if with_outline { 1 << 7 } else { 0 };
        let mut masks = self.masks.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(masks.entry((shape.number(), steps | kind)).or_default())
    }

    /// Makes those masks.
    pub(super) fn make(
        &self,
        shape: &Shape,
        step: (i32, i32),
        with_outline: bool,
        tools: &mut Tools,
    ) -> Masks {
        let masks = self.draw(shape, step, None, with_outline, tools);
        let outline = masks.outline.as_ref().map_or(0, |mask| mask.data.len());
        let bytes = masks.fill.data.len() + outline;
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        masks
    }

    /// Draws a letter, or the part of it that is inside of an area.
    pub(super) fn draw(
        &self,
        shape: &Shape,
        (x, y): (i32, i32),
        window: Option<Area>,
        with_outline: bool,
        tools: &mut Tools,
    ) -> Masks {
        let at = Point {
            x: f64::from(x) / f64::from(STEPS),
            y: f64::from(y) / f64::from(STEPS),
        };
        self.with_path(shape, |path, bounds| {
            let work = bounds.map(|bounds| Work::new(&self.manner, bounds, at, window));
            let masks = work.map(|work| work.draw(path, with_outline, tools));
            masks.unwrap_or_default()
        })
    }

    /// Whether [`Pen::surround`] works for a letter.
    pub(super) fn can_surround(&self, shape: &Shape) -> bool {
        self.with_path(shape, |_, bounds| {
            let work = bounds.map(|bounds| Work::new(&self.manner, bounds, Point::default(), None));
            work.is_none_or(|work| work.mirrored.is_some())
        })
    }

    /// Adds the contours around a letter to those of others, so that all of
    /// them can be filled at once. The first list is for contours that go
    /// around like the hands of a clock, and the second one for those that
    /// have to be taken away from them.
    pub(super) fn surround(
        &self,
        shape: &Shape,
        at: Point,
        clockwise: Option<bool>,
        around: &mut [Polygons; 2],
        tools: &mut Tools,
    ) {
        self.with_path(shape, |path, bounds| {
            if let Some(bounds) = bounds {
                let work = Work::new(&self.manner, bounds, at, None);
                work.surround(path, clockwise, around, tools);
            }
        });
    }
}

/// Everything that is known while a letter is drawn.
struct Work<'a> {
    manner: &'a Manner,
    bounds: Bounds,
    at: Point,
    window: Option<Area>,
    /// How much larger the upright letter is made, so that it is precise
    /// enough after it was turned.
    zoom: f64,
    /// Whether contours change their direction when they are turned, if it is
    /// known.
    mirrored: Option<bool>,
}

impl<'a> Work<'a> {
    fn new(manner: &'a Manner, bounds: Bounds, at: Point, window: Option<Area>) -> Self {
        let (mut zoom, mut mirrored) = (1.0, Some(false));
        if let Some(local) = &manner.local {
            let corners = manner.corners(bounds, manner.width());
            let growth = local.growth(corners);
            zoom = if growth > 1.01 { growth.min(1e4) } else { 1.0 };
            mirrored = local.is_mirrored(corners);
        }
        Self {
            manner,
            bounds,
            at,
            window,
            zoom,
            mirrored,
        }
    }

    /// The contours before they are turned.
    fn flatten(&self, path: &Path, out: &mut Polygons) {
        out.clear();
        path.flatten(out, |p| {
            let p = self.manner.upright(p);
            Point {
                x: p.x * self.zoom,
                y: p.y * self.zoom,
            }
        });
    }

    /// Turns a point.
    fn place(&self, p: Point) -> Point {
        self.manner.local.as_ref().map_or(p, |local| {
            local.apply(Point {
                x: p.x / self.zoom,
                y: p.y / self.zoom,
            })
        })
    }

    /// The width of an outline before it is turned.
    fn pen(&self, width: Point) -> Point {
        Point {
            x: width.x * self.zoom,
            y: width.y * self.zoom,
        }
    }

    fn draw(&self, path: &Path, with_outline: bool, tools: &mut Tools) -> Masks {
        let manner = self.manner;
        let mut polygons = std::mem::take(&mut tools.polygons);
        self.flatten(path, &mut polygons);
        let zero = Point::default();
        let (mut fill, turns) = self.fill(&[(&polygons, false)], zero, polygons.len(), tools);
        // Parts outside of the window could go around the other way.
        let is_known = self.window.is_none() && turns.clockwise != turns.counterclockwise;
        let clockwise = is_known.then_some(turns.clockwise);
        let mut sides = std::mem::take(&mut tools.sides);
        if manner.bolder != zero {
            let bolder = manner.bolder;
            fill = self.widen(&polygons, &fill, clockwise, bolder, &mut sides, tools);
        }
        let has_outline = with_outline && manner.border != zero;
        let outline = has_outline.then(|| {
            let width = manner.width();
            let outline = self.widen(&polygons, &fill, clockwise, width, &mut sides, tools);
            Arc::new(outline)
        });
        tools.sides = sides;
        tools.polygons = polygons;
        Masks {
            fill: Arc::new(fill),
            outline,
            clockwise,
        }
    }

    /// Fills upright shapes after turning them. `by` is how much larger than
    /// the letter they are.
    fn fill(
        &self,
        shapes: &[(&Polygons, bool)],
        by: Point,
        depth: usize,
        tools: &mut Tools,
    ) -> (Mask, Turns) {
        let mut area = self.manner.area(self.bounds, by, self.at);
        if let Some(window) = self.window {
            area = area.intersect(&window);
        }
        let mut mask = Mask::new(area);
        if self.manner.local.is_none() {
            let turns = tools.canvas.fill(&mut mask, shapes, self.at, depth);
            return (mask, turns);
        }
        // In the same mask, one can be taken away from the other only if both
        // are filled together.
        let mut turned = [Polygons::default(), Polygons::default()];
        std::mem::swap(&mut turned[0], &mut tools.turned);
        for (turned, (shape, _)) in turned.iter_mut().zip(shapes) {
            turned.clear();
            turned.extend(shape, |p| self.place(p));
        }
        let pairs = turned
            .iter()
            .zip(shapes)
            .map(|(turned, (_, away))| (turned, *away));
        let pairs: Vec<(&Polygons, bool)> = pairs.collect();
        let turns = tools.canvas.fill(&mut mask, &pairs, self.at, depth);
        std::mem::swap(&mut turned[0], &mut tools.turned);
        (mask, turns)
    }

    /// Fills a shape that has grown to every side.
    fn widen(
        &self,
        polygons: &Polygons,
        fill: &Mask,
        clockwise: Option<bool>,
        width: Point,
        sides: &mut [Polygons; 2],
        tools: &mut Tools,
    ) -> Mask {
        let [one, other] = sides;
        one.clear();
        other.clear();
        let pen = self.pen(width);
        let depth = polygons.lines();
        if let (Some(clockwise), Some(mirrored)) = (clockwise, self.mirrored) {
            // One side is enough, because the other one is inside.
            offset(polygons, pen, clockwise != mirrored, one);
            return self.fill(&[(one, false)], width, depth, tools).0;
        }
        offset(polygons, pen, true, one);
        offset(polygons, pen, false, other);
        let shapes = [(&*one, false), (&*other, true)];
        let (mut mask, _) = self.fill(&shapes, width, depth, tools);
        mask.combine(fill, (0, 0), u8::max);
        mask
    }

    fn surround(
        &self,
        path: &Path,
        clockwise: Option<bool>,
        around: &mut [Polygons; 2],
        tools: &mut Tools,
    ) {
        self.flatten(path, &mut tools.polygons);
        let pen = self.pen(self.manner.width());
        let mirrored = self.mirrored.unwrap_or(false);
        let mut add = |left: bool, list: bool| {
            let side = &mut tools.sides[0];
            side.clear();
            offset(&tools.polygons, pen, left, side);
            around[usize::from(list)].extend(side, |p| {
                let p = self.place(p);
                Point {
                    x: p.x + self.at.x,
                    y: p.y + self.at.y,
                }
            });
        };
        match clockwise {
            Some(clockwise) => add(clockwise != mirrored, !clockwise),
            None => {
                add(true, mirrored);
                add(false, !mirrored);
            }
        }
    }
}
