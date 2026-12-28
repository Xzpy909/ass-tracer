//! How script coordinates relate to pixels.

use super::overrides::StyleOverrides;
use crate::drawing::Point;
use crate::raster::Area;
use crate::script::ScriptInfo;

/// The distances from the edges of the picture to those of the video, in
/// pixels. They are negative where the video is larger than the picture.
///
/// ```
/// use ass_tracer::{Margins, Renderer};
///
/// // A video of 1920 by 800 on a screen with black bars.
/// let mut margins = Margins::default();
/// margins.top = 140;
/// margins.bottom = 140;
/// margins.usable = true;
///
/// let mut renderer = Renderer::new(1920, 1080);
/// renderer.set_margins(margins);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Margins {
    /// The distance from the left edge.
    pub left: i32,
    /// The distance from the top.
    pub top: i32,
    /// The distance from the right edge.
    pub right: i32,
    /// The distance from the bottom.
    pub bottom: i32,
    /// Whether ordinary subtitles are placed in the picture rather than in the
    /// video, so that they can be in black bars, or stay visible if the video
    /// is cropped. Those that the script puts into an exact place always
    /// follow the video.
    pub usable: bool,
}

/// How the coordinates of a script relate to pixels. Everything is in pixels,
/// but before the correction for pixels that are not square.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Scale {
    /// Pixels per unit of the script, for the size of things.
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) border_x: f64,
    pub(super) border_y: f64,
    /// Pixels per pixel of the video that the script was made for.
    pub(super) blur_x: f64,
    pub(super) blur_y: f64,
    /// By how much wider everything has to be than its height suggests.
    pub(super) aspect: f64,
    /// How far text at the bottom is on its way to the top, from 0 to 1.
    raised: f64,
    columns: Axis,
    rows: Axis,
    /// Where anything can be seen.
    pub(super) visible: Area,
}

/// How positions in one direction relate to pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Axis {
    /// The size of the area that positions refer to.
    size: f64,
    /// Pixels per unit.
    unit: f64,
    /// Where that area starts, depending on whether something belongs to its
    /// start, its middle, or its end.
    starts: [f64; 3],
}

impl Axis {
    fn at(&self, v: f64) -> f64 {
        v * self.unit + self.starts[0]
    }

    fn middle(&self) -> f64 {
        self.size / 2.0 * self.unit + self.starts[1]
    }

    /// Counts from the end.
    fn before_end(&self, v: f64) -> f64 {
        (self.size - v) * self.unit + self.starts[2]
    }
}

impl Scale {
    /// The scales for events that are exactly placed, and for all others.
    pub(super) fn new(
        info: &ScriptInfo,
        picture: (u32, u32),
        margins: Margins,
        stored: Option<(u32, u32)>,
        overrides: &StyleOverrides,
    ) -> [Self; 2] {
        let (width, height) = (f64::from(picture.0), f64::from(picture.1));
        let side = |all: f64, start: i32, end: i32| {
            (all - f64::from(start) - f64::from(end)).clamp(1.0, 65536.0)
        };
        // The video, as large as it is shown.
        let video = (
            side(width, margins.left, margins.right),
            side(height, margins.top, margins.bottom),
        );
        // The video, as large as it can be in the picture.
        let fit = (
            (video.0 * height / video.1).min(width),
            (video.1 * width / video.0).min(height),
        );
        let screen = Area {
            x0: 0,
            y0: 0,
            x1: picture.0 as i32,
            y1: picture.1 as i32,
        };
        let (left, top) = (margins.left.min(1 << 20), margins.top.min(1 << 20));
        let on_video = Area {
            x0: left,
            y0: top,
            x1: left.saturating_add(video.0 as i32),
            y1: top.saturating_add(video.1 as i32),
        };

        let play = info.play_res();
        let (play_x, play_y) = (f64::from(play.0), f64::from(play.1));
        let layout = info.layout_res.or(stored);
        let new = |size: (f64, f64), columns: [f64; 3], rows: [f64; 3], visible: Area| {
            let (x, y) = (size.0 / play_x, size.1 / play_y);
            let (video_x, video_y) = layout.map_or((x, y), |(w, h)| {
                (size.0 / f64::from(w), size.1 / f64::from(h))
            });
            let is_scaled = info.scaled_border_and_shadow;
            Self {
                x,
                y,
                border_x: if is_scaled { x } else { video_x },
                border_y: if is_scaled { y } else { video_y },
                blur_x: video_x,
                blur_y: video_y,
                aspect: if layout.is_some() {
                    video_x / video_y
                } else {
                    1.0
                },
                raised: 0.0,
                columns: Axis {
                    size: play_x,
                    unit: x,
                    starts: columns,
                },
                rows: Axis {
                    size: play_y,
                    unit: y,
                    starts: rows,
                },
                visible,
            }
        };
        let [left, top] = [left, top].map(f64::from);
        let placed = new(video, [left; 3], [top; 3], screen.intersect(&on_video));
        let mut free = placed;
        if margins.usable {
            let starts = |all: f64, part: f64| [0.0, (all - part) / 2.0, all - part];
            free = new(fit, starts(width, fit.0), starts(height, fit.1), screen);
        }
        let factor = overrides.factor();
        for size in [
            &mut free.x,
            &mut free.y,
            &mut free.border_x,
            &mut free.border_y,
            &mut free.blur_x,
            &mut free.blur_y,
        ] {
            *size *= factor;
        }
        free.raised = overrides.raised.clamp(0.0, 1.0);
        [placed, free]
    }

