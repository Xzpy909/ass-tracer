//! What is remembered about an event while it is visible, so that only what
//! changes from one moment to the next has to be worked out again.

use std::sync::{Arc, OnceLock};

use super::event::{Format, Look, Moment, Program, Symbol, faded};
use super::glyphs::{Later, Manner, Pen, STEPS, Shape, Tools, lines_effort};
use super::layout::{Arrangement, Place};
use super::paint::{Layer, without};
use super::project::{Local, PRECISION, Turn, rounded};
use super::runs::{
    Cost, Effects, Layers, Letter, MissingLetter, Run, Slab, Store, View, split_shadow,
};
use super::scale::Scale;
use super::text::{Shaped, has_same_glyphs};
use crate::blur;
use crate::color::{Color, Conversion, Rgb};
use crate::drawing::Point;
use crate::font::FontSet;
use crate::path::Bounds;
use crate::raster::{Area, Mask};
use crate::script::{BorderStyle, Event, Script};
use crate::tags::{KaraokeKind, Paint};

/// The standard deviation of `\blur1` in pixels: 2 / sqrt(ln(256)).
const BLUR_SCALE: f64 = 0.849_321_800_288_019;

/// Letters larger than this many pixels are left out. They take long to draw
/// and are the result of a mistake or of a broken font.
const MAX_SIZE: f64 = 32768.0;

/// Shapes to clip with are made a little larger than needed if the text moves.
const SPARE: i32 = 64;

/// About how many pixels are painted in a nanosecond.
const PAINTED: usize = 2;

/// What all events have in common.
pub(super) struct Shared<'a> {
    pub(super) script: &'a Script,
    pub(super) fonts: &'a mut FontSet,
    pub(super) store: &'a mut Store,
    /// For events that are exactly placed, and for the others.
    pub(super) scales: [Scale; 2],
    pub(super) screen: Area,
    /// About how many nanoseconds one event may take.
    pub(super) limit: usize,
    /// What is left for all events of the picture.
    pub(super) left: Left,
    /// What to do with colours before they are painted.
    pub(super) colors: Option<Conversion>,
}

/// How much can still be done for a picture. Times are in nanoseconds.
#[derive(Clone, Copy, Debug)]
pub(super) struct Left {
    /// For choosing the letters.
    pub(super) shaping: usize,
    /// For making masks.
    pub(super) drawing: usize,
    /// For putting them into the picture.
    pub(super) painting: usize,
    /// The bytes of all masks.
    pub(super) memory: usize,
}

impl Left {
    /// Uses up some painting and memory, if there is enough of both. If not,
    /// nothing comes after it.
    fn take(&mut self, painting: usize, memory: usize) -> bool {
        let is_enough = self.painting >= painting && self.memory >= memory;
        if is_enough {
            self.painting -= painting;
            self.memory -= memory;
        } else {
            (self.painting, self.memory) = (0, 0);
        }
        is_enough
    }
}

impl Shared<'_> {
    /// Makes a colour more transparent, and turns that into how opaque it is.
    fn faded(&self, color: Color, fade: i32) -> (Rgb, u8) {
        let rgb = color.rgb;
        let rgb = self.colors.map_or(rgb, |colors| colors.apply(rgb));
        (rgb, 255 - faded(color.alpha, fade))
    }
}

/// An event that is visible.
#[derive(Debug)]
pub(super) struct Kept {
    /// Where the event is in the script.
    pub(super) index: usize,
    pub(super) event: Event,
    program: Program,
    /// How it looks now, and how it looked before.
    moment: Moment,
    before: Moment,
    shaped: Shaped,
    arrangement: Arrangement,
    /// Its own place, and by how much it was moved to avoid others.
    place: Place,
    shift: i32,
    /// Where it was put to avoid others. It stays there while it is visible.
    pub(super) home: Option<Area>,
    runs: Vec<KeptRun>,
    /// Whether it might take too long to make all runs.
    is_heavy: bool,
    /// What it took of [`Left::painting`] and [`Left::memory`].
    painting: usize,
    memory: usize,
    /// The part of the memory that is not for runs.
    others: usize,
    /// Whether some of it has to wait for the next picture, because there was
    /// too much to do.
    is_waiting: bool,
    /// The same for the letters.
    is_unfinished: bool,
    clip: Option<ClipMask>,
    event_box: Arc<Mask>,
    pub(super) layers: Vec<Layer>,
    /// Those of the last picture.
    pub(super) old_layers: Vec<Layer>,
    stale: Stale,
}

/// What has to be made again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Stale {
    Nothing,
    /// Only where the runs are, and which colours they have.
    Layers,
    Runs,
    Everything,
}

