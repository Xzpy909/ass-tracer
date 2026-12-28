//! Letters that are drawn together, with everything around them: outline,
//! boxes, lines, blur and shadow.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::glyphs::{ENDLESS, Later, Manner, Masks, Pen, STEPS, Shape, Tools, bits};
use super::project::{Local, PRECISION, rounded};
use crate::blur;
use crate::buffer::Pool;
use crate::drawing::Point;
use crate::path::{Bounds, Polygons, offset};
use crate::raster::{Area, Mask};

/// A letter that has more pixels than this is not kept for others.
const LARGE_LETTER: usize = 1 << 20;

/// How many times larger than a run its letters are together, if they are so
/// wide that it is better to draw all outlines at once.
const CROWD: usize = 3;

/// How much memory a run may use to be ready for other steps of a pixel.
const MEMORY: usize = 1 << 21;

/// A shadow is moved in steps of this part of a pixel.
const SHADOW_STEPS: f64 = 64.0;

/// Runs with fewer pixels than this are not cut into pieces.
const LARGE_RUN: usize = 1 << 16;

/// How many pixels cost as much as having one more piece.
const PIECE: usize = 1 << 12;

/// Letters next to each other. All places count from the start of the first.
#[derive(Debug, Default)]
pub(super) struct Run {
    pub(super) letters: Vec<Letter>,
    /// Lines below or through the text.
    pub(super) lines: Vec<Slab>,
    /// Boxes instead of outlines.
    pub(super) boxes: Vec<Slab>,
    pub(super) effects: Effects,
    /// The pixels that it can touch before it is made soft, wherever in a
    /// pixel it starts.
    pub(super) area: Area,
    /// Parts of the screen that are made one by one, because most of the area
    /// is empty. Together they are everything.
    pub(super) pieces: Vec<Area>,
    /// How far it reaches beyond its area because it is soft.
    softness: (i32, i32),
    /// Whether outlines are so wide that it is faster to draw those of all
    /// letters at once.
    is_crowded: bool,
    /// What it takes to make it as a whole.
    pub(super) most: Cost,
    made: Mutex<Vec<Made>>,
}

/// What it takes to make masks, estimated from the size of everything.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Cost {
    /// Nanoseconds.
    pub(super) time: usize,
    /// Bytes for the masks, and for those of the letters.
    pub(super) memory: usize,
}

/// What there is around the letters of a run. Everything is in pixels.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Effects {
    /// The border around lines. Pens have their own.
    pub(super) border: Point,
    /// Whether there is an outline or a box.
    pub(super) has_outline: bool,
    /// The standard deviations.
    pub(super) blur: Point,
    pub(super) edge_blur: u32,
    /// The part of a pixel by which the shadow is moved, in steps. Whole
    /// pixels do not change how it looks, so events with different shadows
    /// can share a run.
    pub(super) shadow: (u16, u16),
}

/// A letter in steps of a part of a pixel.
#[derive(Clone, Debug)]
pub(super) struct Letter {
    pub(super) pen: Arc<Pen>,
    pub(super) shape: Shape,
    pub(super) x: i32,
    pub(super) y: i32,
    /// The pixels that its masks can touch, from its own start.
    pub(super) area: Area,
}

/// A rectangle that is upright before it is turned.
#[derive(Clone, Copy, Debug)]
pub(super) struct Slab {
    pub(super) min: Point,
    pub(super) max: Point,
    /// Where its own start is on the screen.
    pub(super) at: Point,
    pub(super) local: Option<Local>,
}

/// Which masks of a run are wanted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct View {
    /// In which step of a pixel it starts.
    pub(super) step: (i32, i32),
    /// The part that is needed, if it is too large to be made as a whole.
    pub(super) window: Option<Area>,
}

#[derive(Debug)]
struct Made {
    view: View,
    layers: Later<Layers>,
    /// When it was used for the last time.
    used: u64,
}

/// The masks of a run, which count from the pixel that it starts in.
#[derive(Debug, Default)]
pub(super) struct Layers {
    pub(super) fill: Arc<Mask>,
    /// The outline and what is inside of it.
    outline: Arc<Mask>,
    /// The outline without the letters.
    rim: OnceLock<Arc<Mask>>,
    /// Shadows of the outline with and without the letters.
    shadows: [OnceLock<Arc<Mask>>; 2],
}

/// The masks of a letter, and the pixel in which it starts.
struct Part<'a> {
    letter: &'a Letter,
    masks: Masks,
    pixel: (i32, i32),
}

