use std::sync::Arc;

use super::format::{Format, ShapeClip, faded};
use super::layout::{Glyph, Highlight, Layout, Shape, glyph_path};
use super::project::Projection;
use super::{Frame, Scale};
use crate::blur;
use crate::color::{Color, Rgb};
use crate::drawing::Point;
use crate::font::FontSet;
use crate::path::{Path, Polygon, stroke};
use crate::raster::{Area, Mask, fill};
use crate::script::BorderStyle;
use crate::tags::KaraokeKind;

/// How much a font has to be lighter than wanted to be made bolder.
const WEIGHT_TOLERANCE: u16 = 150;

/// The standard deviation of `\blur1` in pixels: 2 / sqrt(ln(256)).
const BLUR_SCALE: f64 = 0.849_321_800_288_019;

/// The three layers of a run of text that looks the same.
#[derive(Debug, Default)]
pub(super) struct Masks {
    fill: Arc<Mask>,
    outline: Arc<Mask>,
    shadow: Arc<Mask>,
    /// The left edge of the letters.
    left: f64,
}

/// Where to paint.
#[derive(Clone, Debug, PartialEq)]
struct Window {
    limits: Area,
    /// Nothing is painted in here.
    hole: Area,
    /// A mask to paint in, or not to paint in if the flag is set.
    shape: Option<(bool, Same<Mask>)>,
}

/// Something shared that is equal only to itself, so that comparing is fast.
#[derive(Clone, Debug)]
struct Same<T>(Arc<T>);

impl<T> PartialEq for Same<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// A mask that is painted in one colour.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Layer {
    mask: Same<Mask>,
    window: Window,
    color: (Rgb, u8),
}

/// What was made for an event, to be used again for the next frame.
#[derive(Debug, Default)]
pub(super) struct Kept {
    /// The masks are missing until they are made.
    runs: Vec<(Look, Option<Masks>)>,
    clip: Option<(ShapeClip, Scale, Area, Arc<Mask>)>,
}

/// Everything that the masks of a run depend on.
#[derive(Debug, PartialEq)]
pub(super) struct Look {
    glyphs: Vec<Glyph>,
    /// Without its colours, which can change without changing the masks.
    format: Format,
    limits: Area,
    scale: Scale,
    center: Point,
    /// Whether the letters hide the outline behind them.
    hidden: bool,
    /// Whether the letters cannot be seen, now and later.
    invisible: bool,
    /// Whether the left edge has to be right.
    sweeps: bool,
}

/// The parts of a mask.
#[derive(Default)]
struct Parts {
    /// Contours as they are in the font.
    contours: Vec<Polygon>,
    /// Pieces that may overlap and all turn the same way.
    pieces: Vec<Polygon>,
}

impl Parts {
    fn fill(&self, limits: Area) -> Mask {
        fill(&[&self.contours, &self.pieces], limits)
    }

    fn left(&self) -> f64 {
        let xs = self.contours.iter().flatten().map(|p| p.x);
        xs.fold(f64::INFINITY, f64::min)
    }
}

impl Kept {
    /// What still has to be made.
    pub(super) fn missing(&mut self) -> impl Iterator<Item = (&Look, &mut Option<Masks>)> {
        let runs = self.runs.iter_mut();
        let runs = runs.map(|(look, masks)| (&*look, masks));
        runs.filter(|(_, masks)| masks.is_none())
    }
}

impl Layout {
    /// Where to draw, and where not to.
    fn limits(&self, screen: Area) -> (Area, Area) {
        let mut limits = screen;
        let mut hole = Area::default();
        if let Some(clip) = self.content.clip {
            let [x0, y0, x1, y1] = clip.rect;
            let rect = Area {
                x0: (x0 * self.scale.x) as i32,
                y0: (y0 * self.scale.y) as i32,
                x1: (x1 * self.scale.x) as i32,
                y1: (y1 * self.scale.y) as i32,
            };
            if clip.inverse {
                hole = rect;
            } else {
                limits = limits.intersect(&rect);
            }
        }

        if let Some((top, bottom)) = self.rows {
            limits.y0 = limits.y0.max(top);
            limits.y1 = limits.y1.min(bottom);
        }
        (limits, hole)
    }