/// A run and where it is.
#[derive(Debug)]
struct KeptRun {
    run: Arc<Run>,
    /// The index of the run in the arrangement.
    index: usize,
    /// Where the first letter starts, from where the event does.
    first: Point,
    ascent: f64,
    turn: Option<Turn>,
    /// The left edge of its letters, from the start of the first one.
    left: f64,
    /// By how many whole pixels its shadow is moved, if it has one.
    shadow: Option<(i32, i32)>,
    /// Where it starts on the screen.
    start: Point,
    pixel: (i32, i32),
    /// The masks of those of its pieces that are visible.
    layers: Vec<Piece>,
}

/// The masks of a piece of a run.
#[derive(Debug)]
struct Piece {
    area: Area,
    layers: Later<Layers>,
    /// Whether this is the event whose memory they count for. Others can use
    /// them as well.
    is_own: bool,
}

/// Masks of a run that somebody has to make.
pub(super) struct Job {
    run: Arc<Run>,
    view: View,
    layers: Later<Layers>,
}

impl Job {
    /// The same for equal masks only.
    pub(super) fn place(&self) -> *const OnceLock<Layers> {
        Arc::as_ptr(&self.layers)
    }

    pub(super) fn missing_letters(&self) -> impl Iterator<Item = MissingLetter> {
        self.run.missing_letters(self.view)
    }

    /// About how many nanoseconds it takes, without the letters.
    pub(super) fn effort(&self) -> usize {
        self.run.effort(self.view)
    }

    pub(super) fn make(&self, tools: &mut Tools) {
        self.layers.get_or_init(|| self.run.make(self.view, tools));
    }
}

/// The mask of a clip with a drawing.
#[derive(Debug)]
struct ClipMask {
    mask: Arc<Mask>,
    /// It is right only in here.
    limits: Area,
}

/// How far karaoke has come in a run.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Progress {
    Before,
    /// Up to this part of its width.
    Inside(f64),
    After,
}

impl Kept {
    pub(super) fn new(index: usize, event: &Event, program: Program) -> Self {
        Self {
            index,
            event: event.clone(),
            program,
            moment: Moment::default(),
            before: Moment::default(),
            shaped: Shaped::default(),
            arrangement: Arrangement::default(),
            place: Place::default(),
            shift: 0,
            home: None,
            runs: Vec::new(),
            is_heavy: false,
            painting: 0,
            memory: 0,
            others: 0,
            is_waiting: false,
            is_unfinished: false,
            clip: None,
            event_box: Arc::default(),
            layers: Vec::new(),
            old_layers: Vec::new(),
            stale: Stale::Everything,
        }
    }

    fn scale(&self, shared: &Shared) -> Scale {
        shared.scales[usize::from(!self.program.is_placed)]
    }

    /// Finds out how the event looks at a time, and where it is.
    pub(super) fn update(&mut self, shared: &mut Shared, time: i64) {
        if self.stale == Stale::Nothing && self.program.is_still() {
            return;
        }
        let scale = self.scale(shared);
        let time = (time - self.event.start) as f64;
        std::mem::swap(&mut self.moment, &mut self.before);
        self.program.at(time, &mut self.moment);
        let (new, old) = (&self.moment.formats, &self.before.formats);
        let is_first = self.stale == Stale::Everything;
        let looks = |formats: &[(Format, usize)]| -> Vec<Look> {
            formats.iter().map(|(format, _)| format.look).collect()
        };
        if is_first || !has_same_glyphs(new, old) {
            let kerning = shared.script.info.kerning.unwrap_or(false);
            let limit = shared.limit.min(shared.left.shaping);
            let mut left = limit;
            self.shaped = Shaped::new(&self.program, new, shared.fonts, kerning, &mut left);
            shared.left.shaping -= limit - left;
            self.is_unfinished = left == 0 && limit < shared.limit;
            self.stale = Stale::Everything;
        } else if looks(new) != looks(old) {
            self.stale = Stale::Everything;
        }
        if self.stale == Stale::Everything {
            self.arrangement =
                Arrangement::new(&self.program, &self.shaped, new, shared.fonts, scale);
            self.stale = Stale::Runs;
        }
        let place = self
            .arrangement
            .place(&self.program, &self.moment, scale, time);
        if !is_first && self.moves_in_space(&place) {
            self.stale = Stale::Runs;
        }
        self.place = place;
        self.stale = self.stale.max(Stale::Layers);
    }

    /// Whether a movement changes how the text looks, because it is turned
    /// around another point than before.
    fn moves_in_space(&self, place: &Place) -> bool {
        let offset = |place: &Place| {
            (
                place.start.x - place.center.x,
                place.start.y - place.center.y,
            )
        };
        let is_deep = |run: &KeptRun| run.turn.as_ref().is_some_and(|turn| !turn.is_flat());
        offset(place) != offset(&self.place) && self.runs.iter().any(is_deep)
    }

    /// The space that the event takes up, if it can be moved to make room for
    /// others.
    pub(super) fn movable_area(&self) -> Option<Area> {
        let is_movable = self.program.movable && !self.place.area.is_empty();
        is_movable.then_some(self.place.area)
    }

    /// Whether it moves up to avoid others, rather than down.
    pub(super) fn moves_up(&self) -> bool {
        self.program.alignment <= 3
    }