impl Letter {
    /// The pixel in which it starts, and where in that pixel.
    fn start(&self, view: View) -> ((i32, i32), (i32, i32)) {
        let (x, y) = (self.x + view.step.0, self.y + view.step.1);
        let pixel = (x.div_euclid(STEPS), y.div_euclid(STEPS));
        (pixel, (x.rem_euclid(STEPS), y.rem_euclid(STEPS)))
    }
}

/// Moves something by a number of pixels, of which only the part after the
/// point is left to do.
pub(super) fn split_shadow(shadow: Point) -> ((i32, i32), (u16, u16)) {
    let steps = [shadow.x, shadow.y].map(|v| (v * SHADOW_STEPS).round() as i32);
    let [x, y] = steps.map(|v| (v >> 6, (v & 63) as u16));
    ((x.0, y.0), (x.1, y.1))
}

impl Slab {
    /// Leaves out what makes no difference, so that the steps of a slow
    /// movement are often equal.
    pub(super) fn rounded(self) -> Self {
        let Self {
            min,
            max,
            at,
            local,
        } = self;
        let place = |p: Point| Point {
            x: rounded(p.x, PRECISION),
            y: rounded(p.y, PRECISION),
        };
        let Some(local) = local else {
            return Self {
                min: place(min.moved(at)),
                max: place(max.moved(at)),
                at: Point::default(),
                local,
            };
        };
        let (min, max) = (place(min), place(max));
        Self {
            min,
            max,
            at: place(at),
            local: Some(local.rounded(Bounds { min, max }.reach())),
        }
    }

    /// The corners before it is turned, after it has grown to every side.
    fn corners(&self, by: Point) -> [Point; 4] {
        let (x0, x1) = (self.min.x - by.x, self.max.x + by.x);
        let (y0, y1) = (self.min.y - by.y, self.max.y + by.y);
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Point { x, y })
    }

    fn add_to(&self, out: &mut Polygons, border: Option<Point>, tools: &mut Tools) {
        let corners = self.corners(border.unwrap_or_default());
        let turned = match &self.local {
            None => None,
            Some(local) => match local.with_corners(corners) {
                Some(turned) => Some(turned),
                None => return,
            },
        };
        let [mut one, mut other] = std::mem::take(&mut tools.sides);
        one.clear();
        one.rect(self.min, self.max);
        let mut result = &one;
        if let Some(border) = border {
            other.clear();
            offset(&one, border, true, &mut other);
            result = &other;
        }
        out.extend(result, |p| {
            let p = turned.map_or(p, |turned| turned.apply(p));
            p.moved(self.at)
        });
        tools.sides = [one, other];
    }

    fn area(&self, border: Point) -> Area {
        let corners = self.corners(border);
        let bounds = match &self.local {
            None => Bounds::around(corners),
            Some(local) => local
                .with_corners(corners)
                .and_then(|turned| turned.bounds()),
        };
        let area = bounds.map(|bounds| Area::around(bounds.moved(self.at)));
        area.unwrap_or_default()
    }
}

impl Run {
    pub(super) fn new(effects: Effects) -> Self {
        Self {
            effects,
            ..Self::default()
        }
    }

    /// Everything that the masks depend on.
    pub(super) fn key(&self) -> Vec<u64> {
        let (right, down) = self.effects.shadow;
        let mut key = Vec::with_capacity(12 + 2 * self.letters.len());
        key.extend([self.letters.len(), self.lines.len(), self.boxes.len()].map(|v| v as u64));
        key.push(
            u64::from(self.effects.edge_blur) << 32
                | u64::from(right) << 8
                | u64::from(down) << 1
                | u64::from(self.effects.has_outline),
        );
        key.extend(bits([
            self.effects.border.x,
            self.effects.border.y,
            self.effects.blur.x,
            self.effects.blur.y,
        ]));
        for letter in &self.letters {
            let both = |a: u32, b: u32| u64::from(a) << 32 | u64::from(b);
            key.push(both(letter.pen.number, letter.shape.number()));
            key.push(both(letter.x as u32, letter.y as u32));
        }
        for slab in self.lines.iter().chain(&self.boxes) {
            let Slab {
                min,
                max,
                at,
                local,
            } = slab;
            key.extend(bits([min.x, min.y, max.x, max.y, at.x, at.y]));
            key.push(local.is_some().into());
            if let Some(local) = local {
                key.extend(local.rows.into_iter().flat_map(bits));
            }
        }
        key
    }