    fn runs(&self) -> impl Iterator<Item = (&[Glyph], &Format)> {
        let runs = self.glyphs.chunk_by(|_, next| !next.starts_run);
        runs.map(|run| (run, &self.content.formats[run[0].format]))
    }

    /// Throws away what cannot be used again.
    pub(super) fn update(&self, screen: Area, kept: &mut Kept) {
        let (limits, _) = self.limits(screen);
        let mut count = 0;
        for (i, (run, format)) in self.runs().enumerate() {
            count += 1;
            let look = self.look(run, format, limits);
            match kept.runs.get_mut(i) {
                Some((old, _)) if *old == look => {}
                Some(kept) => *kept = (look, None),
                None => kept.runs.push((look, None)),
            }
        }
        kept.runs.truncate(count);
    }

    /// Finds out what to paint, from back to front. Everything that was
    /// missing has to be there.
    pub(super) fn draw(&self, screen: Area, kept: &mut Kept, layers: &mut Vec<Layer>) {
        let (limits, hole) = self.limits(screen);
        let window = Window {
            limits,
            hole,
            shape: self.shape_mask(limits, kept),
        };
        let runs = || {
            let runs = self.runs().zip(&kept.runs);
            runs.filter_map(|((run, format), (_, masks))| Some((run, format, masks.as_ref()?)))
        };
        let mut paint = |mask: &Arc<Mask>, window: &Window, color: (Rgb, u8)| {
            let area = mask.area.intersect(&window.limits);
            if color.1 > 0 && area.width() > 0 && area.height() > 0 {
                layers.push(Layer {
                    mask: Same(Arc::clone(mask)),
                    window: window.clone(),
                    color,
                });
            }
        };
        let color = |color: Color| faded(color, self.content.fade);
        // Within an event, all shadows are behind all outlines, and those are
        // behind all letters.
        for (_, format, masks) in runs() {
            paint(&masks.shadow, &window, color(format.shadow));
        }
        for (run, format, masks) in runs() {
            let waits = run[0].highlight.is_some_and(|highlight| {
                highlight.kind == KaraokeKind::Outline && highlight.reached < 0.0
            });
            if !waits {
                paint(&masks.outline, &window, color(format.outline));
            }
        }
        for (run, format, masks) in runs() {
            let (mut left, mut right) = (color(format.fill), color(format.secondary));
            if run[0].highlight.is_some_and(|highlight| highlight.reversed) {
                std::mem::swap(&mut left, &mut right);
            }
            // The cast keeps infinite values inside the range.
            let middle = self.reached(run, masks.left).round() as i32;
            let part = |x0: i32, x1: i32| Window {
                limits: Area {
                    x0: x0.max(limits.x0),
                    x1: x1.min(limits.x1),
                    ..limits
                },
                ..window.clone()
            };
            paint(&masks.fill, &part(limits.x0, middle), left);
            paint(&masks.fill, &part(middle, limits.x1), right);
        }
    }

    /// The mask of a clip with a drawing.
    fn shape_mask(&self, limits: Area, kept: &mut Kept) -> Option<(bool, Same<Mask>)> {
        let clip = self.content.shape_clip.as_ref()?;
        let inverse = clip.inverse;
        if let Some((old, scale, area, mask)) = &kept.clip
            && (old, *scale, *area) == (clip, self.scale, limits)
        {
            return Some((inverse, Same(Arc::clone(mask))));
        }
        let scale = Point {
            x: self.scale.x,
            y: self.scale.y,
        };
        let polygons = clip.path.placed(scale, Point::default()).flatten();
        let mask = Arc::new(fill(&[&polygons], limits));
        kept.clip = Some((clip.clone(), self.scale, limits, Arc::clone(&mask)));
        Some((inverse, Same(mask)))
    }