    /// Moves it away from its own place.
    pub(super) fn shift(&mut self, by: i32) {
        if self.shift != by {
            self.shift = by;
            self.stale = self.stale.max(Stale::Layers);
        }
    }

    /// Takes what is needed to show the event again as it was.
    pub(super) fn stay(&self, left: &mut Left) {
        if self.stale == Stale::Nothing {
            left.take(self.painting, self.memory);
        }
    }

    /// Finds out which masks are needed. Those that are missing become jobs.
    pub(super) fn prepare(&mut self, shared: &mut Shared, jobs: &mut Vec<Job>) {
        if self.stale == Stale::Nothing {
            return;
        }
        let scale = self.scale(shared);
        let mut place = self.place;
        place.shift(self.shift);
        if self.stale >= Stale::Runs {
            self.find_runs(shared, scale, &place);
        }
        let limits = self.pieces(scale, &place);
        let limits = limits.into_iter().fold(Area::default(), |a, b| a.union(&b));
        let now = shared.store.now();
        let mut effort = self.clip_effort(shared.screen, scale);
        let mut left = shared.left;
        // The shape to clip with, and the box behind everything.
        let has_clip = self.program.shape_clip.is_some();
        let has_box = self.moment.event_box.is_some();
        let (mut own, mut clipped_all) = (0, 0);
        if has_clip {
            own += self.clip_area(scale).intersect(&shared.screen).size();
            left.drawing = left.drawing.saturating_sub(effort);
        }
        if has_box {
            own += place.area.intersect(&shared.screen).size();
        }
        self.is_waiting = !left.take(own / PAINTED, own);
        for kept in &mut self.runs {
            let look = &self.moment.formats[self.arrangement.runs[kept.index].format]
                .0
                .look;
            let first = Point {
                x: place.start.x + kept.first.x,
                y: place.start.y + kept.first.y,
            };
            kept.start = match &kept.turn {
                None => Point {
                    x: first.x * scale.aspect,
                    y: first.y,
                },
                Some(turn) => {
                    let center = center(look, scale, &place);
                    let (at, _) = turn.place(minus(first, center), kept.ascent);
                    Point {
                        x: center.x * scale.aspect + at.x,
                        y: center.y + at.y,
                    }
                }
            };
            let [x, y] = [kept.start.x, kept.start.y].map(steps);
            kept.pixel = (x.div_euclid(STEPS), y.div_euclid(STEPS));
            let step = (x.rem_euclid(STEPS), y.rem_euclid(STEPS));
            let from_start = |area: Area| area.moved(-kept.pixel.0, -kept.pixel.1);
            // Whether it is visible depends on the clip, but not which part of
            // it is made, so that others can use it as well.
            let whole = (2 * shared.screen.size()).max(1 << 20);
            kept.layers.clear();
            for piece in &kept.run.pieces {
                let window = |limits: Area| {
                    let limits = from_start(limits);
                    kept.run.window(limits, *piece, kept.shadow, whole)
                };
                let Some(visible) = window(limits) else {
                    continue;
                };
                if self.is_waiting {
                    break;
                }
                let Some(window) = window(shared.screen) else {
                    continue;
                };
                let view = View { step, window };
                if self.is_heavy {
                    effort = effort.saturating_add(kept.run.cost(view).time);
                }
                if effort > shared.limit {
                    break;
                }
                let (layers, is_first) = kept.run.layers(view, now);
                let is_missing = layers.get().is_none();
                let cost = match layers.get() {
                    _ if !is_first => Cost::default(),
                    None => kept.run.cost(view),
                    Some(layers) => Cost {
                        time: 0,
                        memory: layers.bytes(),
                    },
                };
                let visible = visible.unwrap_or(kept.run.area).size();
                let visible = visible.min(shared.screen.size());
                let has_outline = kept.run.effects.has_outline;
                let count = 1 + usize::from(has_outline) + usize::from(kept.shadow.is_some());
                let clipped = if has_clip { count * visible } else { 0 };
                let has_time = !is_missing || left.drawing > cost.time;
                if !has_time {
                    left.drawing = 0;
                }
                clipped_all += clipped;
                let memory = cost.memory.saturating_add(clipped);
                if !has_time || !left.take(count * visible / PAINTED, memory) {
                    self.is_waiting = true;
                    break;
                }
                if is_missing {
                    left.drawing -= cost.time;
                    shared.store.add(cost.memory);
                    jobs.push(Job {
                        run: Arc::clone(&kept.run),
                        view,
                        layers: Arc::clone(&layers),
                    });
                }
                kept.layers.push(Piece {
                    area: *piece,
                    layers,
                    is_own: is_first,
                });
            }
        }
        self.others = own + clipped_all;
        self.painting = shared.left.painting - left.painting;
        self.memory = shared.left.memory - left.memory;
        shared.left = left;
    }