    /// Finds out how large it is, which has to be done first.
    pub(super) fn measure(&mut self) {
        let edges = self.effects.edge_blur.min(5) as i32;
        let blur = self.effects.blur;
        self.softness = (blur::reach(blur.x) + edges, blur::reach(blur.y) + edges);
        let mut together = 0usize;
        let letters = self.letters.iter_mut().map(|letter| {
            letter.area = letter.pen.area(&letter.shape, true);
            together = together.saturating_add(letter.area.size());
            let (x, y) = (letter.x.div_euclid(STEPS), letter.y.div_euclid(STEPS));
            letter.area.moved(x, y).with_room()
        });
        let lines = self.lines.iter().map(|slab| slab.area(self.effects.border));
        let boxes = self.boxes.iter().map(|slab| slab.area(Point::default()));
        let areas = letters.chain(lines.chain(boxes).map(|area| area.with_room()));
        self.area = areas.fold(Area::default(), |all, area| all.union(&area));
        self.is_crowded = self.effects.has_outline
            && self.boxes.is_empty()
            && together / CROWD > self.area.size()
            && (self.letters.iter()).all(|letter| letter.pen.can_surround(&letter.shape));
        if self.is_crowded {
            for letter in &mut self.letters {
                letter.area = letter.pen.area(&letter.shape, false);
            }
        }
        self.pieces = self.cut().unwrap_or_else(|| vec![ENDLESS]);
        self.most = self.whole_cost(View::default());
    }

    /// Cuts a long line that stands at an angle into pieces that are less
    /// empty, if that is worth it.
    fn cut(&self) -> Option<Vec<Area>> {
        let whole = self.area.size();
        let is_simple = !self.is_crowded && self.lines.is_empty() && self.boxes.is_empty();
        if whole < LARGE_RUN || !is_simple {
            return None;
        }
        let areas = self.letters.iter().map(|letter| {
            let (x, y) = (letter.x.div_euclid(STEPS), letter.y.div_euclid(STEPS));
            letter.area.moved(x, y).with_room()
        });
        let areas: Vec<Area> = areas.collect();
        let together = areas.iter().map(Area::size).fold(0, usize::saturating_add);
        if together > whole / 2 {
            return None;
        }
        // Across the direction in which the letters follow each other.
        let ends = [self.letters.first()?, self.letters.last()?];
        let [across, down] =
            [ends.map(|end| end.x), ends.map(|end| end.y)].map(|[a, b]| a.abs_diff(b));
        let (from, to) = if across > down {
            (self.area.x0, self.area.x1)
        } else {
            (self.area.y0, self.area.y1)
        };
        let pieces = |count: i32| -> Vec<Area> {
            let cut = |i: i32| from + ((to - from) as i64 * i64::from(i) / i64::from(count)) as i32;
            let piece = |i: i32| {
                let start = if i == 0 { None } else { Some(cut(i)) };
                let end = if i + 1 == count {
                    None
                } else {
                    Some(cut(i + 1))
                };
                if across > down {
                    Area {
                        x0: start.unwrap_or(ENDLESS.x0),
                        x1: end.unwrap_or(ENDLESS.x1),
                        ..ENDLESS
                    }
                } else {
                    Area {
                        y0: start.unwrap_or(ENDLESS.y0),
                        y1: end.unwrap_or(ENDLESS.y1),
                        ..ENDLESS
                    }
                }
            };
            (0..count).map(piece).collect()
        };
        let effort = |pieces: &Vec<Area>| {
            let sizes = pieces.iter().map(|piece| {
                let window = self.near(*piece);
                let touched = areas.iter().map(|area| area.intersect(&window));
                touched
                    .fold(Area::default(), |all, area| all.union(&area))
                    .size()
                    + PIECE
            });
            sizes.sum::<usize>()
        };
        let choices = [2, 4, 8, 16].map(pieces);
        let (effort, best) = choices
            .into_iter()
            .map(|pieces| (effort(&pieces), pieces))
            .min_by_key(|(effort, _)| *effort)?;
        (effort < whole / 2).then_some(best)
    }

    /// What has to be made of the run so that everything is right in an area.
    fn near(&self, area: Area) -> Area {
        let (x, y) = self.softness;
        area.grown(x + 1, y + 1).intersect(&self.area)
    }