    fn look(&self, run: &[Glyph], format: &Format, limits: Area) -> Look {
        let boxed = format.border_style != BorderStyle::Outline;
        let opaque = format.fill.alpha == 0 && format.secondary.alpha == 0;
        let highlight = run[0].highlight;
        let changes = highlight.is_some_and(|highlight| highlight.kind != KaraokeKind::Instant);
        let no_color = Color::default();
        Look {
            glyphs: run.iter().map(Glyph::plain).collect(),
            format: Format {
                fill: no_color,
                secondary: no_color,
                outline: no_color,
                shadow: no_color,
                ..format.clone()
            },
            limits,
            scale: self.scale,
            center: self.center,
            hidden: boxed || (opaque && self.content.fade == 0),
            invisible: !boxed && !changes && format.fill.alpha == 255,
            sweeps: highlight.is_some_and(|highlight| highlight.reached.is_finite()),
        }
    }

    /// Up to where karaoke has come on the screen.
    fn reached(&self, run: &[Glyph], left: f64) -> f64 {
        match run[0].highlight {
            None => f64::INFINITY,
            Some(Highlight { reached, .. }) if reached.is_infinite() => reached,
            Some(Highlight { reached, .. }) => {
                // The distance counts from the glyph, not from a space before it.
                let first = run.iter().find(|glyph| !glyph.skip);
                let reached = first
                    .and_then(|glyph| glyph.highlight)
                    .map_or(reached, |highlight| highlight.reached);
                left + reached * self.scale.aspect
            }
        }
    }
}

impl Look {
    pub(super) fn masks(&self, fonts: &FontSet) -> Masks {
        let Self {
            glyphs,
            format,
            limits,
            hidden,
            invisible,
            ..
        } = self;
        let (hidden, invisible) = (*hidden, *invisible);
        let border = Point {
            x: format.border.x * self.scale.border_x,
            y: format.border.y * self.scale.border_y,
        };
        let shadow = Point {
            x: format.shadow_offset.x * self.scale.border_x,
            y: format.shadow_offset.y * self.scale.border_y,
        };
        let boxed = format.border_style != BorderStyle::Outline;
        let has_border = border.x > 0.0 || border.y > 0.0;
        let has_shadow = shadow != Point::default();
        // What is just outside can have a shadow inside.
        let reach = |distance: f64| distance.abs().ceil().min(32768.0) as i32;
        let before = |distance: f64| reach(distance.max(0.0));
        let limits = Area {
            x0: limits.x0 - before(shadow.x),
            y0: limits.y0 - before(shadow.y),
            x1: limits.x1 + before(-shadow.x),
            y1: limits.y1 + before(-shadow.y),
        };
        // Blur also brings in what is outside.
        let blur = Point {
            x: format.blur * self.scale.blur_x * BLUR_SCALE,
            y: format.blur * self.scale.blur_y * BLUR_SCALE,
        };
        let soft = blur::reach(blur.x).max(blur::reach(blur.y));
        let limits = limits.grown(soft + format.edge_blur.min(5) as i32);
        let near = limits.grown(reach(border.x).max(reach(border.y)));
        let mut letters = Parts::default();
        let mut outline = Parts::default();
        for glyph in glyphs.iter().filter(|glyph| !glyph.skip) {
            let projection = self.projection(glyph, format, shadow);
            // Lines can be much longer than the screen is wide.
            let simple = matches!(projection, Projection::Move { .. });
            if simple && !boxed && !self.sweeps && !self.is_near(glyph, format, near) {
                continue;
            }
            let ends = (&mut letters, &mut outline);
            self.add_glyph(glyph, format, fonts, border, &projection, ends);
        }
        let left = letters.left();
        let mut letters = letters.fill(limits);
        let soften = |mask: &mut Mask| {
            if blur != Point::default() {
                *mask = blur::gaussian(mask, blur.x, blur.y).cut(limits);
            }
            if format.edge_blur > 0 {
                *mask = blur::edges(mask, format.edge_blur).cut(limits);
            }
        };
        if !has_border || boxed {
            soften(&mut letters);
        }
        let mut outline = if has_border || (boxed && has_shadow) {
            let mut outline = outline.fill(limits);
            soften(&mut outline);
            outline
        } else {
            Mask::default()
        };
        // The outline goes on behind the letters only if they hide it. Its
        // shadow has the letters cut out only if they are invisible.
        if has_border && invisible {
            cut_out(&mut outline, &letters);
        }
        let shadow = if !has_shadow {
            Mask::default()
        } else if has_border || boxed {
            outline.moved(shadow, limits)
        } else if !invisible {
            letters.moved(shadow, limits)
        } else {
            Mask::default()
        };
        if has_border && !hidden && !invisible {
            cut_out(&mut outline, &letters);
        }
        Masks {
            fill: Arc::new(letters),
            outline: Arc::new(outline),
            shadow: Arc::new(shadow),
            left,
        }
    }