    /// The rectangle around the drawing to clip with.
    fn clip_area(&self, scale: Scale) -> Area {
        let bounds = self
            .program
            .shape_clip
            .as_ref()
            .and_then(|clip| clip.bounds);
        let corners = bounds.map(|Bounds { min, max }| [min, max]);
        let place = |p: Point| Point {
            x: scale.column(p.x),
            y: scale.down(p.y),
        };
        let bounds = corners.and_then(|corners| Bounds::around(corners.map(place)));
        bounds.map(Area::around).unwrap_or_default()
    }

    /// About how many nanoseconds it takes to clip with a drawing.
    fn clip_effort(&self, screen: Area, scale: Scale) -> usize {
        self.program.shape_clip.as_ref().map_or(0, |clip| {
            let longest = screen.width() + screen.height();
            lines_effort(&clip.path, clip.length, scale.unit(), longest)
        })
    }

    /// Turns the arrangement into runs that can be drawn.
    fn find_runs(&mut self, shared: &mut Shared, scale: Scale, place: &Place) {
        let builder = Builder {
            program: &self.program,
            shaped: &self.shaped,
            arrangement: &self.arrangement,
            fonts: shared.fonts,
            scale,
            place,
        };
        self.runs.clear();
        for (index, run) in self.arrangement.runs.iter().enumerate() {
            let look = &self.moment.formats[run.format].0.look;
            self.runs.extend(builder.build(index, look, shared.store));
        }
        let efforts = self.runs.iter().map(|kept| kept.run.most.time);
        let clip = self.clip_effort(shared.screen, scale);
        self.is_heavy = efforts.fold(clip, usize::saturating_add) > shared.limit;
    }

    /// The parts of the screen where the event can be seen.
    fn pieces(&self, scale: Scale, place: &Place) -> [Area; 4] {
        let mut limits = scale.visible;
        let mut hole = Area::default();
        if let Some(clip) = self.moment.clip {
            let [x0, y0, x1, y1] = clip.rect;
            let column = |x: f64| scale.column(x).round() as i32;
            let row = |y: f64| scale.down(y).round() as i32;
            let rect = Area {
                x0: column(x0),
                y0: row(y0),
                x1: column(x1),
                y1: row(y1),
            };
            if clip.inverse {
                hole = rect;
            } else {
                limits = limits.intersect(&rect);
            }
        }
        if let Some((top, bottom)) = place.rows {
            limits.y0 = limits.y0.max(top);
            limits.y1 = limits.y1.min(bottom);
        }
        without(limits, hole)
    }

    /// Finds out what to paint, from back to front. All masks have to be there
    /// by now. Returns whether anything may have changed.
    pub(super) fn draw(&mut self, shared: &Shared, time: i64, tools: &mut Tools) -> bool {
        if self.stale == Stale::Nothing {
            return false;
        }
        self.stale = if self.is_unfinished {
            Stale::Everything
        } else if self.is_waiting {
            Stale::Layers
        } else {
            Stale::Nothing
        };
        let scale = self.scale(shared);
        let time = (time - self.event.start) as f64;
        let mut place = self.place;
        place.shift(self.shift);
        let pieces = self.pieces(scale, &place);
        let has_hole = self.moment.clip.is_some_and(|clip| clip.inverse);
        let pieces = &pieces[..if has_hole { 4 } else { 1 }];

        std::mem::swap(&mut self.layers, &mut self.old_layers);
        let mut layers = std::mem::take(&mut self.layers);
        layers.clear();
        let fade = self.moment.fade;
        let mut paint = |mask: &Arc<Mask>, at: (i32, i32), limits: Area, color: Color| {
            let (color, opacity) = shared.faded(color, fade);
            let own = mask.area.moved(at.0, at.1).intersect(&limits);
            for piece in pieces {
                let area = own.intersect(piece);
                layers.push(Layer {
                    mask: Arc::clone(mask),
                    x: at.0,
                    y: at.1,
                    area,
                    shape: None,
                    color,
                    opacity,
                    clipped: OnceLock::new(),
                });
            }
        };
        let has_box = self.moment.event_box.is_some();
        let pairs = self
            .runs
            .iter()
            .flat_map(|kept| kept.layers.iter().map(move |piece| (kept, piece)));
        let runs = pairs.filter_map(|(kept, piece)| self.drawn(kept, piece, time));
        let runs: Vec<Drawn> = runs.collect();
        // Within an event, all shadows are behind all outlines, and those are
        // behind all letters.
        for drawn in runs.iter().filter(|_| !has_box) {
            if let Some((mask, (right, down))) = drawn.shadow() {
                let (x, y) = drawn.kept.pixel;
                let color = drawn.format.color(Paint::Shadow);
                let limits = drawn.limits.moved(right, down);
                paint(mask, (x + right, y + down), limits, color);
            }
        }
        for drawn in &runs {
            if let Some(mask) = drawn.outline() {
                let color = drawn.format.color(Paint::Outline);
                paint(mask, drawn.kept.pixel, drawn.limits, color);
            }
        }
        for drawn in &runs {
            let mask = &drawn.layers.fill;
            let reached = drawn.format.color(Paint::Primary);
            let waiting = drawn.format.color(Paint::Secondary);
            let pixel = drawn.kept.pixel;
            let color = match drawn.progress {
                None | Some(Progress::After) => reached,
                Some(Progress::Before) => waiting,
                Some(Progress::Inside(part)) => {
                    // Upside down text is still read from left to right.
                    let turned = drawn.format.look.rotation[2] % 360.0;
                    let is_turned = turned > 90.0 && turned < 270.0;
                    let (part, first, second) = if is_turned {
                        (1.0 - part, waiting, reached)
                    } else {
                        (part, reached, waiting)
                    };
                    let width = self.arrangement.runs[drawn.kept.index].width;
                    let start = drawn.kept.start.x + drawn.kept.left;
                    let middle = (start + width * part * scale.aspect).round() as i32;
                    let (mut left, mut right) = (drawn.limits, drawn.limits);
                    left.x1 = left.x1.min(middle);
                    right.x0 = right.x0.max(middle);
                    paint(mask, pixel, left, first);
                    paint(mask, pixel, right, second);
                    continue;
                }
            };
            paint(mask, pixel, drawn.limits, color);
        }
        self.clip_layers(&mut layers, shared.screen, scale, tools);
        self.add_box(&mut layers, shared, scale, &place);
        self.layers = layers;
        // Now it is known how large everything is.
        let own = self.runs.iter().flat_map(|kept| &kept.layers);
        let own = own.filter(|piece| piece.is_own);
        let own = own.filter_map(|piece| piece.layers.get());
        self.memory = self.others + own.map(Layers::bytes).sum::<usize>();
        true
    }

