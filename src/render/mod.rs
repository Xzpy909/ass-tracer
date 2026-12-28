//! Drawing the events of a moment.

mod direction;
mod event;
mod glyphs;
mod kept;
mod layer;
mod layout;
mod paint;
mod project;
mod runs;
mod text;
mod threads;

use std::cmp::Reverse;
use std::num::NonZero;
use std::thread;

use crate::font::FontSet;
use crate::raster::Area;
use crate::script::{Script, ScriptInfo, Style};
use event::Drawings;
use glyphs::Tools;
use kept::{Job, Kept, Shared};
pub use layer::{Layer, Mask};
use paint::Changes;
use runs::Store;
use threads::share;

/// Sizes have to fit into the coordinates used for drawing.
const MAX_SIDE: u32 = 1 << 15;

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
/// Fonts have to be given with [`Renderer::add_font`]; nothing is loaded from
/// the system. What is not drawn yet: vertical text, and scripts whose letters
/// change places, such as Devanagari.
///
/// Letters are only kerned if the script has the header `Kerning: yes`. In
/// text that is written from right to left, runs of different formatting go
/// from left to right, unless the style has the encoding -1.
///
/// Colours are those of the script. Players usually have to adapt them to the
/// video when the script has a `YCbCr Matrix` header.
#[derive(Debug)]
pub struct Renderer {
    width: u32,
    height: u32,
    video_size: Option<(u32, u32)>,
    fonts: FontSet,
    threads: usize,
    /// The script that is drawn, as far as all events depend on it.
    known: Option<Known>,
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

/// How script coordinates relate to pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Scale {
    /// Pixels per unit of the script.
    x: f64,
    y: f64,
    border_x: f64,
    border_y: f64,
    /// Pixels per pixel of the video that the script was made for.
    blur_x: f64,
    blur_y: f64,
    /// By how much wider everything has to be than its height suggests.
    aspect: f64,
    /// The size of the area that positions refer to.
    play_x: f64,
    play_y: f64,
    /// Where that area starts.
    left: f64,
    top: f64,
}

/// Everything is in pixels here, but before the correction for pixels that are
/// not square.
impl Scale {
    fn across(&self, x: f64) -> f64 {
        (x * self.x + self.left) / self.aspect
    }

    fn down(&self, y: f64) -> f64 {
        y * self.y + self.top
    }

    /// A distance from an edge of the screen.
    fn left_edge(&self, x: f64) -> f64 {
        self.across(x)
    }

    fn right_edge(&self, x: f64) -> f64 {
        self.across(self.play_x - x)
    }

    fn top_edge(&self, y: f64) -> f64 {
        self.down(y)
    }

    fn bottom_edge(&self, y: f64) -> f64 {
        self.down(self.play_y - y)
    }

    /// A height between the edges.
    fn middle(&self, y: f64) -> f64 {
        self.down(y)
    }
}

impl Renderer {
    /// Creates a renderer for frames of this size, which is the size at which
    /// the video is shown.
    pub fn new(width: u32, height: u32) -> Self {
        let (width, height) = (width.clamp(1, MAX_SIDE), height.clamp(1, MAX_SIDE));
        Self {
            width,
            height,
            video_size: None,
            fonts: FontSet::default(),
            threads: thread::available_parallelism().map_or(1, NonZero::get),
            known: None,
            kept: Vec::new(),
            drawings: Drawings::default(),
            store: Store::default(),
            tools: Vec::new(),
            changes: Changes::new(width, height),
            has_changed: true,
            picture: Frame::default(),
        }
    }

    /// Sets the size at which the video is stored. It matters for videos with
    /// pixels that are not square, and for scripts whose outlines are not
    /// scaled.
    pub fn set_video_size(&mut self, width: u32, height: u32) {
        self.video_size = Some((width, height)).filter(|(w, h)| *w > 0 && *h > 0);
        self.known = None;
    }

    /// Sets how many threads may draw at the same time. They only run during
    /// calls, and only if several pieces of text have to be drawn. Without
    /// this, it is one for each processor.
    pub fn set_threads(&mut self, count: usize) {
        self.threads = count.max(1);
    }

    /// Adds a TrueType or OpenType font, or a collection of them. Returns how
    /// many typefaces could be read.
    pub fn add_font(&mut self, data: &[u8]) -> usize {
        self.known = None;
        self.fonts.add(data)
    }

