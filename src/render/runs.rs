//! Letters that are drawn together, with everything around them: outline,
//! boxes, lines, blur and shadow.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::glyphs::{Later, Manner, Masks, Pen, STEPS, Shape, Tools, bits};
use super::project::Local;
use crate::blur;
use crate::drawing::Point;
use crate::path::{Bounds, Polygons, offset};
use crate::raster::{Area, Mask};

/// A letter that has more pixels than this is not kept for others.
const LARGE_LETTER: usize = 1 << 20;

/// How much memory a run may use to be ready for other steps of a pixel.
const MEMORY: usize = 1 << 21;

/// A shadow is moved in steps of this part of a pixel.
const SHADOW_STEPS: f64 = 64.0;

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
    area: Area,
    made: Mutex<Vec<Made>>,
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
    pub(super) shadow: Point,
}

/// A letter in steps of a part of a pixel.
#[derive(Clone, Debug)]
pub(super) struct Letter {
    pub(super) pen: Arc<Pen>,
    pub(super) shape: Shape,
    pub(super) x: i32,
    pub(super) y: i32,
    /// The pixels that it can touch, from its own start.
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// Moves something by a number of pixels, of which only the part after the
/// point is left to do.
fn split(shadow: Point) -> ((i32, i32), (u16, u16)) {
    let steps = [shadow.x, shadow.y].map(|v| (v * SHADOW_STEPS).round() as i32);
    let [x, y] = steps.map(|v| (v >> 6, (v & 63) as u16));
    ((x.0, y.0), (x.1, y.1))
}

impl Slab {
    fn add_to(&self, out: &mut Polygons, border: Option<Point>, tools: &mut Tools) {
        let [mut one, mut other] = std::mem::take(&mut tools.sides);
        one.clear();
        one.rect(self.min, self.max);
        let mut result = &one;
        if let Some(border) = border {
            other.clear();
            offset(&one, border, true, &mut other);
            result = &other;
        }
        out.extend(result, |p| self.place(p));
        tools.sides = [one, other];
    }

    fn place(&self, p: Point) -> Point {
        let p = self.local.map_or(p, |local| local.apply(p));
        Point {
            x: p.x + self.at.x,
            y: p.y + self.at.y,
        }
    }