    /// Finds out how a piece of a run is drawn at a time.
    fn drawn<'a>(&'a self, kept: &'a KeptRun, piece: &'a Piece, time: f64) -> Option<Drawn<'a>> {
        let run = &self.arrangement.runs[kept.index];
        let format = &self.moment.formats[run.format].0;
        let progress = run.syllable.map(|syllable| {
            if time < syllable.start {
                Progress::Before
            } else if syllable.kind != KaraokeKind::Sweep || time >= syllable.end {
                Progress::After
            } else {
                let length = syllable.end - syllable.start;
                Progress::Inside((time - syllable.start) / length)
            }
        });
        let is_boxed = format.look.border_style == BorderStyle::Box;
        let is_opaque = |paint: Paint| format.color(paint).alpha == 0;
        let is_solid = is_opaque(Paint::Primary) && is_opaque(Paint::Secondary);
        let changes = run
            .syllable
            .is_some_and(|syllable| syllable.kind != KaraokeKind::Instant);
        Some(Drawn {
            kept,
            limits: piece.area.moved(kept.pixel.0, kept.pixel.1),
            layers: piece.layers.get()?,
            format,
            progress,
            waits: run
                .syllable
                .is_some_and(|syllable| syllable.kind == KaraokeKind::Outline)
                && progress == Some(Progress::Before),
            hidden: is_boxed || (is_solid && self.moment.fade == 0),
            invisible: !is_boxed && !changes && format.color(Paint::Primary).alpha == 255,
        })
    }

    /// Lets all layers be clipped by a drawing, if there is one.
    fn clip_layers(&mut self, layers: &mut [Layer], screen: Area, scale: Scale, tools: &mut Tools) {
        let Some(clip) = &self.program.shape_clip else {
            return;
        };
        let visible = layers.iter().filter(|layer| layer.is_visible());
        let needed = visible.fold(Area::default(), |all, layer| all.union(&layer.area));
        if needed.is_empty() {
            return;
        }
        let is_enough = |mask: &ClipMask| needed.intersect(&mask.limits) == needed;
        if !self.clip.as_ref().is_some_and(is_enough) {
            let spare = if self.program.is_still() { 0 } else { SPARE };
            let limits = needed.grown(spare, spare).intersect(&screen);
            tools.polygons.clear();
            clip.path.flatten(&mut tools.polygons, |p| Point {
                x: scale.column(p.x),
                y: scale.down(p.y),
            });
            let around = tools.polygons.bounds().map(Area::around);
            let area = around.unwrap_or_default().intersect(&limits);
            let shapes = [(&tools.polygons, false)];
            let depth = tools.polygons.len();
            let canvas = &mut tools.canvas;
            let (mask, _) = canvas.fill(area, &shapes, Point::default(), depth);
            self.clip = Some(ClipMask {
                mask: Arc::new(mask),
                limits,
            });
        }
        for layer in &mut *layers {
            let mask = self.clip.as_ref().map(|clip| Arc::clone(&clip.mask));
            layer.shape = mask.map(|mask| (mask, clip.inverse));
        }
        for (layer, before) in layers.iter_mut().zip(&self.old_layers) {
            layer.follow(before);
        }
    }

    /// Puts a box behind everything, if the style asks for it.
    fn add_box(&mut self, layers: &mut Vec<Layer>, shared: &Shared, scale: Scale, place: &Place) {
        let Some((by, color)) = self.moment.event_box else {
            return;
        };
        if self.is_waiting {
            return;
        }
        let room = |v: f64| v.max(0.0).round() as i32;
        let area = place
            .area
            .grown(room(by.x * scale.border_x), room(by.y * scale.border_y));
        let visible = area.intersect(&shared.screen);
        let own = visible.moved(-visible.x0, -visible.y0);
        let is_right = |mask: &Mask| mask.area.width() >= own.width() && mask.area.y1 == own.y1;
        if !is_right(&self.event_box) {
            let mut mask = Mask::new(own, None);
            mask.data.fill(255);
            self.event_box = Arc::new(mask);
        }
        let (color, opacity) = shared.faded(color, self.moment.fade);
        let layer = Layer {
            mask: Arc::clone(&self.event_box),
            x: visible.x0,
            y: visible.y0,
            area: visible,
            shape: None,
            color,
            opacity,
            clipped: OnceLock::new(),
        };
        layers.insert(0, layer);
    }
}