    /// Whether any part of a glyph could be inside. This is a rough guess that
    /// allows for letters that are bolder or have a line through them.
    fn is_near(&self, glyph: &Glyph, format: &Format, limits: Area) -> bool {
        let extra = format.font_size * self.scale.y * format.scale.x.max(format.scale.y);
        let left = (glyph.x + glyph.edges.0.min(0.0) - extra) * self.scale.aspect;
        let right = (glyph.x + glyph.edges.1.max(glyph.advance) + extra) * self.scale.aspect;
        left <= f64::from(limits.x1) && right >= f64::from(limits.x0)
    }

    fn add_glyph(
        &self,
        glyph: &Glyph,
        format: &Format,
        fonts: &FontSet,
        border: Point,
        projection: &Projection,
        (letters, outline): (&mut Parts, &mut Parts),
    ) {
        // Everything is made as if the glyph stood upright on its own, and
        // moved to its place at the end.
        let border = Point {
            x: border.x / self.scale.aspect,
            y: border.y,
        };
        let place =
            |path: &Path, offset: Point| path.placed(Point { x: 1.0, y: 1.0 }, offset).flatten();
        let finish = |polygons: Vec<Polygon>| projection.apply(polygons);
        let zero = Point::default();
        let mut bolder = zero;
        let mut decoration = Path::default();
        let contours = match &glyph.shape {
            Shape::None => return,
            Shape::Drawing(path) => place(path, zero),
            Shape::Glyphs { font, parts } => {
                let font = fonts.get(*font);
                let size = format.font_scale(font, self.scale);
                if format.weight > font.weight.saturating_add(WEIGHT_TOLERANCE) {
                    let by = font.units_per_em * size / 128.0;
                    bolder = Point {
                        x: by * format.scale.x,
                        y: by * format.scale.y,
                    };
                }
                let lines = [
                    font.underline.filter(|_| format.underline),
                    font.strike_out.filter(|_| format.strike_out),
                ];
                for (position, thickness) in lines.into_iter().flatten() {
                    let y = |v: f64| -v * size * format.scale.y;
                    decoration.rect(
                        Point {
                            x: 0.0,
                            y: y(position + thickness / 2.0),
                        },
                        Point {
                            x: glyph.advance,
                            y: y(position - thickness / 2.0),
                        },
                    );
                }
                // Bolder letters grow to the right and upwards.
                let offset = Point {
                    x: bolder.x,
                    y: -bolder.y,
                };
                place(&glyph_path(font, parts, format, self.scale), offset)
            }
        };
        let decoration = place(&decoration, zero);
        if bolder != zero {
            letters.pieces.extend(finish(stroke(&contours, bolder)));
        }
        if format.border_style != BorderStyle::Outline {
            outline
                .pieces
                .extend(finish(place(&box_around(glyph, format, border), zero)));
        } else if border != zero {
            let width = Point {
                x: border.x + bolder.x,
                y: border.y + bolder.y,
            };
            outline.pieces.extend(finish(stroke(&contours, width)));
            outline.pieces.extend(finish(stroke(&decoration, border)));
            outline.pieces.extend(finish(decoration.clone()));
            outline.contours.extend(finish(contours.clone()));
        }
        letters.contours.extend(finish(contours));
        letters.pieces.extend(finish(decoration));
    }

