use super::Frame;
use super::format::{Format, faded};
use super::layout::{Glyph, Highlight, Layout, Shape, glyph_path};
use super::project::Projection;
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
#[derive(Default)]
struct Masks {
    fill: Mask,
    outline: Mask,
    shadow: Mask,
    /// Where the part that karaoke has reached ends, if it is inside.
    reached: f64,
}

/// Where to paint.
struct Window<'a> {
    limits: Area,
    /// Nothing is painted in here.
    hole: Area,
    /// A mask to paint in, or not to paint in if the flag is set.
    shape: Option<(bool, &'a Mask)>,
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

impl Layout {
    pub(super) fn draw(&self, fonts: &FontSet, frame: &mut Frame) {
        let screen = Area {
            x0: 0,
            y0: 0,
            x1: frame.width as i32,
            y1: frame.height as i32,
        };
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
        let shape = self.content.shape_clip.as_ref().map(|clip| {
            let scale = Point {
                x: self.scale.x,
                y: self.scale.y,
            };
            let polygons = clip.path.placed(scale, Point::default()).flatten();
            (clip.inverse, fill(&[&polygons], limits))
        });
        let window = Window {
            limits,
            hole,
            shape: shape.as_ref().map(|(inverse, mask)| (*inverse, mask)),
        };

        let runs: Vec<(&[Glyph], &Format, Masks)> = self
            .glyphs
            .chunk_by(|_, next| !next.starts_run)
            .map(|run| {
                let format = &self.content.formats[run[0].format];
                (run, format, self.masks(run, format, fonts, limits))
            })
            .collect();
        let color = |color: Color| faded(color, self.content.fade);
        // Within an event, all shadows are behind all outlines, and those are
        // behind all letters.
        for (_, format, masks) in &runs {
            blend(frame, &masks.shadow, &window, color(format.shadow));
        }
        for (run, format, masks) in &runs {
            let waits = run[0].highlight.is_some_and(|highlight| {
                highlight.kind == KaraokeKind::Outline && highlight.reached < 0.0
            });
            if !waits {
                blend(frame, &masks.outline, &window, color(format.outline));
            }
        }
        for (run, format, masks) in &runs {
            let (mut left, mut right) = (color(format.fill), color(format.secondary));
            if run[0].highlight.is_some_and(|highlight| highlight.reversed) {
                std::mem::swap(&mut left, &mut right);
            }
            // The cast keeps infinite values inside the range.
            let middle = masks.reached.round() as i32;
            let part = |x0: i32, x1: i32| Window {
                limits: Area {
                    x0: x0.max(limits.x0),
                    x1: x1.min(limits.x1),
                    ..limits
                },
                ..window
            };
            blend(frame, &masks.fill, &part(limits.x0, middle), left);
            blend(frame, &masks.fill, &part(middle, limits.x1), right);
        }
    }

    fn masks(&self, run: &[Glyph], format: &Format, fonts: &FontSet, limits: Area) -> Masks {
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
        let sweep = run[0]
            .highlight
            .filter(|highlight| highlight.reached.is_finite());
        for glyph in run.iter().filter(|glyph| !glyph.skip) {
            let projection = self.projection(glyph, format, shadow);
            // Lines can be much longer than the screen is wide.
            let simple = matches!(projection, Projection::Move { .. });
            if simple && !boxed && sweep.is_none() && !self.is_near(glyph, format, near) {
                continue;
            }
            let ends = (&mut letters, &mut outline);
            self.add_glyph(glyph, format, fonts, border, &projection, ends);
        }
        let reached = match run[0].highlight {
            None => f64::INFINITY,
            Some(Highlight { reached, .. }) if reached.is_infinite() => reached,
            Some(Highlight { reached, .. }) => {
                // The distance counts from the glyph, not from a space before it.
                let first = run.iter().find(|glyph| !glyph.skip);
                let reached = first
                    .and_then(|glyph| glyph.highlight)
                    .map_or(reached, |highlight| highlight.reached);
                letters.left() + reached * self.scale.aspect
            }
        };
        let mut masks = Masks {
            fill: letters.fill(limits),
            reached,
            ..Masks::default()
        };
        let soften = |mask: &mut Mask| {
            if blur != Point::default() {
                *mask = blur::gaussian(mask, blur.x, blur.y).cut(limits);
            }
            if format.edge_blur > 0 {
                *mask = blur::edges(mask, format.edge_blur).cut(limits);
            }
        };
        if !has_border || boxed {
            soften(&mut masks.fill);
        }
        if has_border || (boxed && has_shadow) {
            masks.outline = outline.fill(limits);
            soften(&mut masks.outline);
        }
        // The outline goes on behind the letters only if they hide it. Its
        // shadow has the letters cut out only if they are invisible.
        let opaque = format.fill.alpha == 0 && format.secondary.alpha == 0;
        let hidden = boxed || (opaque && self.content.fade == 0);
        let changes = run[0]
            .highlight
            .is_some_and(|highlight| highlight.kind != KaraokeKind::Instant);
        let invisible = !boxed && !changes && format.fill.alpha == 255;
        if has_border && invisible {
            cut_out(&mut masks.outline, &masks.fill);
        }
        if has_border || (boxed && has_shadow) {
            masks.shadow = masks.outline.moved(shadow, limits);
        } else if !invisible {
            masks.shadow = masks.fill.moved(shadow, limits);
        }
        if !has_shadow {
            masks.shadow = Mask::default();
        }
        if has_border && !hidden && !invisible {
            cut_out(&mut masks.outline, &masks.fill);
        }
        masks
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
            Shape::Glyph { font, id } => {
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
                place(&glyph_path(font, *id, format, self.scale), offset)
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

/// Paints a mask in one colour over the frame.
fn blend(frame: &mut Frame, mask: &Mask, window: &Window, (color, opacity): (Rgb, u8)) {
    let area = mask.area.intersect(&window.limits);
    if opacity == 0 || area.width() == 0 {
        return;
    }
    let width = frame.width as usize;
    let Area { x0, x1, .. } = area;
    let color = [color.r, color.g, color.b, 255].map(u32::from);
    for y in area.y0..area.y1 {
        let start = (y as usize * width + x0 as usize) * 4;
        let row = &mut frame.pixels[start..start + area.width() * 4];
        let hole = if (window.hole.y0..window.hole.y1).contains(&y) {
            window.hole.x0..window.hole.x1
        } else {
            0..0
        };
        let columns = (x0..x1).zip(mask.row(y, x0, x1));
        for ((x, coverage), pixel) in columns.zip(row.chunks_exact_mut(4)) {
            if *coverage == 0 || hole.contains(&x) {
                continue;
            }
            let mut alpha = divide(u32::from(*coverage) * u32::from(opacity));
            if let Some((inverse, shape)) = window.shape {
                let inside = u32::from(shape.at(x, y));
                alpha = divide(alpha * if inverse { 255 - inside } else { inside });
            }
            for (old, new) in pixel.iter_mut().zip(color) {
                // Both parts together are at most 255.
                *old = divide(new * alpha + u32::from(*old) * (255 - alpha)) as u8;
            }
        }
    }
}

/// Divides by 255 and rounds.
fn divide(value: u32) -> u32 {
    (value + 127) / 255
}