    /// The part of the run that has to be made, so that everything is right
    /// inside of some limits and one of its pieces. There may be nothing.
    pub(super) fn window(
        &self,
        limits: Area,
        piece: Area,
        shadow: Option<(i32, i32)>,
        whole: usize,
    ) -> Option<Option<Area>> {
        // What is outside can have a shadow inside.
        let (right, down) = shadow.unwrap_or_default();
        let near = |limits: Area| self.near(limits.intersect(&piece));
        let needed = near(limits).union(&near(limits.moved(-right, -down)));
        if needed.is_empty() {
            return None;
        }
        let most = near(ENDLESS);
        let window = if most.size() <= whole { most } else { needed };
        Some((window != self.area).then_some(window))
    }

    /// The masks that are wanted. They still have to be made if nobody needed
    /// them before. The flag says whether nobody has asked for them yet since
    /// the last picture.
    pub(super) fn layers(&self, view: View, now: u64) -> (Later<Layers>, bool) {
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(made) = made.iter_mut().find(|made| made.view == view) {
            let is_first = std::mem::replace(&mut made.used, now) != now;
            return (Arc::clone(&made.layers), is_first);
        }
        let (x, y) = self.softness;
        let size = view.window.unwrap_or(self.area).grown(x, y).size();
        let limit = (MEMORY / (2 * size + 1)).clamp(1, (STEPS * STEPS) as usize);
        if made.len() >= limit {
            // Others may still be using some of them at this moment.
            made.sort_by_key(|made| std::cmp::Reverse(made.used));
            made.retain({
                let mut count = 0;
                move |made| {
                    count += 1;
                    count < limit || made.used == now
                }
            });
        }
        let layers = Later::<Layers>::default();
        made.push(Made {
            view,
            layers: Arc::clone(&layers),
            used: now,
        });
        (layers, true)
    }

    /// The letters that a view needs and that are kept for others, with the
    /// steps in which they start.
    fn kept_letters(&self, view: View) -> impl Iterator<Item = (&Letter, (i32, i32), (i32, i32))> {
        let area = view.window.unwrap_or(self.area);
        self.letters.iter().filter_map(move |letter| {
            let (pixel, step) = letter.start(view);
            let touched = letter.area.moved(pixel.0, pixel.1).intersect(&area);
            let is_kept = !touched.is_empty() && letter.area.size() <= LARGE_LETTER;
            is_kept.then_some((letter, pixel, step))
        })
    }

    /// The masks of letters that are missing before the run can be made.
    pub(super) fn missing_letters(&self, view: View) -> impl Iterator<Item = MissingLetter> {
        self.kept_letters(view).filter_map(|(letter, _, step)| {
            let with_outline = !self.is_crowded;
            let masks = letter.pen.masks(&letter.shape, step, with_outline);
            masks.get().is_none().then(|| MissingLetter {
                pen: Arc::clone(&letter.pen),
                shape: letter.shape.clone(),
                step,
                with_outline,
                effort: 1500 + letter.area.size() / 2 + letter.pen.effort(&letter.shape, 1 << 12),
                masks,
            })
        })
    }

    /// About how many nanoseconds it takes to make the masks from those of
    /// the letters.
    pub(super) fn effort(&self, view: View) -> usize {
        let (x, y) = self.softness;
        let size = view.window.unwrap_or(self.area).grown(x, y).size();
        let is_soft = self.effects.blur != Point::default();
        let edges = size.saturating_mul(self.effects.edge_blur as usize) / 5;
        let outlines = if self.is_crowded { 2 * size } else { 0 };
        size / 4 + if is_soft { size } else { 0 } + edges + outlines
    }

    /// What it takes with all letters, whether they are still missing or not.
    pub(super) fn cost(&self, view: View) -> Cost {
        if view.window.is_some() {
            self.whole_cost(view)
        } else {
            self.most
        }
    }