    /// Adds the fonts that are embedded in a script.
    pub fn add_script_fonts(&mut self, script: &Script) -> usize {
        script
            .fonts
            .iter()
            .map(|font| self.add_font(&font.data))
            .sum()
    }

    /// Chooses the font family that replaces those that are missing. Without
    /// it, the best match in weight and slant among all fonts is taken.
    pub fn set_default_font(&mut self, name: &str) {
        self.known = None;
        self.fonts.set_default(name);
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
        let scale = self.scale(script);
        let mut shared = Shared {
            script,
            fonts: &mut self.fonts,
            store: &mut self.store,
            scales: [scale; 2],
            screen,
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
        make(jobs, self.threads, &mut self.tools);
        for kept in &mut self.kept {
            if kept.draw(&shared, time, &mut self.tools[0]) {
                self.changes.compare(&kept.old_layers, &kept.layers);
            }
        }
        self.has_changed |= !self.changes.is_empty();
        self.store.next(16 * screen.size().max(1 << 20));
    }

    /// Keeps what is known about events that are still visible, and starts
    /// with those that are new.
    fn choose_events(&mut self, script: &Script, time: i64) {
        let version = script.events.version();
        let is_like = |known: &Known| known.info == script.info && known.styles == script.styles;
        let is_known = self.known.as_ref().is_some_and(is_like);
        let same_list = self.known.as_ref().is_some_and(|k| k.events == version);
        if !is_known {
            self.known = Some(Known {
                info: script.info.clone(),
                styles: script.styles.clone(),
                events: version,
            });
        } else if let Some(known) = &mut self.known {
            known.events = version;
        }
        let mut visible = script.events.numbers_at(time);
        visible.sort_by_key(|i| (script.events[*i].layer, script.events[*i].read_order));
        let kept = self.kept.iter().map(|kept| kept.index);
        if is_known && same_list && kept.eq(visible.iter().copied()) {
            return;
        }

        let old = std::mem::take(&mut self.kept);
        let mut old: Vec<Option<Kept>> = old.into_iter().map(Some).collect();
        let scale = self.scale(script);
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
                        scales: [scale; 2],
                        screen: Area::default(),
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

    fn scale(&self, script: &Script) -> Scale {
        let (width, height) = (f64::from(self.width), f64::from(self.height));
        let (play_x, play_y) = script.info.play_res();
        let (play_x, play_y) = (f64::from(play_x), f64::from(play_y));
        let (x, y) = (width / play_x, height / play_y);
        let video = script.info.layout_res.or(self.video_size);
        let (video_x, video_y) = video.map_or((x, y), |(w, h)| {
            (width / f64::from(w), height / f64::from(h))
        });
        let scaled = script.info.scaled_border_and_shadow;
        Scale {
            x,
            y,
            border_x: if scaled { x } else { video_x },
            border_y: if scaled { y } else { video_y },
            blur_x: video_x,
            blur_y: video_y,
            aspect: if video.is_some() {
                video_x / video_y
            } else {
                1.0
            },
            play_x,
            play_y,
            left: 0.0,
            top: 0.0,
        }
    }
}

/// Makes masks, several at the same time if that is worth it.
fn make(mut jobs: Vec<Job>, limit: usize, tools: &mut Vec<Tools>) {
    let mut letters = Vec::new();
    let mut threads = 1;
    if limit > 1 && !jobs.is_empty() {
        // Several events can wait for the same masks, and several runs for the
        // same letters. What takes longest comes first.
        jobs.sort_unstable_by_key(|job| (Reverse(job.effort()), job.place()));
        jobs.dedup_by_key(|job| job.place());
        letters.extend(jobs.iter().flat_map(Job::missing_letters));
        letters.sort_unstable_by_key(|letter| (Reverse(letter.effort), letter.place()));
        letters.dedup_by_key(|letter| letter.place());
        let effort = letters.iter().map(|letter| letter.effort).sum::<usize>()
            + jobs.iter().map(Job::effort).sum::<usize>();
        threads = threads::useful(effort, limit);
    }
    if tools.len() < threads {
        tools.resize_with(threads, Tools::default);
    }
    let tools = &mut tools[..threads];
    if threads > 1 {
        share(letters.iter(), tools, |letter, tools| letter.make(tools));
    }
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
