use super::Frame;
use super::format::{Format, faded};
use super::layout::{Glyph, Layout, Shape, glyph_path};
use crate::color::{Color, Rgb};
use crate::drawing::Point;
use crate::font::FontSet;
use crate::path::{Path, Polygon, stroke};
use crate::raster::{Area, Mask, fill};
use crate::script::BorderStyle;

/// How much a font has to be lighter than wanted to be made bolder.
const WEIGHT_TOLERANCE: u16 = 150;

/// The three layers of a run of text that looks the same.
#[derive(Default)]
struct Masks {
    fill: Mask,
    outline: Mask,
    shadow: Mask,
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
            let [x0, y0, x1, y1] = clip.rect.map(f64::from);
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

        // Within an event, all shadows are behind all outlines, and those are
        // behind all letters.
        let runs: Vec<(&Format, Masks)> = self
            .runs()
            .map(|run| {
                let format = &self.content.formats[run[0].format];
                (format, self.masks(run, format, fonts, limits))
            })
            .collect();
        let mut paint = |layer: fn(&Masks) -> &Mask, color: fn(&Format) -> Color| {
            for (format, masks) in &runs {
                let color = faded(color(format), self.content.fade);
                blend(frame, layer(masks), limits, hole, color);
            }
        };
        paint(|masks| &masks.shadow, |format| format.shadow);
        paint(|masks| &masks.outline, |format| format.outline);
        paint(|masks| &masks.fill, |format| format.fill);
    }

    /// Glyphs next to each other that look the same.
    fn runs(&self) -> impl Iterator<Item = &[Glyph]> {
        let ends = self.lines.iter().skip(1).copied();
        let ends = ends.chain(std::iter::once(self.glyphs.len()));
        let lines = self.lines.iter().zip(ends);
        lines.flat_map(|(start, end)| {
            let is_drawing = |glyph: &Glyph| matches!(glyph.shape, Shape::Drawing(_));
            self.glyphs[*start..end]
                .chunk_by(move |a, b| a.format == b.format && !is_drawing(a) && !is_drawing(b))
        })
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
        let limits = limits.grown(reach(shadow.x).max(reach(shadow.y)));
        let near = limits.grown(reach(border.x).max(reach(border.y)));
        let mut letters = Parts::default();
        let mut outline = Parts::default();
        for glyph in run.iter().filter(|glyph| !glyph.skip) {
            // Lines can be much longer than the screen is wide.
            if !boxed && !self.is_near(glyph, format, near) {
                continue;
            }
            self.add_glyph(glyph, format, fonts, border, &mut letters, &mut outline);
        }
        let mut masks = Masks {
            fill: letters.fill(limits),
            ..Masks::default()
        };
        if has_border || (boxed && has_shadow) {
            masks.outline = outline.fill(limits);
        }
        // The outline goes on behind the letters only if they hide it. Its
        // shadow has the letters cut out only if they are invisible.
        let hidden = boxed || (format.fill.alpha == 0 && self.content.fade == 0);
        let invisible = !boxed && format.fill.alpha == 255;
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
        letters: &mut Parts,
        outline: &mut Parts,
    ) {
        let aspect = self.scale.aspect;
        let place = |path: &Path, offset: Point| {
            path.placed(
                Point { x: aspect, y: 1.0 },
                Point {
                    x: (glyph.x + offset.x) * aspect,
                    y: glyph.y + offset.y,
                },
            )
            .flatten()
        };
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
            let bolder = Point {
                x: bolder.x * aspect,
                y: bolder.y,
            };
            letters.pieces.extend(stroke(&contours, bolder));
        }
        if format.border_style != BorderStyle::Outline {
            outline
                .pieces
                .extend(place(&self.box_around(glyph, format, border), zero));
        } else if border != zero {
            let width = Point {
                x: border.x + bolder.x * aspect,
                y: border.y + bolder.y,
            };
            outline.pieces.extend(stroke(&contours, width));
            outline.pieces.extend(stroke(&decoration, border));
            outline.pieces.extend_from_slice(&decoration);
            outline.contours.extend_from_slice(&contours);
        }
        letters.contours.extend(contours);
        letters.pieces.extend(decoration);
    }

    /// The box behind a glyph. Its size is multiplied with the stretching of
    /// the text a second time, because the original renderer did so.
    fn box_around(&self, glyph: &Glyph, format: &Format, border: Point) -> Path {
        let is_drawing = matches!(glyph.shape, Shape::Drawing(_));
        let twice = if is_drawing {
            Point { x: 1.0, y: 1.0 }
        } else {
            format.scale
        };
        let border = Point {
            x: (border.x / self.scale.aspect * twice.x).max(1.0),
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

/// Paints a mask in one colour over the frame, inside the limits but not in
/// the hole.
fn blend(frame: &mut Frame, mask: &Mask, limits: Area, hole: Area, (color, opacity): (Rgb, u8)) {
    let area = mask.area.intersect(&limits);
    if opacity == 0 || area.width() == 0 {
        return;
    }
    let width = frame.width as usize;
    let Area { x0, x1, .. } = area;
    let color = [color.r, color.g, color.b, 255].map(u32::from);
    for y in area.y0..area.y1 {
        let start = (y as usize * width + x0 as usize) * 4;
        let row = &mut frame.pixels[start..start + area.width() * 4];
        let hole = if (hole.y0..hole.y1).contains(&y) {
            hole.x0..hole.x1
        } else {
            0..0
        };
        let columns = (x0..x1).zip(mask.row(y, x0, x1));
        for ((x, coverage), pixel) in columns.zip(row.chunks_exact_mut(4)) {
            if *coverage == 0 || hole.contains(&x) {
                continue;
            }
            let alpha = divide(u32::from(*coverage) * u32::from(opacity));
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