    fn area(&self, border: Point) -> Area {
        let (x0, x1) = (self.min.x - border.x, self.max.x + border.x);
        let (y0, y1) = (self.min.y - border.y, self.max.y + border.y);
        let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        let corners = corners.map(|(x, y)| self.place(Point { x, y }));
        let area = Bounds::around(corners).map(Area::around);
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
        let (_, (right, down)) = split(self.effects.shadow);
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
                key.extend(bits([local.closest]));
            }
        }
        key
    }

    /// Finds out how large it is, which has to be done first.
    pub(super) fn measure(&mut self) {
        let letters = self.letters.iter_mut().map(|letter| {
            letter.area = letter.pen.area(&letter.shape);
            let (x, y) = (letter.x.div_euclid(STEPS), letter.y.div_euclid(STEPS));
            letter.area.moved(x, y).with_room()
        });
        let lines = self.lines.iter().map(|slab| slab.area(self.effects.border));
        let boxes = self.boxes.iter().map(|slab| slab.area(Point::default()));
        let areas = letters.chain(lines.chain(boxes).map(|area| area.with_room()));
        self.area = areas.fold(Area::default(), |all, area| all.union(&area));
    }

    /// How far it reaches beyond its area because it is soft.
    fn softness(&self) -> (i32, i32) {
        let edges = self.effects.edge_blur.min(5) as i32;
        (
            blur::reach(self.effects.blur.x) + edges,
            blur::reach(self.effects.blur.y) + edges,
        )
    }

    /// The part of the run that has to be made, so that everything is right
    /// inside of some limits. There may be nothing at all.
    pub(super) fn window(&self, limits: Area, whole: usize) -> Option<Option<Area>> {
        let (x, y) = self.softness();
        // What is just outside can have a shadow inside.
        let (shadow, _) = split(self.effects.shadow);
        let around = limits
            .union(&limits.moved(-shadow.0, -shadow.1))
            .grown(x + 1, y + 1);
        let needed = around.intersect(&self.area);
        if needed.is_empty() {
            return None;
        }
        let is_small = self.area.size() <= whole || needed == self.area;
        Some((!is_small).then_some(needed))
    }

    /// The masks that are wanted. They still have to be made if nobody needed
    /// them before.
    pub(super) fn layers(&self, view: View, now: u64) -> Later<Layers> {
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(made) = made.iter_mut().find(|made| made.view == view) {
            made.used = now;
            return Arc::clone(&made.layers);
        }
        let (x, y) = self.softness();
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
        layers
    }

    /// The letters that a view needs and that are kept for others, with the
    /// steps in which they start.
    fn kept_letters(&self, view: View) -> impl Iterator<Item = (&Letter, (i32, i32), (i32, i32))> {
        let area = view.window.unwrap_or(self.area);
        self.letters.iter().filter_map(move |letter| {
            let (x, y) = (letter.x + view.step.0, letter.y + view.step.1);
            let pixel = (x.div_euclid(STEPS), y.div_euclid(STEPS));
            let step = (x.rem_euclid(STEPS), y.rem_euclid(STEPS));
            let touched = letter.area.moved(pixel.0, pixel.1).intersect(&area);
            let is_kept = !touched.is_empty() && letter.area.size() <= LARGE_LETTER;
            is_kept.then_some((letter, pixel, step))
        })
    }

    /// The masks of letters that are missing before the run can be made.
    pub(super) fn missing_letters(&self, view: View) -> Vec<MissingLetter> {
        let letters = self.kept_letters(view).filter_map(|(letter, _, step)| {
            let masks = letter.pen.masks(&letter.shape, step);
            masks.get().is_none().then(|| MissingLetter {
                pen: Arc::clone(&letter.pen),
                shape: letter.shape.clone(),
                step,
                masks,
            })
        });
        letters.collect()
    }

    /// Makes the masks.
    pub(super) fn make(&self, view: View, tools: &mut Tools) -> Layers {
        let Masks { fill, outline } = self.sharp(view, tools);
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

    /// Puts the letters next to each other, without making anything soft.
    fn sharp(&self, view: View, tools: &mut Tools) -> Masks {
        let has_slabs = !self.lines.is_empty() || !self.boxes.is_empty();
        let make = |letter: &Letter, step: (i32, i32), tools: &mut Tools| {
            let masks = letter.pen.masks(&letter.shape, step);
            let made = masks.get_or_init(|| letter.pen.make(&letter.shape, step, tools));
            made.clone()
        };
        let mut parts: Vec<(Masks, (i32, i32))> = Vec::with_capacity(self.letters.len());
        parts.extend(
            self.kept_letters(view)
                .map(|(letter, pixel, step)| (make(letter, step, tools), pixel)),
        );
        // Those that are too large to be kept.
        let window = view.window.unwrap_or(self.area);
        for letter in &self.letters {
            let own = letter.area;
            if own.size() <= LARGE_LETTER {
                continue;
            }
            let (x, y) = (letter.x + view.step.0, letter.y + view.step.1);
            let pixel = (x.div_euclid(STEPS), y.div_euclid(STEPS));
            let step = (x.rem_euclid(STEPS), y.rem_euclid(STEPS));
            let window = window.moved(-pixel.0, -pixel.1);
            // As a whole it can be drawn in a simpler way.
            let window = (window.intersect(&own) != own).then_some(window);
            let masks = letter.pen.draw(&letter.shape, step, window, tools);
            parts.push((masks, pixel));
        }
        if let [(masks, (0, 0))] = &parts[..]
            && !has_slabs
            && view.window.is_none()
        {
            return masks.clone();
        }

        let mut result = Masks::default();
        let around = |area: Area, by: (i32, i32)| area.moved(by.0, by.1);
        let areas = parts.iter().map(|(masks, by)| around(masks.fill.area, *by));
        let fill = areas.fold(Area::default(), |all, area| all.union(&area));
        let lines = self.lines.iter().map(|slab| slab.area(Point::default()));
        let lines = lines.map(|area| area.with_room());
        let fill = lines.fold(fill, |all, area| all.union(&area));
        let mut mask = Mask::new(fill.intersect(&window));
        for (masks, by) in &parts {
            mask.add(&masks.fill, *by);
        }
        let step = Point {
            x: f64::from(view.step.0) / f64::from(STEPS),
            y: f64::from(view.step.1) / f64::from(STEPS),
        };
        self.fill_slabs(&mut mask, &self.lines, None, step, tools);
        result.fill = Arc::new(mask);
        if !self.effects.has_outline {
            return result;
        }

        let areas = parts.iter().filter_map(|(masks, by)| {
            let outline = masks.outline.as_ref()?;
            Some(around(outline.area, *by))
        });
        let outline = areas.fold(Area::default(), |all, area| all.union(&area));
        let lines = self.lines.iter().map(|slab| slab.area(self.effects.border));
        let boxes = self.boxes.iter().map(|slab| slab.area(Point::default()));
        let slabs = lines.chain(boxes).map(|area| area.with_room());
        let outline = slabs.fold(outline, |all, area| all.union(&area));
        let mut mask = Mask::new(outline.intersect(&window));
        for (masks, by) in &parts {
            if let Some(outline) = &masks.outline {
                mask.add(outline, *by);
            }
        }
        if self.boxes.is_empty() {
            self.fill_slabs(
                &mut mask,
                &self.lines,
                Some(self.effects.border),
                step,
                tools,
            );
        } else {
            self.fill_slabs(&mut mask, &self.boxes, None, step, tools);
        }
        result.outline = Some(Arc::new(mask));
        result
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
        let shapes = [(&polygons, false)];
        tools.canvas.fill(mask, &shapes, step, polygons.len());
        tools.polygons = polygons;
    }
}