    fn whole_cost(&self, view: View) -> Cost {
        let window = view.window.unwrap_or(self.area);
        let around = window.width() + window.height();
        // The edge of an outline is twice as long.
        let (masks, edges) = if self.effects.has_outline {
            (2, 3usize)
        } else {
            (1, 1)
        };
        let mut cost = Cost {
            time: self.effort(view),
            ..Cost::default()
        };
        // Most of the area can be empty if the letters are not in a line. Only
        // the part with letters is kept.
        let mut touched = Area::default();
        let mut known = HashSet::new();
        for letter in &self.letters {
            let (pixel, step) = letter.start(view);
            let visible = letter.area.moved(pixel.0, pixel.1).intersect(&window);
            if visible.is_empty() {
                continue;
            }
            touched = touched.union(&visible);
            let is_large = letter.area.size() > LARGE_LETTER;
            let own = (letter.pen.number, letter.shape.number(), step);
            let mut time = 10_000 + masks * visible.size();
            if is_large || known.insert(own) {
                // Small ones are made as a whole.
                let size = if is_large { visible } else { letter.area }.size();
                cost.memory = cost.memory.saturating_add(masks * size);
                let lines = letter.pen.effort(&letter.shape, around);
                time = time.saturating_add(edges.saturating_mul(lines));
            }
            cost.time = cost.time.saturating_add(time);
        }
        if !self.lines.is_empty() || !self.boxes.is_empty() || self.is_crowded {
            touched = window;
        }
        let (x, y) = self.softness;
        // One more is for the shadow, or for an outline without the letters.
        let own = masks + usize::from(self.effects.has_outline || self.effects.shadow != (0, 0));
        let own = own.saturating_mul(touched.grown(x, y).size());
        cost.memory = cost.memory.saturating_add(own);
        cost
    }

    /// Forgets the masks that were not used for the picture with this number.
    fn forget(&self, now: u64) {
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        made.retain(|made| made.used == now);
    }

    /// Makes the masks.
    pub(super) fn make(&self, view: View, tools: &mut Tools) -> Layers {
        let Masks { fill, outline, .. } = self.sharp(view, tools);
        let soften = |mask: &mut Arc<Mask>| {
            if self.effects.blur != Point::default() && !mask.is_empty() {
                *mask = Arc::new(blur::gaussian(
                    mask,
                    self.effects.blur.x,
                    self.effects.blur.y,
                ));
            }
            if self.effects.edge_blur > 0 && !mask.is_empty() {
                *mask = Arc::new(blur::edges(mask, self.effects.edge_blur));
            }
        };
        let mut layers = Layers {
            fill,
            outline: outline.unwrap_or_default(),
            ..Layers::default()
        };
        if self.effects.has_outline {
            soften(&mut layers.outline);
        }
        if !self.effects.has_outline || !self.boxes.is_empty() {
            soften(&mut layers.fill);
        }
        layers
    }