    fn projection(&self, glyph: &Glyph, format: &Format, shadow: Point) -> Projection {
        // The center moves against the shadow, so that the shadow is what
        // turns around the point that was asked for.
        let center = Point {
            x: self.center.x - shadow.x / self.scale.aspect,
            y: self.center.y - shadow.y,
        };
        Projection::new(glyph, format, center, self.scale)
    }
}

/// The box behind a glyph. Its size is multiplied with the stretching of the
/// text a second time, because the original renderer did so.
fn box_around(glyph: &Glyph, format: &Format, border: Point) -> Path {
    let is_drawing = matches!(glyph.shape, Shape::Drawing(_));
    let twice = if is_drawing {
        Point { x: 1.0, y: 1.0 }
    } else {
        format.scale
    };
    let border = Point {
        x: (border.x * twice.x).max(1.0),
        y: (border.y * twice.y).max(1.0),
    };
    let mut path = Path::default();
    path.rect(
        Point {
            x: -border.x,
            y: -glyph.ascent - border.y,
        },
        Point {
            x: glyph.advance * twice.x + border.x,
            y: -glyph.ascent + (glyph.ascent + glyph.descent) * twice.y + border.y,
        },
    );
    path
}

/// Removes the letters from an outline.
fn cut_out(outline: &mut Mask, letters: &Mask) {
    let common = outline.area.intersect(&letters.area);
    if common.width() == 0 {
        return;
    }
    for y in common.y0..common.y1 {
        let letters = letters.row(y, common.x0, common.x1);
        let outline = outline.row_mut(y, common.x0, common.x1);
        for (o, l) in outline.iter_mut().zip(letters) {
            // Where an edge is partly covered by both, half of the letter is
            // taken off, so that no gap shows between them.
            *o = if *o > *l { *o - *l / 2 } else { 0 };
        }
    }
}

impl Layer {
    pub(super) fn paint(&self, frame: &mut Frame) {
        let Window {
            limits,
            hole,
            shape,
        } = &self.window;
        let area = self.mask.0.area.intersect(limits);
        let (color, opacity) = self.color;
        let width = frame.width as usize;
        let color = [color.r, color.g, color.b, 255];
        let mut row = vec![0; area.width()];
        for y in area.y0..area.y1 {
            row.copy_from_slice(self.mask.0.row(y, area.x0, area.x1));
            if opacity < 255 {
                for v in &mut row {
                    *v = divide(u32::from(*v) * u32::from(opacity)) as u8;
                }
            }
            if (hole.y0..hole.y1).contains(&y) {
                let column = |x: i32| (x.clamp(area.x0, area.x1) - area.x0) as usize;
                let (start, end) = (column(hole.x0), column(hole.x1));
                row[start..end.max(start)].fill(0);
            }
            if let Some((inverse, shape)) = shape {
                for (x, v) in (area.x0..).zip(&mut row) {
                    let inside = u32::from(shape.0.at(x, y));
                    let part = if *inverse { 255 - inside } else { inside };
                    *v = divide(u32::from(*v) * part) as u8;
                }
            }
            let start = (y as usize * width + area.x0 as usize) * 4;
            let pixels = frame.pixels[start..start + row.len() * 4].chunks_exact_mut(4);
            for (pixel, alpha) in pixels.zip(&row) {
                match *alpha {
                    0 => {}
                    255 => pixel.copy_from_slice(&color),
                    alpha => {
                        let alpha = u32::from(alpha);
                        for (old, new) in pixel.iter_mut().zip(color) {
                            // Both parts together are at most 255.
                            let sum = u32::from(new) * alpha + u32::from(*old) * (255 - alpha);
                            *old = divide(sum) as u8;
                        }
                    }
                }
            }
        }
    }
}

/// Divides by 255 and rounds.
fn divide(value: u32) -> u32 {
    (value + 127) / 255
}
