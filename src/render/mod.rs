//! Drawing the events of a moment.

mod direction;
mod event;
mod glyphs;
mod kept;
mod layer;
mod layout;
mod overrides;
mod paint;
mod project;
mod runs;
mod scale;
mod text;
mod threads;

use std::cmp::Reverse;
use std::num::NonZero;
use std::thread;
use std::time::Duration;

use crate::color::{ColorSpace, Conversion};
use crate::font::FontSet;
use crate::raster::Area;
use crate::script::{Script, ScriptInfo, Style};
use event::Drawings;
use glyphs::Tools;
use kept::{Job, Kept, Shared};
pub use layer::{Layer, Mask};
pub use overrides::StyleOverrides;
use paint::Changes;
use runs::Store;
pub use scale::Margins;
use scale::Scale;
use threads::share;

/// Sizes have to fit into the coordinates used for drawing.
const MAX_SIDE: u32 = 1 << 15;

/// How long the drawing of one event may take, if nobody says something else.
const LIMIT: Duration = Duration::from_millis(250);

/// A picture to lay over the video.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Red, green, blue and alpha of each pixel, row by row from the top. The
    /// colours are premultiplied with alpha, and alpha 255 is opaque.
    pub pixels: Vec<u8>,
}

/// A part of a picture, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    /// The distance from the left edge of the picture.
    pub x: u32,
    /// The distance from the top.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl From<Area> for Rect {
    fn from(area: Area) -> Self {
        Self {
            x: area.x0 as u32,
            y: area.y0 as u32,
            width: area.width() as u32,
            height: area.height() as u32,
        }
    }
}

impl Frame {
    /// A picture that is transparent everywhere.
    fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width as usize * height as usize * 4],
        }
    }
}

/// Draws subtitles.
///
/// There are three ways to do it. [`Renderer::update`] keeps one picture and
/// only paints what has changed, which is best for a video.
/// [`Renderer::layers`] says what there is to paint, for those who have a
/// graphics card do it. [`Renderer::render`] makes a new picture each time.
/// All of them are much faster if one renderer is kept for the whole video,
/// because it remembers what it has drawn. Its settings and the script can be
/// changed at any time. The fonts stay, and text that is visible moves if it
/// belongs somewhere else.
///
/// Fonts have to be given with [`Renderer::add_font`] and
/// [`Renderer::add_script_fonts`]; nothing is loaded from the system. Letters
/// that are missing in the font of their style are taken from another one.
///
/// Everything looks as in libass. Letters are only kerned if the script has
/// the header `Kerning: yes`. In text that is written from right to left, runs
/// of different formatting go from left to right, unless the style has the
/// encoding -1. Colours are those of the script, unless
/// [`Renderer::set_color_space`] says what the video is like.
#[derive(Debug)]
pub struct Renderer {
    width: u32,
    height: u32,
    video_size: Option<(u32, u32)>,
    margins: Margins,
    overrides: StyleOverrides,
    color_space: Option<ColorSpace>,
    fonts: FontSet,
    threads: usize,
    limit: Option<Duration>,
    /// The script that is drawn, as far as all events depend on it.
    known: Option<Known>,
    /// Whether something else that they depend on is new, such as a font.
    is_outdated: bool,
    /// The events that are visible, from back to front.
    kept: Vec<Kept>,
    drawings: Drawings,
    store: Store,
    tools: Vec<Tools>,
    /// What is different since the picture below was painted.
    changes: Changes,
    /// Whether anything is different since the last picture was returned.
    has_changed: bool,
    picture: Frame,
}

#[derive(Debug)]
struct Known {
    info: ScriptInfo,
    styles: Vec<Style>,
    /// The version of the list of events.
    events: u64,
}

impl Renderer {
    /// Creates a renderer for pictures of this size, which is the size at which
    /// the video is shown, unless there are [margins](Self::set_margins).
    ///
    /// Both sides are at least 1 and at most 32,768. Other numbers are brought
    /// into that range, and [`Frame`] says what the size is.
    pub fn new(width: u32, height: u32) -> Self {
        let (width, height) = (width.clamp(1, MAX_SIDE), height.clamp(1, MAX_SIDE));
        Self {
            width,
            height,
            video_size: None,
            margins: Margins::default(),
            overrides: StyleOverrides::default(),
            color_space: None,
            fonts: FontSet::default(),
            threads: thread::available_parallelism().map_or(1, NonZero::get),
            limit: Some(LIMIT),
            known: None,
            is_outdated: false,
            kept: Vec::new(),
            drawings: Drawings::default(),
            store: Store::default(),
            tools: Vec::new(),
            changes: Changes::new(width, height),
            has_changed: true,
            picture: Frame::default(),
        }
    }