    /// The size of the area that positions refer to.
    pub(super) fn play_res(&self) -> (f64, f64) {
        (self.columns.size, self.rows.size)
    }

    /// Pixels per unit for positions.
    pub(super) fn unit(&self) -> Point {
        Point {
            x: self.columns.unit,
            y: self.rows.unit,
        }
    }

    /// The column of a position, when all corrections have been made.
    pub(super) fn column(&self, x: f64) -> f64 {
        self.columns.at(x)
    }

    pub(super) fn across(&self, x: f64) -> f64 {
        self.columns.at(x) / self.aspect
    }

    pub(super) fn down(&self, y: f64) -> f64 {
        self.rows.at(y)
    }

    /// The place at a distance from the left edge.
    pub(super) fn left_edge(&self, margin: f64) -> f64 {
        self.across(margin)
    }

    pub(super) fn right_edge(&self, margin: f64) -> f64 {
        self.columns.before_end(margin) / self.aspect
    }

    pub(super) fn top_edge(&self, margin: f64) -> f64 {
        self.down(margin)
    }

    pub(super) fn middle(&self) -> f64 {
        self.rows.middle()
    }

    /// The same at the bottom, where the text may have to be higher up. It
    /// needs some height, and stays below the top.
    pub(super) fn bottom_edge(&self, margin: f64, height: f64) -> f64 {
        let edge = self.rows.before_end(margin);
        if self.raised == 0.0 {
            return edge;
        }
        let top = self.down(0.0);
        (edge + (top - edge) * self.raised).max(top + height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scales(margins: Margins, overrides: &StyleOverrides) -> [Scale; 2] {
        let info = ScriptInfo {
            play_res_x: Some(400),
            play_res_y: Some(300),
            ..ScriptInfo::default()
        };
        Scale::new(&info, (800, 800), margins, None, overrides)
    }

    #[test]
    fn black_bars() {
        let margins = Margins {
            top: 100,
            bottom: 100,
            ..Margins::default()
        };
        let [placed, free] = scales(margins, &StyleOverrides::default());
        assert_eq!(placed, free);
        assert_eq!((placed.x, placed.y), (2.0, 2.0));
        assert_eq!(placed.down(10.0), 120.0);
        assert_eq!(placed.bottom_edge(10.0, 0.0), 680.0);
        assert_eq!((placed.visible.y0, placed.visible.y1), (100, 700));

        let usable = Margins {
            usable: true,
            ..margins
        };
        let [placed, free] = scales(usable, &StyleOverrides::default());
        assert_eq!(placed.down(10.0), 120.0);
        assert_eq!(free.top_edge(10.0), 20.0);
        assert_eq!(free.middle(), 400.0);
        assert_eq!(free.bottom_edge(10.0, 0.0), 780.0);
        assert_eq!((free.visible.y0, free.visible.y1), (0, 800));
    }

    #[test]
    fn cropped_videos() {
        // A video of 1200 by 800 in the middle.
        let margins = Margins {
            left: -200,
            right: -200,
            usable: true,
            ..Margins::default()
        };
        let [placed, free] = scales(margins, &StyleOverrides::default());
        assert_eq!(placed.across(0.0), -200.0);
        assert_eq!(placed.right_edge(0.0), 1000.0);
        // Text has to become smaller to fit.
        assert_eq!((free.left_edge(0.0), free.right_edge(0.0)), (0.0, 800.0));
        assert_eq!(free.x, 2.0);
        assert_eq!(free.bottom_edge(0.0, 0.0), 800.0);
    }

    #[test]
    fn larger_and_higher() {
        let overrides = StyleOverrides {
            size: 1.5,
            raised: 0.5,
            ..StyleOverrides::default()
        };
        let [placed, free] = scales(Margins::default(), &overrides);
        assert_eq!(free.x, 1.5 * placed.x);
        assert_eq!(free.across(10.0), placed.across(10.0));
        assert_eq!(free.bottom_edge(0.0, 100.0), 400.0);
        // It does not go beyond the top.
        assert_eq!(free.bottom_edge(0.0, 500.0), 500.0);
        assert_eq!(placed.bottom_edge(0.0, 500.0), 800.0);
    }

    #[test]
    fn nonsense() {
        for value in [i32::MIN, i32::MAX] {
            let margins = Margins {
                left: value,
                top: value,
                right: value,
                bottom: value,
                usable: true,
            };
            let overrides = StyleOverrides {
                size: f64::NAN,
                raised: f64::NAN,
                ..StyleOverrides::default()
            };
            for scale in scales(margins, &overrides) {
                assert!(scale.x > 0.0 && scale.x.is_finite());
                assert!(scale.bottom_edge(0.0, 10.0).is_finite());
            }
        }
    }
}
