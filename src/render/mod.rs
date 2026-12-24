//! Drawing the events of a moment.

mod draw;
mod format;
mod layout;
mod project;

use std::collections::HashMap;

use crate::font::FontSet;
use crate::raster::Area;
use crate::script::{Event, Script};
use layout::Layout;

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

/// Draws subtitles.
///
/// Fonts have to be given with [`Renderer::add_font`]; nothing is loaded from
/// the system. What is not drawn yet: kerning, vertical text, and scripts that
/// are written from right to left or need more than ligatures.
///
/// Colours are those of the script. Players usually have to adapt them to the
/// video when the script has a `YCbCr Matrix` header.
#[derive(Debug)]
pub struct Renderer {
    width: u32,
    height: u32,
    video_size: Option<(u32, u32)>,
    fonts: FontSet,
    /// Where events were put that had to avoid others. They stay there as
    /// long as they are visible.
    places: HashMap<i32, Area>,
}

/// How script coordinates relate to pixels.
#[derive(Clone, Copy, Debug)]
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
}

impl Renderer {
    /// Creates a renderer for frames of this size, which is the size at which
    /// the video is shown.
    pub fn new(width: u32, height: u32) -> Self {
        // Sizes have to fit into the coordinates used for drawing.
        let limit = 1 << 15;
        Self {
            width: width.clamp(1, limit),
            height: height.clamp(1, limit),
            video_size: None,
            fonts: FontSet::default(),
            places: HashMap::new(),
        }
    }

    /// Sets the size at which the video is stored. It matters for videos with
    /// pixels that are not square, and for scripts whose outlines are not
    /// scaled.
    pub fn set_video_size(&mut self, width: u32, height: u32) {
        self.video_size = Some((width, height)).filter(|(w, h)| *w > 0 && *h > 0);
    }

    /// Adds a TrueType or OpenType font, or a collection of them. Returns how
    /// many typefaces could be read.
    pub fn add_font(&mut self, data: &[u8]) -> usize {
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
        self.fonts.set_default(name);
    }

    /// Draws everything that is visible at a time in milliseconds.
    pub fn render(&mut self, script: &Script, time: i64) -> Frame {
        let mut events: Vec<&Event> = script
            .events
            .iter()
            .filter(|event| !event.comment && event.start <= time && time < event.end)
            .collect();
        events.sort_by_key(|event| (event.layer, event.read_order));
        self.places
            .retain(|id, _| events.iter().any(|event| event.read_order == *id));

        let scale = self.scale(script);
        let mut layouts: Vec<(&Event, Layout)> = events
            .into_iter()
            .filter_map(|event| {
                let layout = Layout::new(script, event, time, &self.fonts, scale)?;
                Some((event, layout))
            })
            .collect();
        for layer in layouts.chunk_by_mut(|a, b| a.0.layer == b.0.layer) {
            self.avoid_collisions(layer);
        }

        let mut frame = Frame {
            width: self.width,
            height: self.height,
            pixels: vec![0; self.width as usize * self.height as usize * 4],
        };
        for (_, layout) in &layouts {
            layout.draw(&self.fonts, &mut frame);
        }
        frame
    }

    fn scale(&self, script: &Script) -> Scale {
        let (width, height) = (f64::from(self.width), f64::from(self.height));
        let (x, y) = script.info.play_res();
        let (x, y) = (width / f64::from(x), height / f64::from(y));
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
        }
    }

    /// Moves events of one layer up or down until none covers another.
    fn avoid_collisions(&mut self, events: &mut [(&Event, Layout)]) {
        let overlap = |a: &Area, b: &Area| {
            let both = a.intersect(b);
            both.width() > 0 && both.height() > 0
        };
        let mut used: Vec<Area> = Vec::new();
        events.for_each_movable(|id, layout| {
            // An event that already has a place keeps it if it still fits.
            let Some(place) = self.places.get(&id) else {
                return;
            };
            if place.height() == layout.area.height()
                && !used.iter().any(|other| overlap(other, place))
            {
                layout.shift(place.y0 - layout.area.y0);
                used.push(*place);
            } else {
                self.places.remove(&id);
            }
        });
        events.for_each_movable(|id, layout| {
            if self.places.contains_key(&id) {
                return;
            }
            used.sort_by_key(|area| area.y0);
            let mut place = layout.area;
            let height = place.y1 - place.y0;
            let mut avoid = |other: &Area| {
                if overlap(other, &place) {
                    place.y0 = if layout.moves_up {
                        other.y0 - height
                    } else {
                        other.y1
                    };
                    place.y1 = place.y0 + height;
                }
            };
            if layout.moves_up {
                used.iter().rev().for_each(&mut avoid);
            } else {
                used.iter().for_each(&mut avoid);
            }
            layout.shift(place.y0 - layout.area.y0);
            used.push(place);
            self.places.insert(id, place);
        });
    }
}

/// Goes through the events that may be moved.
trait Movable {
    fn for_each_movable(&mut self, action: impl FnMut(i32, &mut Layout));
}

impl Movable for [(&Event, Layout)] {
    fn for_each_movable(&mut self, mut action: impl FnMut(i32, &mut Layout)) {
        for (event, layout) in self {
            if layout.content.movable && layout.area.width() > 0 && layout.area.height() > 0 {
                action(event.read_order, layout);
            }
        }
    }
}