    /// The masks of all letters that a view needs, and where they are.
    fn parts(&self, view: View, tools: &mut Tools) -> Vec<Part<'_>> {
        let with_outline = !self.is_crowded;
        let window = view.window.unwrap_or(self.area);
        let mut parts = Vec::with_capacity(self.letters.len());
        for (letter, pixel, step) in self.kept_letters(view) {
            let masks = letter.pen.masks(&letter.shape, step, with_outline);
            let made =
                masks.get_or_init(|| letter.pen.make(&letter.shape, step, with_outline, tools));
            parts.push(Part {
                letter,
                masks: made.clone(),
                pixel,
            });
        }
        // Those that are too large to be kept.
        for letter in &self.letters {
            let own = letter.area;
            if own.size() <= LARGE_LETTER {
                continue;
            }
            let (pixel, step) = letter.start(view);
            let window = window.moved(-pixel.0, -pixel.1);
            // As a whole it can be drawn in a simpler way.
            let window = (window.intersect(&own) != own).then_some(window);
            let pen = &letter.pen;
            parts.push(Part {
                letter,
                masks: pen.draw(&letter.shape, step, window, with_outline, tools),
                pixel,
            });
        }
        parts
    }

    /// Puts the letters next to each other, without making anything soft.
    fn sharp(&self, view: View, tools: &mut Tools) -> Masks {
        let parts = self.parts(view, tools);
        if let [part] = &parts[..]
            && part.pixel == (0, 0)
            && self.lines.is_empty()
            && self.boxes.is_empty()
            && view.window.is_none()
            && !self.is_crowded
        {
            return part.masks.clone();
        }
        let window = view.window.unwrap_or(self.area);
        let pool = Arc::clone(&tools.canvas.pool);
        let join = |parts: &[(&Mask, (i32, i32))], others: Area| {
            let areas = parts.iter().map(|(mask, (x, y))| mask.area.moved(*x, *y));
            let area = areas.fold(others, |all, area| all.union(&area));
            let mut joined = Mask::new(area.intersect(&window), Some(&pool));
            for (mask, by) in parts {
                joined.add(mask, *by);
            }
            joined
        };
        let step = Point {
            x: f64::from(view.step.0) / f64::from(STEPS),
            y: f64::from(view.step.1) / f64::from(STEPS),
        };
        let around = |slabs: &[Slab], border: Point| {
            let areas = slabs.iter().map(|slab| slab.area(border).with_room());
            areas.fold(Area::default(), |all, area| all.union(&area))
        };

        let fills = parts.iter().map(|part| (&*part.masks.fill, part.pixel));
        let fills: Vec<(&Mask, (i32, i32))> = fills.collect();
        let mut fill = join(&fills, around(&self.lines, Point::default()));
        self.fill_slabs(&mut fill, &self.lines, None, step, tools);
        if !self.effects.has_outline {
            return Masks {
                fill: Arc::new(fill),
                ..Masks::default()
            };
        }

        let (slabs, border) = if self.boxes.is_empty() {
            (&self.lines, self.effects.border)
        } else {
            (&self.boxes, Point::default())
        };
        let mut outline = if self.is_crowded {
            let mut outline = self.surround(window, &parts, view, tools);
            outline.combine(&fill, (0, 0), u8::max);
            outline
        } else {
            let outlines = parts
                .iter()
                .filter_map(|part| Some((&**part.masks.outline.as_ref()?, part.pixel)));
            let outlines: Vec<(&Mask, (i32, i32))> = outlines.collect();
            join(&outlines, around(slabs, border))
        };
        let border = self.boxes.is_empty().then_some(border);
        self.fill_slabs(&mut outline, slabs, border, step, tools);
        Masks {
            fill: Arc::new(fill),
            outline: Some(Arc::new(outline)),
            clockwise: None,
        }
    }

    /// Draws the outlines of all letters at once.
    fn surround(&self, window: Area, parts: &[Part], view: View, tools: &mut Tools) -> Mask {
        let mut around = std::mem::take(&mut tools.around);
        around.iter_mut().for_each(Polygons::clear);
        let is_small = |letter: &Letter| letter.area.size() <= LARGE_LETTER;
        // Both kinds are in the same order as the letters.
        let first_large = parts.partition_point(|part| is_small(part.letter));
        let (small, large) = parts.split_at(first_large);
        let mut kinds = [large, small].map(|parts| parts.iter().peekable());
        for letter in &self.letters {
            // Those outside of the window can still have a part of their
            // outline in it.
            let kind = &mut kinds[usize::from(is_small(letter))];
            let part = kind.next_if(|part| std::ptr::eq(part.letter, letter));
            let clockwise = part.and_then(|part| part.masks.clockwise);
            let at = Point {
                x: f64::from(letter.x + view.step.0) / f64::from(STEPS),
                y: f64::from(letter.y + view.step.1) / f64::from(STEPS),
            };
            letter
                .pen
                .surround(&letter.shape, at, clockwise, &mut around, tools);
        }
        let shapes = [(&around[0], false), (&around[1], true)];
        let depth = around.iter().map(Polygons::lines).sum();
        let canvas = &mut tools.canvas;
        let (mask, _) = canvas.fill(window, &shapes, Point::default(), depth);
        tools.around = around;
        mask
    }

    fn fill_slabs(
        &self,
        mask: &mut Mask,
        slabs: &[Slab],
        border: Option<Point>,
        step: Point,
        tools: &mut Tools,
    ) {
        if slabs.is_empty() {
            return;
        }
        let mut polygons = std::mem::take(&mut tools.polygons);
        polygons.clear();
        for slab in slabs {
            slab.add_to(&mut polygons, border, tools);
        }
        let bounds = polygons.bounds().map(|bounds| bounds.moved(step));
        let area = bounds.map(Area::around).unwrap_or_default();
        let area = area.intersect(&mask.area);
        let shapes = [(&polygons, false)];
        let (slabs, _) = tools.canvas.fill(area, &shapes, step, polygons.len());
        mask.add(&slabs, (0, 0));
        tools.polygons = polygons;
    }
}

/// A letter that has to be drawn.
pub(super) struct MissingLetter {
    pen: Arc<Pen>,
    shape: Shape,
    step: (i32, i32),
    with_outline: bool,
    masks: Later<Masks>,
    /// About how many nanoseconds it takes.
    pub(super) effort: usize,
}

impl MissingLetter {
    /// The same for equal letters only.
    pub(super) fn place(&self) -> *const OnceLock<Masks> {
        Arc::as_ptr(&self.masks)
    }