    /// Changes the size of the pictures, for example when a window does. It has
    /// the same limits as in [`Renderer::new`].
    pub fn set_size(&mut self, width: u32, height: u32) {
        let (width, height) = (width.clamp(1, MAX_SIDE), height.clamp(1, MAX_SIDE));
        if (width, height) != (self.width, self.height) {
            (self.width, self.height) = (width, height);
            self.start_again();
            self.kept.clear();
            self.changes = Changes::new(width, height);
            self.picture = Frame::default();
            self.has_changed = true;
        }
    }

    /// Says where the video is in the pictures, if it does not fill them.
    pub fn set_margins(&mut self, margins: Margins) {
        if change(&mut self.margins, margins) {
            self.start_again();
        }
    }

    /// Changes how ordinary subtitles look, for viewers who want them larger,
    /// for example.
    pub fn set_overrides(&mut self, overrides: StyleOverrides) {
        if change(&mut self.overrides, overrides) {
            self.start_again();
        }
    }

    /// Sets the size at which the video is stored. It matters for videos with
    /// pixels that are not square, and for scripts whose outlines are not
    /// scaled. If one side is zero, the size is unknown again.
    pub fn set_video_size(&mut self, width: u32, height: u32) {
        let size = Some((width, height)).filter(|(w, h)| *w > 0 && *h > 0);
        if change(&mut self.video_size, size) {
            self.start_again();
        }
    }

    /// Says how the video stores its colours, so that those of the subtitles
    /// can be changed in the way that old scripts expect.
    ///
    /// The first renderer for ASS subtitles calculated as if every video were
    /// in BT.601, and the header `YCbCr Matrix` was added later to make that
    /// clear. Without this call, or with `None` for videos that are stored as
    /// red, green and blue, all colours stay as they are in the script.
    pub fn set_color_space(&mut self, video: Option<ColorSpace>) {
        self.is_outdated |= change(&mut self.color_space, video);
    }

    /// Sets how many threads may draw at the same time. They only run during
    /// calls, and only if several pieces of text have to be drawn. Without
    /// this, it is one for each processor.
    pub fn set_threads(&mut self, count: usize) {
        self.threads = count.max(1);
    }

    /// Sets about how long the drawing of a single event may take. The parts
    /// that come after that are left out, so that a mistake in a script does
    /// not stop the video. Without this call, it is a quarter of a second.
    ///
    /// Nobody looks at a clock. The time is estimated from the size of
    /// everything, so that pictures are the same on all computers.
    pub fn set_limit(&mut self, limit: Option<Duration>) {
        self.is_outdated |= change(&mut self.limit, limit);
    }

    /// Adds a TrueType or OpenType font, or a collection of them. Returns how
    /// many typefaces could be read. [`Renderer::font_families`] says what they
    /// are called.
    pub fn add_font(&mut self, data: &[u8]) -> usize {
        self.is_outdated = true;
        self.fonts.add(data)
    }

    /// Adds the fonts that are embedded in a script. Returns how many typefaces
    /// could be read.
    pub fn add_script_fonts(&mut self, script: &Script) -> usize {
        script
            .fonts
            .iter()
            .map(|font| self.add_font(&font.data))
            .sum()
    }

    /// The names of all font families, in the order in which they were added.
    /// Each comes once. A family can have several, in different languages.
    ///
    /// To compare them with those in a script, ignore upper and lower case, and
    /// an `@` at the start, which only makes the text vertical.
    pub fn font_families(&self) -> Vec<String> {
        self.fonts.names()
    }

    /// Chooses the font family that replaces those that are missing. Without
    /// it, the best match in weight and slant among all fonts is taken.
    pub fn set_default_font(&mut self, name: &str) {
        self.is_outdated |= self.fonts.set_default(name);
    }

    /// Draws everything that is visible at a time in milliseconds.
    ///
    /// What does not change from one call to the next is not made again, so it
    /// is faster to keep the renderer than to create a new one.
    pub fn render(&mut self, script: &Script, time: i64) -> Frame {
        self.prepare(script, time);
        self.paint_frame()
    }

    /// Like [`Renderer::render`], but returns `None` if the picture is the
    /// same as the last one that either of the two has returned.
    pub fn render_if_changed(&mut self, script: &Script, time: i64) -> Option<Frame> {
        self.prepare(script, time);
        self.has_changed.then(|| self.paint_frame())
    }

    /// Brings [`Renderer::picture`] to a time in milliseconds. Returns the
    /// rectangle around everything that is different now, or `None` if it is
    /// still the same.
    ///
    /// This is the fastest way to draw one picture after another, because only
    /// what has changed is painted again.
    pub fn update(&mut self, script: &Script, time: i64) -> Option<Rect> {
        self.prepare(script, time);
        if self.picture.pixels.is_empty() {
            self.picture = Frame::new(self.width, self.height);
            self.changes.clear();
            self.changes.add(self.screen());
        }
        let area = self.changes.bounds();
        if area.is_empty() {
            return None;
        }
        let layers = self.kept.iter().flat_map(|kept| &kept.layers);
        self.changes
            .paint(layers, &mut self.picture, false, self.threads);
        Some(area.into())
    }