/// A piece of a run at a moment.
struct Drawn<'a> {
    kept: &'a KeptRun,
    /// What the piece is for. Its masks can go on where others continue.
    limits: Area,
    layers: &'a Layers,
    format: &'a Format,
    /// For karaoke.
    progress: Option<Progress>,
    /// Whether the outline is not there yet.
    waits: bool,
    /// Whether the letters hide the outline behind them.
    hidden: bool,
    /// Whether the letters cannot be seen, now and later.
    invisible: bool,
}

impl<'a> Drawn<'a> {
    /// The mask of the shadow, and by how many pixels it has to be moved.
    fn shadow(&self) -> Option<(&'a Arc<Mask>, (i32, i32))> {
        let KeptRun { run, shadow, .. } = self.kept;
        let by = (*shadow)?;
        if self.invisible && !run.effects.has_outline {
            return None;
        }
        // It has the letters cut out only if they are invisible.
        Some((self.layers.shadow(run, !self.invisible), by))
    }

    fn outline(&self) -> Option<&'a Arc<Mask>> {
        // It goes on behind the letters only if they hide it.
        let is_there = self.kept.run.effects.has_outline && !self.waits;
        is_there.then(|| self.layers.outline(self.hidden))
    }
}

/// Puts together the runs of an event.
struct Builder<'a> {
    program: &'a Program,
    shaped: &'a Shaped,
    arrangement: &'a Arrangement,
    fonts: &'a FontSet,
    scale: Scale,
    place: &'a Place,
}