    pub(super) fn make(&self, tools: &mut Tools) {
        let Self {
            step, with_outline, ..
        } = *self;
        self.masks
            .get_or_init(|| self.pen.make(&self.shape, step, with_outline, tools));
    }
}

impl Layers {
    /// The size of all masks that were made so far.
    pub(super) fn bytes(&self) -> usize {
        let others = self.shadows.iter().chain([&self.rim]);
        let masks = others.filter_map(OnceLock::get);
        let masks = masks.chain([&self.fill, &self.outline]);
        masks.map(|mask| mask.data.len()).sum()
    }

    /// The outline, with or without the letters.
    pub(super) fn outline(&self, with_letters: bool) -> &Arc<Mask> {
        if with_letters {
            return &self.outline;
        }
        self.rim.get_or_init(|| {
            let mut rim = Mask::clone(&self.outline);
            // Where an edge is partly covered by both, half of the letter is
            // taken off, so that no gap shows between them.
            rim.combine(&self.fill, (0, 0), |outline, letter| {
                let rest = outline.wrapping_sub(letter / 2);
                if outline > letter { rest } else { 0 }
            });
            Arc::new(rim)
        })
    }

    /// The shadow of the outline, with or without the letters. Without an
    /// outline it is that of the letters. It still has to be moved by whole
    /// pixels.
    pub(super) fn shadow(&self, run: &Run, with_letters: bool) -> &Arc<Mask> {
        let (right, down) = run.effects.shadow;
        let source = if run.effects.has_outline {
            self.outline(with_letters)
        } else {
            &self.fill
        };
        if (right, down) == (0, 0) {
            return source;
        }
        let shadow = &self.shadows[usize::from(with_letters)];
        shadow.get_or_init(|| Arc::new(source.shifted(right, down)))
    }
}

/// The pens and runs that are in use, and those that might be needed again.
#[derive(Debug, Default)]
pub(super) struct Store {
    pens: HashMap<Vec<u64>, Entry<Pen>>,
    runs: HashMap<Vec<u64>, Entry<Run>>,
    count: u32,
    /// The number of the picture.
    now: u64,
    /// Whether anything was asked for since the last time it was tidied up.
    was_used: bool,
    /// The bytes of the masks of all letters.
    letters: usize,
    /// About how many bytes the masks of runs have that were made since old
    /// ones were forgotten.
    added: usize,
    /// The memory of all masks.
    pub(super) pool: Arc<Pool>,
}

#[derive(Debug)]
struct Entry<T> {
    value: Arc<T>,
    born: u64,
    used: u64,
}

impl Store {
    pub(super) fn now(&self) -> u64 {
        self.now
    }

    pub(super) fn pen(&mut self, manner: Manner) -> Arc<Pen> {
        self.was_used = true;
        let now = self.now;
        let entry = self.pens.entry(manner.key()).or_insert_with(|| {
            self.count = self.count.wrapping_add(1);
            Entry {
                value: Arc::new(Pen::new(self.count, manner)),
                born: now,
                used: now,
            }
        });
        entry.used = now;
        Arc::clone(&entry.value)
    }

    pub(super) fn run(&mut self, mut run: Run) -> Arc<Run> {
        self.was_used = true;
        let now = self.now;
        let entry = self.runs.entry(run.key()).or_insert_with(|| {
            run.measure();
            Entry {
                value: Arc::new(run),
                born: now,
                used: now,
            }
        });
        entry.used = now;
        Arc::clone(&entry.value)
    }

    /// Starts with the next picture. What is not needed any more is thrown
    /// away, except for letters that were useful for a while.
    pub(super) fn next(&mut self, limit: usize) {
        let now = self.now;
        self.now += 1;
        self.pool.next();
        if !std::mem::take(&mut self.was_used) {
            return;
        }
        fn is_used<T>(entry: &Entry<T>, now: u64) -> bool {
            entry.used == now || Arc::strong_count(&entry.value) > 1
        }
        self.runs.retain(|_, run| is_used(run, now));
        let bytes = |pens: &HashMap<Vec<u64>, Entry<Pen>>| -> usize {
            pens.values().map(|pen| pen.value.bytes()).sum()
        };
        let all = bytes(&self.pens);
        self.pens
            .retain(|_, pen| is_used(pen, now) || (all <= limit && now > pen.born + 1));
        // What moves needs others for each picture.
        self.letters = bytes(&self.pens);
        if self.letters > limit.saturating_mul(8) {
            self.pens.values().for_each(|pen| pen.value.forget());
            self.letters = 0;
        }
        if self.added > limit.saturating_mul(8) {
            self.runs.values().for_each(|run| run.value.forget(now));
            self.added = 0;
        }
    }