    /// The picture that [`Renderer::update`] paints. It is empty before the
    /// first call, and after calls of other methods that draw.
    pub fn picture(&self) -> &Frame {
        &self.picture
    }

    /// Finds out what there is to paint at a time in milliseconds, from back
    /// to front, for those who paint it themselves. A graphics card does that
    /// best: most masks stay the same from one call to the next, even if
    /// something moves or changes its colour.
    ///
    /// The letters of a line are in one layer if they have the same look, and
    /// so are their outlines and their shadows. Long lines that stand at an
    /// angle can come in several pieces.
    pub fn layers(&mut self, script: &Script, time: i64) -> Vec<Layer> {
        self.prepare(script, time);
        self.leave_picture();
        let layers = self.kept.iter().flat_map(|kept| &kept.layers);
        let visible = layers.filter(|layer| layer.is_visible());
        visible.map(Layer::new).collect()
    }

    /// Paints everything into a new picture.
    fn paint_frame(&mut self) -> Frame {
        self.has_changed = false;
        self.leave_picture();
        let mut frame = Frame::new(self.width, self.height);
        for layer in self.kept.iter().flat_map(|kept| &kept.layers) {
            self.changes.add(layer.area);
        }
        let layers = self.kept.iter().flat_map(|kept| &kept.layers);
        self.changes.paint(layers, &mut frame, true, self.threads);
        frame
    }

    /// Drops the picture that is kept if it is not the right one any more.
    fn leave_picture(&mut self) {
        if !self.changes.is_empty() {
            self.changes.clear();
            self.picture = Frame::default();
        }
    }

    /// Forgets everything about the events that are visible, also which ones
    /// have made room for others.
    fn start_again(&mut self) {
        self.known = None;
        for kept in &mut self.kept {
            kept.home = None;
        }
    }

    fn screen(&self) -> Area {
        Area {
            x0: 0,
            y0: 0,
            x1: self.width as i32,
            y1: self.height as i32,
        }
    }

    /// Finds out what is visible, and makes all masks that are missing.
    fn prepare(&mut self, script: &Script, time: i64) {
        self.choose_events(script, time);
        let screen = self.screen();
        let scales = self.scales(script);
        let mut shared = Shared {
            script,
            fonts: &mut self.fonts,
            store: &mut self.store,
            overrides: &self.overrides,
            scales,
            screen,
            limit: self.limit.map_or(usize::MAX, |limit| {
                usize::try_from(limit.as_nanos()).unwrap_or(usize::MAX)
            }),
            colors: Conversion::new(script.info.color_space(), self.color_space),
        };
        for kept in &mut self.kept {
            kept.update(&mut shared, time);
        }
        for layer in self
            .kept
            .chunk_by_mut(|a, b| a.event.layer == b.event.layer)
        {
            avoid_collisions(layer);
        }
        let mut jobs = Vec::new();
        for kept in &mut self.kept {
            kept.prepare(&mut shared, &mut jobs);
        }
        make(jobs, self.threads, &mut self.tools, shared.store);
        for kept in &mut self.kept {
            if kept.draw(&shared, time, &mut self.tools[0]) {
                self.changes.compare(&kept.old_layers, &kept.layers);
                kept.old_layers.clear();
            }
        }
        self.has_changed |= !self.changes.is_empty();
        self.store.next(16 * screen.size().max(1 << 20));
    }