/// A letter that has to be drawn.
pub(super) struct MissingLetter {
    pen: Arc<Pen>,
    shape: Shape,
    step: (i32, i32),
    masks: Later<Masks>,
}

impl MissingLetter {
    pub(super) fn make(&self, tools: &mut Tools) {
        self.masks
            .get_or_init(|| self.pen.make(&self.shape, self.step, tools));
    }
}

impl Layers {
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

    /// The shadow of the outline, with or without the letters, and how far it
    /// has to be moved. Without an outline it is that of the letters.
    pub(super) fn shadow(&self, run: &Run, with_letters: bool) -> (&Arc<Mask>, (i32, i32)) {
        let (whole, (right, down)) = split(run.effects.shadow);
        let source = if run.effects.has_outline {
            self.outline(with_letters)
        } else {
            &self.fill
        };
        if (right, down) == (0, 0) {
            return (source, whole);
        }
        let shadow = &self.shadows[usize::from(with_letters)];
        let shadow = shadow.get_or_init(|| Arc::new(source.shifted(right, down)));
        (shadow, whole)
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
        if !std::mem::take(&mut self.was_used) {
            return;
        }
        fn is_used<T>(entry: &Entry<T>, now: u64) -> bool {
            entry.used == now || Arc::strong_count(&entry.value) > 1
        }
        self.runs.retain(|_, run| is_used(run, now));
        let bytes: usize = self.pens.values().map(|pen| pen.value.bytes()).sum();
        self.pens
            .retain(|_, pen| is_used(pen, now) || (bytes <= limit && now > pen.born + 1));
    }
}