    /// The bytes of the masks of all letters.
    pub(super) fn letters(&self) -> usize {
        self.letters
    }

    /// Notes that a run gets new masks of about this many bytes.
    pub(super) fn add(&mut self, bytes: usize) {
        self.was_used = true;
        self.added = self.added.saturating_add(bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::super::event::Drawing;
    use super::*;
    use crate::drawing::DrawCommand;
    use crate::path::Path;

    fn point(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    /// Blocks of 40 by 40 pixels, each with its own place.
    fn blocks(store: &mut Store, effects: Effects, places: &[(i32, i32)]) -> Arc<Run> {
        let corners = [(0.0, 0.0), (40.0, 0.0), (40.0, 40.0), (0.0, 40.0)];
        let corners = corners.map(|(x, y)| point(x, y));
        let [first, rest @ ..] = corners;
        let commands: Vec<DrawCommand> = [DrawCommand::Move(first)]
            .into_iter()
            .chain(rest.map(DrawCommand::Line))
            .collect();
        let path = Path::from_drawing(&commands);
        let drawing = Arc::new(Drawing {
            number: 1,
            length: path.length(),
            path,
            bounds: Bounds::around(corners).unwrap(),
        });
        let pen = store.pen(Manner {
            font: None,
            scale: point(1.0, 1.0),
            slant: 0.0,
            lies_down: false,
            bolder: Point::default(),
            border: effects.border,
            local: None,
        });
        let mut run = Run::new(effects);
        run.letters.extend(places.iter().map(|(x, y)| Letter {
            pen: Arc::clone(&pen),
            shape: Shape::Drawing(Arc::clone(&drawing)),
            x: x * STEPS + 3,
            y: y * STEPS,
            area: Area::default(),
        }));
        store.run(run)
    }

    #[test]
    fn pieces_look_like_the_whole() {
        let mut store = Store::default();
        let mut tools = Tools::new(&store.pool);
        let effects = Effects {
            border: point(3.0, 3.0),
            has_outline: true,
            blur: point(1.5, 1.5),
            edge_blur: 1,
            shadow: (0, 0),
        };
        for (right, down) in [(41, 17), (17, 41), (-30, 30)] {
            let places: Vec<(i32, i32)> = (0..24).map(|i| (right * i, down * i)).collect();
            let run = blocks(&mut store, effects, &places);
            let whole = run.make(View::default(), &mut tools);
            assert!(run.pieces.len() > 2);
            let mut size = 0;
            for piece in &run.pieces {
                let window = run.window(ENDLESS, *piece, None, usize::MAX).unwrap();
                let view = View {
                    window,
                    ..View::default()
                };
                let layers = run.make(view, &mut tools);
                let pairs = [
                    (&layers.fill, &whole.fill),
                    (&layers.outline, &whole.outline),
                ];
                for (part, whole) in pairs {
                    let area = whole.area.intersect(piece);
                    let inside = area.intersect(&part.area);
                    assert!(part.rows(inside).eq(whole.rows(inside)));
                    let sum = |rows: &mut dyn Iterator<Item = &[u8]>| -> u64 {
                        rows.flatten().map(|v| u64::from(*v)).sum()
                    };
                    let all = sum(&mut whole.rows(area));
                    assert!(all > 0);
                    assert_eq!(sum(&mut part.rows(inside)), all);
                }
                size += layers.outline.area.size();
            }
            assert!(size < whole.outline.area.size() / 2);
        }
    }

    #[test]
    fn only_long_lines_at_an_angle_are_cut() {
        let mut store = Store::default();
        let effects = Effects::default();
        let mut pieces = |(right, down): (i32, i32), count: i32| {
            let places: Vec<(i32, i32)> = (0..count).map(|i| (right * i, down * i)).collect();
            blocks(&mut store, effects, &places).pieces.len()
        };
        assert_eq!(pieces((41, 0), 100), 1);
        assert_eq!(pieces((0, 41), 100), 1);
        assert_eq!(pieces((41, 41), 5), 1);
        assert!(pieces((41, 41), 20) > 1);
    }
}