    /// Keeps what is known about events that are still visible, and starts
    /// with those that are new.
    fn choose_events(&mut self, script: &Script, time: i64) {
        let is_like = |known: &Known| known.info == script.info && known.styles == script.styles;
        if !self.known.as_ref().is_some_and(is_like) {
            // Everything can belong somewhere else.
            self.start_again();
        }
        let is_outdated = std::mem::take(&mut self.is_outdated);
        let is_known = self.known.is_some() && !is_outdated;
        let version = script.events.version();
        let same_list = self.known.as_ref().is_some_and(|k| k.events == version);
        let known = self.known.get_or_insert_with(|| Known {
            info: script.info.clone(),
            styles: script.styles.clone(),
            events: version,
        });
        known.events = version;
        let mut visible = script.events.numbers_at(time);
        visible.sort_by_key(|i| (script.events[*i].layer, script.events[*i].read_order));
        let kept = self.kept.iter().map(|kept| kept.index);
        if is_known && same_list && kept.eq(visible.iter().copied()) {
            return;
        }

        let old = std::mem::take(&mut self.kept);
        let mut old: Vec<Option<Kept>> = old.into_iter().map(Some).collect();
        let scales = self.scales(script);
        // Most of the time, the next one is the one after the last one.
        let mut next = 0;
        for index in visible {
            let event = &script.events[index];
            let is_same = |kept: &Kept| {
                if same_list {
                    kept.index == index
                } else {
                    kept.event == *event
                }
            };
            let mut places = (next..old.len()).chain(0..next);
            let place = places.find(|i| old[*i].as_ref().is_some_and(is_same));
            let known = place.and_then(|i| {
                next = i + 1;
                old[i].take()
            });
            let kept = match known {
                Some(mut kept) if is_known => {
                    kept.index = index;
                    kept
                }
                known => {
                    let mut shared = Shared {
                        script,
                        fonts: &mut self.fonts,
                        store: &mut self.store,
                        overrides: &self.overrides,
                        scales,
                        screen: Area::default(),
                        limit: 0,
                        colors: None,
                    };
                    let mut kept = Kept::new(index, event, &mut shared, &mut self.drawings);
                    if let Some(known) = known {
                        kept.home = known.home;
                        kept.layers = known.layers;
                    }
                    kept
                }
            };
            self.kept.push(kept);
        }
        for kept in old.into_iter().flatten() {
            self.changes.compare(&kept.layers, &[]);
        }
    }

    fn scales(&self, script: &Script) -> [Scale; 2] {
        let picture = (self.width, self.height);
        let stored = self.video_size;
        Scale::new(&script.info, picture, self.margins, stored, &self.overrides)
    }
}

/// Changes a setting, and says whether it was another one before.
fn change<T: PartialEq>(old: &mut T, new: T) -> bool {
    let is_new = *old != new;
    *old = new;
    is_new
}

/// Makes masks, several at the same time if that is worth it.
fn make(mut jobs: Vec<Job>, limit: usize, tools: &mut Vec<Tools>, store: &Store) {
    let mut letters = Vec::new();
    // For the letters and for everything else.
    let mut threads = [1, 1];
    if limit > 1 && !jobs.is_empty() {
        // Several events can wait for the same masks, and several runs for the
        // same letters. What takes longest comes first.
        jobs.sort_unstable_by_key(|job| (Reverse(job.effort()), job.place()));
        jobs.dedup_by_key(|job| job.place());
        letters.extend(jobs.iter().flat_map(Job::missing_letters));
        letters.sort_unstable_by_key(|letter| (Reverse(letter.effort), letter.place()));
        letters.dedup_by_key(|letter| letter.place());
        let effort = letters.iter().map(|letter| letter.effort).sum();
        threads[0] = threads::useful(effort, limit.min(letters.len()));
        // Letters that are not made before are made by those who need them.
        let rest = if threads[0] > 1 { 0 } else { effort };
        let effort = jobs
            .iter()
            .map(Job::effort)
            .fold(rest, usize::saturating_add);
        threads[1] = threads::useful(effort, limit.min(jobs.len()));
    }
    let most = threads[0].max(threads[1]);
    if tools.len() < most {
        tools.resize_with(most, || Tools::new(&store.pool));
    }
    if threads[0] > 1 {
        let tools = &mut tools[..threads[0]];
        share(letters.iter(), tools, |letter, tools| letter.make(tools));
    }
    let tools = &mut tools[..threads[1]];
    share(jobs.iter(), tools, |job, tools| job.make(tools));
}

/// Moves events of one layer up or down until none covers another.
fn avoid_collisions(events: &mut [Kept]) {
    let overlap = |a: &Area, b: &Area| !a.intersect(b).is_empty();
    let mut used: Vec<Area> = Vec::new();
    // An event that already has a place keeps it if it still fits.
    for kept in &mut *events {
        let (Some(area), Some(home)) = (kept.movable_area(), kept.home) else {
            continue;
        };
        if home.height() == area.height() && !used.iter().any(|other| overlap(other, &home)) {
            kept.shift(home.y0 - area.y0);
            used.push(home);
        } else {
            kept.home = None;
        }
    }
    for kept in events {
        let (Some(area), None) = (kept.movable_area(), kept.home) else {
            continue;
        };
        used.sort_by_key(|area| area.y0);
        let mut place = area;
        let height = place.y1 - place.y0;
        let moves_up = kept.moves_up();
        let mut avoid = |other: &Area| {
            if overlap(other, &place) {
                place.y0 = if moves_up {
                    other.y0 - height
                } else {
                    other.y1
                };
                place.y1 = place.y0 + height;
            }
        };
        if moves_up {
            used.iter().rev().for_each(&mut avoid);
        } else {
            used.iter().for_each(&mut avoid);
        }
        kept.shift(place.y0 - area.y0);
        used.push(place);
        kept.home = Some(place);
    }
}
