//! Masks of single letters, which are made once and used again and again.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::event::Drawing;
use super::project::{Local, Projection};
use crate::buffer::Pool;
use crate::drawing::Point;
use crate::font::{Font, Outline};
use crate::path::{Bounds, Path, Polygons, offset};
use crate::raster::{Area, Canvas, Mask, Turns};

/// Something that is made by the first one who needs it.
pub(super) type Later<T> = Arc<OnceLock<T>>;

/// Letters are placed in steps of this part of a pixel.
pub(super) const STEPS: i32 = 8;

/// How much larger letters are made at most before they are turned. More only
/// takes longer.
const MAX_ZOOM: f64 = 32.0;

/// The size in pixels at which the direction of lines is looked at.
const SAMPLE: f64 = 128.0;

/// Hardly any letter has more lines than this.
const MANY_LINES: usize = 1000;

/// Nothing can be drawn outside of this.
pub(super) const ENDLESS: Area = Area {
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
    /// The slope of the letters if an upright font has to look italic.
    pub(super) slant: f64,
    /// Whether they lie on their side, for vertical text.
    pub(super) lies_down: bool,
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

impl Tools {
    pub(super) fn new(pool: &Arc<Pool>) -> Self {
        let mut tools = Self::default();
        tools.canvas.pool = Arc::clone(pool);
        tools
    }
}

/// The bits of numbers, where both zeros are the same.
pub(super) fn bits<const N: usize>(values: [f64; N]) -> [u64; N] {
    values.map(|v| (v + 0.0).to_bits())
}

/// About how many nanoseconds the lines of a path take when it is filled.
pub(super) fn lines_effort(path: &Path, length: Point, scale: Point, longest: usize) -> usize {
    let count = path.segments.len();
    let pixels = (length.x * scale.x.abs() + length.y * scale.y.abs()) as usize;
    let pixels = pixels.min(count.saturating_mul(longest));
    pixels.saturating_mul(4).saturating_add(1500 * count)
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
        let kind = u64::from(self.lies_down) << 1 | u64::from(self.slant != 0.0);
        key.push((font as u64) << 2 | kind);
        for p in [self.scale, self.bolder, self.border] {
            key.extend(bits([p.x, p.y]));
        }
        if let Some(local) = &self.local {
            key.extend(local.rows.into_iter().flat_map(bits));
        }
        key
    }

    /// How far a letter moves when it gets bolder, so that it still starts at
    /// the same place.
    fn shift(&self) -> Point {
        let Point { x, y } = self.bolder;
        Point {
            x: if self.lies_down { -x } else { x },
            y: -y,
        }
    }

    /// Brings a point to where the letter is upright, in pixels.
    fn upright(&self, p: Point) -> Point {
        // Letters that lie on their side are slanted before that.
        let slant = if self.lies_down { 0.0 } else { self.slant };
        let shift = self.shift();
        Point {
            x: (p.x + p.y * slant) * self.scale.x + shift.x,
            y: p.y * self.scale.y + shift.y,
        }
    }

    /// The corners of the upright letter after growing it.
    fn corners(&self, bounds: Bounds, by: Point) -> [Point; 4] {
        let (a, b) = (self.scale, self.shift());
        let xs = [bounds.min.x, bounds.max.x].map(|x| x * a.x + b.x);
        let ys = [bounds.min.y, bounds.max.y].map(|y| y * a.y + b.y);
        let (x0, x1) = (xs[0].min(xs[1]) - by.x, xs[0].max(xs[1]) + by.x);
        let (y0, y1) = (ys[0].min(ys[1]) - by.y, ys[0].max(ys[1]) + by.y);
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Point { x, y })
    }

    /// The pixels that a letter can touch.
    fn area(&self, bounds: Bounds, by: Point, at: Point) -> Area {
        let corners = self.corners(bounds, by);
        let bounds = match &self.local {
            None => Bounds::around(corners),
            Some(local) => local
                .with_corners(corners)
                .and_then(|turned| turned.bounds()),
        };
        let area = bounds.map(|bounds| Area::around(bounds.moved(at)));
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

    /// Forgets all masks. They are made again when they are needed.
    pub(super) fn forget(&self) {
        let mut masks = self.masks.lock().unwrap_or_else(PoisonError::into_inner);
        masks.clear();
        self.bytes.store(0, Ordering::Relaxed);
    }

    /// The path of a shape and the rectangle around it.
    fn with_path<T>(&self, shape: &Shape, action: impl FnOnce(&Path, Option<Bounds>) -> T) -> T {
        match shape {
            Shape::Drawing(drawing) => action(&drawing.path, Some(drawing.bounds)),
            Shape::Glyph(id) => {
                let slant = self.manner.slant;
                let font = self.manner.font.as_ref().map(|(_, font)| font);
                let outline = font.map_or_else(Arc::<Outline>::default, |f| f.outline(*id));
                let Some(font) = font.filter(|_| self.manner.lies_down) else {
                    return action(&outline.path, outline.bounds(slant != 0.0));
                };
                let place = |p: Point| {
                    let x = p.x + p.y * slant;
                    font.laid_down(*id, Point { x, y: p.y })
                };
                let segments = outline.path.segments.iter();
                let path = Path {
                    segments: segments.map(|segment| segment.map(place)).collect(),
                };
                action(&path, path.bounds())
            }
        }
    }

    /// About how many nanoseconds the edges of a shape take, if no line goes
    /// through more than a certain number of pixels.
    pub(super) fn effort(&self, shape: &Shape, longest: usize) -> usize {
        match shape {
            Shape::Drawing(drawing) => {
                lines_effort(&drawing.path, drawing.length, self.manner.scale, longest)
            }
            // Those of letters are too few to matter, unless there are more
            // than in any normal one, or they are stretched so much that each
            // of them goes through everything.
            Shape::Glyph(id) if self.manner.local.is_none() => {
                let outline = self.manner.font.as_ref().map(|(_, font)| font.outline(*id));
                outline.map_or(0, |outline| {
                    self.many_lines_effort(&outline.path, outline.length, longest)
                })
            }
            Shape::Glyph(_) => self.with_path(shape, |path, bounds| {
                let zero = Point::default();
                let work = bounds.and_then(|bounds| Work::new(&self.manner, bounds, zero, None));
                let zoom = work.map_or(0, |work| work.zoom as usize);
                let stretched = if zoom > 8 { 50 * zoom * longest } else { 0 };
                stretched.saturating_add(self.many_lines_effort(path, path.length(), longest))
            }),
        }
    }

    /// The same for a letter with a lot of lines, which are short most of the
    /// time.
    fn many_lines_effort(&self, path: &Path, length: Point, longest: usize) -> usize {
        let count = path.segments.len();
        if count < MANY_LINES {
            return 0;
        }
        lines_effort(path, length, self.manner.scale, longest).saturating_sub(1200 * count)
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
            let corners = manner.corners(bounds, Point::default());
            match &manner.local {
                None => corners[0].x,
                Some(local) => {
                    let Some(turned) = local.with_corners(corners) else {
                        return f64::INFINITY;
                    };
                    let place = |p: Point| turned.apply(manner.upright(p));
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
        let is_simple = window.is_none() && self.manner.bolder == Point::default();
        let known = (!is_simple).then(|| self.direction(shape, tools)).flatten();
        self.with_path(shape, |path, bounds| {
            let work = bounds.and_then(|bounds| Work::new(&self.manner, bounds, at, window));
            let masks = work.map(|work| work.draw(path, known, with_outline, tools));
            masks.unwrap_or_default()
        })
    }

    /// Whether lines go around a glyph like the hands of a clock, before it is
    /// turned. Drawing it tells the same, but this is kept for all sizes.
    fn direction(&self, shape: &Shape, tools: &mut Tools) -> Option<bool> {
        let (Shape::Glyph(id), Some((_, font))) = (shape, &self.manner.font) else {
            return None;
        };
        let outline = font.outline(*id);
        *outline.clockwise.get_or_init(|| {
            let bounds = outline.bounds(false)?;
            let size = (bounds.max.x - bounds.min.x).max(bounds.max.y - bounds.min.y);
            if size <= 0.0 {
                return None;
            }
            let scale = SAMPLE / size;
            let place = |p: Point| Point {
                x: p.x * scale,
                y: -p.y * scale,
            };
            let polygons = &mut tools.polygons;
            polygons.clear();
            outline.path.flatten(polygons, place);
            let area = Area::around(polygons.bounds()?);
            let shapes = [(&*polygons, false)];
            let (_, turns) = tools
                .canvas
                .fill(area, &shapes, Point::default(), polygons.len());
            (turns.clockwise != turns.counterclockwise).then_some(turns.clockwise)
        })
    }

    /// Whether [`Pen::surround`] works for a letter.
    pub(super) fn can_surround(&self, shape: &Shape) -> bool {
        self.with_path(shape, |_, bounds| {
            let zero = Point::default();
            let work = bounds.and_then(|bounds| Work::new(&self.manner, bounds, zero, None));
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
            let work = bounds.and_then(|bounds| Work::new(&self.manner, bounds, at, None));
            if let Some(work) = work {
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
    /// How it is turned.
    turned: Option<Projection>,
    /// How much larger the upright letter is made, so that it is precise
    /// enough after it was turned.
    zoom: f64,
    /// Whether contours change their direction when they are turned, if it is
    /// known.
    mirrored: Option<bool>,
}

impl<'a> Work<'a> {
    /// Returns nothing if the letter is behind the eye.
    fn new(manner: &'a Manner, bounds: Bounds, at: Point, window: Option<Area>) -> Option<Self> {
        let (mut turned, mut zoom, mut mirrored) = (None, 1.0, Some(false));
        if let Some(local) = &manner.local {
            let projection = local.with_corners(manner.corners(bounds, manner.width()))?;
            let growth = projection.growth();
            zoom = if growth > 1.01 {
                growth.min(MAX_ZOOM)
            } else {
                1.0
            };
            mirrored = projection.is_mirrored();
            turned = Some(projection);
        }
        Some(Self {
            manner,
            bounds,
            at,
            window,
            turned,
            zoom,
            mirrored,
        })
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
        self.turned.as_ref().map_or(p, |turned| {
            turned.apply(Point {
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

    /// Draws the letter. Its direction before it is turned may be known.
    fn draw(
        &self,
        path: &Path,
        direction: Option<bool>,
        with_outline: bool,
        tools: &mut Tools,
    ) -> Masks {
        let manner = self.manner;
        let mut clockwise = direction
            .zip(self.mirrored)
            .map(|(clockwise, mirrored)| clockwise != mirrored);
        let mut polygons = std::mem::take(&mut tools.polygons);
        self.flatten(path, &mut polygons);
        let zero = Point::default();
        let mut fill = Mask::default();
        if manner.bolder == zero || clockwise.is_none() {
            let shapes = [(&polygons, false)];
            let (mask, turns) = self.fill(&shapes, zero, polygons.len(), tools);
            fill = mask;
            // Parts outside of the window could go around the other way.
            if self.window.is_none() && turns.clockwise != turns.counterclockwise {
                clockwise = Some(turns.clockwise);
            }
        }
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
        if self.turned.is_none() {
            return tools.canvas.fill(area, shapes, self.at, depth);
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
        let result = tools.canvas.fill(area, &pairs, self.at, depth);
        std::mem::swap(&mut turned[0], &mut tools.turned);
        result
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
            around[usize::from(list)].extend(side, |p| self.place(p).moved(self.at));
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