impl Builder<'_> {
    fn build(&self, index: usize, look: &Look, store: &mut Store) -> Option<KeptRun> {
        // Without a size, there is not even an outline.
        if look.scale.x == 0.0 || look.scale.y == 0.0 {
            return None;
        }
        let Self {
            arrangement, scale, ..
        } = self;
        let letters = arrangement.runs[index].letters.clone();
        let turn = Turn::new(look, *scale);
        let is_boxed = look.border_style == BorderStyle::Box;
        let border = Point {
            x: rounded(look.border.x * scale.border_x, PRECISION / 2.0),
            y: rounded(look.border.y * scale.border_y, PRECISION / 2.0),
        };
        let shadow = Point {
            x: look.shadow.x * scale.border_x,
            y: look.shadow.y * scale.border_y,
        };
        let has_border = border != Point::default();
        let has_shadow = shadow != Point::default();
        let (whole, part) = split_shadow(shadow);
        let mut effects = Effects {
            border: self.pen_width(border, turn.is_some()),
            has_outline: has_border || (is_boxed && has_shadow),
            blur: Point {
                x: rounded_blur(look.blur * scale.blur_x * BLUR_SCALE),
                y: rounded_blur(look.blur * scale.blur_y * BLUR_SCALE),
            },
            edge_blur: look.edge_blur,
            shadow: part,
        };
        if blur::is_nothing(effects.blur.x) && blur::is_nothing(effects.blur.y) {
            effects.blur = Point::default();
        }
        let mut run = Run::new(effects);

        let mut state = State {
            turn: &turn,
            look,
            first: None,
            pens: Vec::new(),
            left: f64::INFINITY,
        };
        let has_syllable = arrangement.runs[index].syllable.is_some();
        for i in letters {
            let letter = &arrangement.letters[i];
            if letter.skip {
                continue;
            }
            self.add_letter(i, &mut run, &mut state, store, has_syllable);
            self.add_slabs(i, &mut run, &mut state);
        }
        for slab in run.lines.iter_mut().chain(&mut run.boxes) {
            *slab = slab.rounded();
        }
        let (first, ascent, _) = state.first?;
        let left = if state.left.is_finite() {
            state.left
        } else {
            0.0
        };
        let has_first = !run.letters.is_empty() || !run.lines.is_empty() || !run.boxes.is_empty();
        has_first.then(|| KeptRun {
            run: store.run(run),
            index,
            first,
            ascent,
            turn,
            left,
            shadow: has_shadow.then_some(whole),
            start: Point::default(),
            pixel: (0, 0),
            layers: Vec::new(),
        })
    }

    /// The width of a border before anything is turned.
    fn pen_width(&self, border: Point, is_turned: bool) -> Point {
        let aspect = if is_turned { self.scale.aspect } else { 1.0 };
        Point {
            x: border.x / aspect,
            y: border.y,
        }
    }

    /// Adds the glyphs of a letter, or a drawing.
    fn add_letter(
        &self,
        i: usize,
        run: &mut Run,
        state: &mut State,
        store: &mut Store,
        has_syllable: bool,
    ) {
        let letter = &self.arrangement.letters[i];
        let look = state.look;
        let font = self.shaped.letters[i].font.map(|font| self.fonts.get(font));
        let em = font.map_or(1.0, |font| font.units_per_em);
        let mut add = |shape: Shape, at: Point, font: Option<Face>, size: Point| {
            let start = Point {
                x: letter.x + at.x,
                y: letter.y + at.y,
            };
            let (at, local) = state.locate(self, start, letter.ascent);
            let reach = match &shape {
                Shape::Glyph(_) => em,
                Shape::Drawing(drawing) => drawing.bounds.reach(),
            };
            let reach = reach.max(f64::MIN_POSITIVE);
            let size = Point {
                x: rounded(size.x * reach, PRECISION) / reach,
                y: rounded(size.y * reach, PRECISION) / reach,
            };
            let largest = size.x.abs().max(size.y.abs());
            let local = local.map(|local| local.rounded(reach * largest));
            let known = state
                .pens
                .iter()
                .find(|(pen_font, pen_size, pen_local, _)| {
                    (*pen_font, *pen_size, *pen_local) == (font, size, local)
                });
            let pen = if let Some((.., pen)) = known {
                Arc::clone(pen)
            } else {
                let manner = self.manner(font, size, local, look, run.effects.border);
                let pen = store.pen(manner);
                // Deep text needs another one for each letter.
                if state.pens.len() < 8 {
                    state.pens.push((font, size, local, Arc::clone(&pen)));
                }
                pen
            };
            if has_syllable {
                state.left = state.left.min(at.x + pen.left(&shape));
            }
            run.letters.push(Letter {
                pen,
                shape,
                x: steps(at.x),
                y: steps(at.y),
                area: Area::default(),
            });
        };
        if let Symbol::Drawing {
            shape,
            scale: factor,
            ..
        } = &self.program.symbols[i]
        {
            let size = look.drawing_scale(*factor, self.scale);
            let at = Point {
                x: 0.0,
                y: -letter.ascent,
            };
            if !shape.path.segments.is_empty() {
                add(Shape::Drawing(Arc::clone(shape)), at, None, size);
            }
            return;
        }
        let shape = &self.shaped.letters[i];
        let Some(index) = shape.font else {
            return;
        };
        let font = self.fonts.get(index);
        let size = look.font_scale(font, self.scale);
        if font.units_per_em * size.x.max(size.y) > MAX_SIZE {
            return;
        }
        let size = Point {
            x: size.x,
            y: -size.y,
        };
        for g in shape.glyphs.clone() {
            let glyph = &self.shaped.glyphs[g];
            if let Some(id) = glyph.id.filter(|_| glyph.is_visible) {
                add(
                    Shape::Glyph(id),
                    self.arrangement.offsets[g],
                    Some((index, glyph.lies_down)),
                    size,
                );
            }
        }
    }

    /// How to draw the glyphs of a font, or drawings. The size is before the
    /// correction for pixels that are not square.
    fn manner(
        &self,
        font: Option<Face>,
        size: Point,
        local: Option<Local>,
        look: &Look,
        border: Point,
    ) -> Manner {
        let is_boxed = look.border_style == BorderStyle::Box;
        let aspect = if local.is_none() {
            self.scale.aspect
        } else {
            1.0
        };
        let lies_down = font.is_some_and(|(_, lies_down)| lies_down);
        let font = font.map(|(index, _)| (index, Arc::clone(self.fonts.get(index))));
        let (slant, bolder) = font.as_ref().map_or((0.0, 0.0), |(_, font)| {
            (font.slant(look.italic), font.bolder(look.weight) / 2.0)
        });
        Manner {
            font,
            scale: Point {
                x: size.x * aspect,
                y: size.y,
            },
            slant,
            lies_down,
            bolder: Point {
                x: bolder * size.x * aspect,
                y: bolder * -size.y,
            },
            border: if is_boxed { Point::default() } else { border },
            local,
        }
    }

    /// Adds lines below and through a letter, and the box around it.
    fn add_slabs(&self, i: usize, run: &mut Run, state: &mut State) {
        let look = state.look;
        let is_boxed = look.border_style == BorderStyle::Box && run.effects.has_outline;
        if !is_boxed && !look.underline && !look.strike_out {
            return;
        }
        let letter = &self.arrangement.letters[i];
        let is_drawing = matches!(self.program.symbols[i], Symbol::Drawing { .. });
        let shape = &self.shaped.letters[i];
        // What is a part of another letter has nothing of its own.
        if !is_drawing && shape.glyphs.is_empty() {
            return;
        }
        let start = Point {
            x: letter.x,
            y: letter.y,
        };
        let aspect = if state.turn.is_none() {
            self.scale.aspect
        } else {
            1.0
        };
        if let Some(font) = shape.font.map(|font| self.fonts.get(font)) {
            let size = look.font_scale(font, self.scale);
            let lines = [
                font.underline.filter(|_| look.underline),
                font.strike_out.filter(|_| look.strike_out),
            ];
            for (position, thickness) in lines.into_iter().flatten() {
                let (at, local) = state.locate(self, start, letter.ascent);
                let slab = Slab {
                    min: Point {
                        x: letter.line.0 * aspect,
                        y: -(position + thickness / 2.0) * size.y,
                    },
                    max: Point {
                        x: letter.line.1 * aspect,
                        y: -(position - thickness / 2.0) * size.y,
                    },
                    at,
                    local,
                };
                join(&mut run.lines, slab);
            }
        }
        if is_boxed {
            // The size is multiplied with the stretching of the text a second
            // time, because the original renderer did so.
            let twice = if is_drawing {
                Point { x: 1.0, y: 1.0 }
            } else {
                look.scale
            };
            let border = Point {
                x: (run.effects.border.x / aspect * twice.x).max(1.0) * aspect,
                y: (run.effects.border.y * twice.y).max(1.0),
            };
            let (at, local) = state.locate(self, start, letter.ascent);
            let height = (letter.ascent + letter.descent) * twice.y;
            run.boxes.push(Slab {
                min: Point {
                    x: -border.x,
                    y: -letter.ascent - border.y,
                },
                max: Point {
                    x: letter.advance * twice.x * aspect + border.x,
                    y: -letter.ascent + height + border.y,
                },
                at,
                local,
            });
        }
    }
}

/// What is known while the letters of a run are gone through.
struct State<'a> {
    turn: &'a Option<Turn>,
    look: &'a Look,
    /// The start and the ascent of what is drawn first, and where it is on
    /// the screen.
    first: Option<(Point, f64, Point)>,
    pens: Vec<KnownPen>,
    left: f64,
}

/// The number of a font, and whether its letters lie on their side.
type Face = (usize, bool);

/// A pen by its font, its size, and how it is turned.
type KnownPen = (Option<Face>, Point, Option<Local>, Arc<Pen>);

impl State<'_> {
    /// Where something is on the screen, seen from the start of the run.
    fn locate(&mut self, builder: &Builder, start: Point, ascent: f64) -> (Point, Option<Local>) {
        let Builder { scale, place, .. } = builder;
        let (at, local) = match self.turn {
            None => {
                let at = Point {
                    x: start.x * scale.aspect,
                    y: start.y,
                };
                (at, None)
            }
            Some(turn) => {
                let center = center(self.look, *scale, place);
                let from_center = Point {
                    x: place.start.x - center.x + start.x,
                    y: place.start.y - center.y + start.y,
                };
                let (at, local) = turn.place(from_center, ascent);
                (at, Some(local))
            }
        };
        let (.., first) = *self.first.get_or_insert((start, ascent, at));
        (minus(at, first), local)
    }
}

/// Continues the last line if the next one follows directly.
fn join(lines: &mut Vec<Slab>, next: Slab) {
    // With a line through the text as well, both take turns.
    let same = lines.iter_mut().rev().take(2).find(|last| {
        let end = last.at.x + last.max.x;
        last.local.is_none()
            && next.local.is_none()
            && (last.min.y, last.max.y, last.at.y) == (next.min.y, next.max.y, next.at.y)
            && (end - next.at.x).abs() < 1e-6
    });
    match same {
        Some(last) => last.max.x = next.at.x + next.max.x - last.at.x,
        None => lines.push(next),
    }
}

/// The point that a run is turned around. It moves against the shadow, so that
/// the shadow is what turns around the point that was asked for.
fn center(look: &Look, scale: Scale, place: &Place) -> Point {
    Point {
        x: place.center.x - look.shadow.x * scale.border_x / scale.aspect,
        y: place.center.y - look.shadow.y * scale.border_y,
    }
}

fn minus(a: Point, b: Point) -> Point {
    Point {
        x: a.x - b.x,
        y: a.y - b.y,
    }
}

/// Changes a blur so little that nobody can see it.
fn rounded_blur(sigma: f64) -> f64 {
    rounded(sigma, (sigma / 64.0).max(PRECISION / 2.0))
}

/// The closest step of a pixel.
fn steps(v: f64) -> i32 {
    (v * f64::from(STEPS)).round().clamp(-1e9, 1e9) as i32
}
