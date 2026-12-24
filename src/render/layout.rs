use std::collections::HashMap;

use super::Scale;
use super::format::{Content, Format, Symbol};
use crate::drawing::{DrawCommand, Point};
use crate::font::{Font, FontSet};
use crate::path::{Bounds, Path};
use crate::raster::Area;
use crate::script::{Event, Script, WrapStyle};

/// The slope that stands in for a missing italic font.
const SLANT: f64 = 0.2125;

/// Letters larger than this many pixels are left out. They take long to draw
/// and are the result of a mistake or of a broken font.
const MAX_SIZE: f64 = 32768.0;

/// Where the shape of a glyph comes from.
#[derive(Clone, Debug)]
pub(super) enum Shape {
    /// Nothing to draw, such as a line break.
    None,
    Glyph {
        font: usize,
        id: u16,
    },
    Drawing(Path),
}

/// A letter or drawing in its place. Measures are in pixels, with y downwards,
/// but before the correction for pixels that are not square.
#[derive(Clone, Debug)]
pub(super) struct Glyph {
    pub(super) shape: Shape,
    pub(super) format: usize,
    pub(super) advance: f64,
    pub(super) ascent: f64,
    pub(super) descent: f64,
    /// The start of the baseline.
    pub(super) x: f64,
    pub(super) y: f64,
    /// The left and right edge of the shape, from there.
    pub(super) edges: (f64, f64),
    /// The character. Drawings use U+FFFC.
    symbol: char,
    /// Space at the start or end of a line.
    pub(super) skip: bool,
}

/// An event, ready to be drawn.
#[derive(Debug)]
pub(super) struct Layout {
    pub(super) content: Content,
    pub(super) glyphs: Vec<Glyph>,
    /// The first glyph of each line.
    pub(super) lines: Vec<usize>,
    pub(super) scale: Scale,
    /// Whether the script says where to put it.
    pub(super) positioned: bool,
    /// Whether it moves up to avoid others, rather than down.
    pub(super) moves_up: bool,
    /// The space it takes up.
    pub(super) area: Area,
}

#[derive(Clone, Copy, PartialEq)]
enum Break {
    Soft,
    Hard,
}

/// Rounds to the precision that font renderers work with.
fn round(value: f64) -> f64 {
    (value * 64.0).round() / 64.0
}

impl Format {
    /// Pixels per font unit before the text is stretched. The font size is the
    /// distance from the highest to the lowest point of the font.
    pub(super) fn font_scale(&self, font: &Font, scale: Scale) -> f64 {
        self.font_size * scale.y / (font.ascent + font.descent)
    }
}

impl Layout {
    /// Returns `None` if there is nothing to show.
    pub(super) fn new(
        script: &Script,
        event: &Event,
        time: i64,
        fonts: &FontSet,
        scale: Scale,
    ) -> Option<Self> {
        let style = script.style(&event.style);
        let content = Content::new(script, event, &style, time);
        let mut glyphs = shape(&content, fonts, scale)?;

        let (play_x, play_y) = script.info.play_res();
        let across = |x: f64| x * scale.x / scale.aspect;
        let margin = |own: i32, style: i32| f64::from(if own == 0 { style } else { own });
        let left = across(margin(event.margin_l, style.margin_l));
        let right = across(f64::from(play_x) - margin(event.margin_r, style.margin_r));
        let margin_v = margin(event.margin_v, style.margin_v);
        let width = right - left;

        let lines = wrap(&mut glyphs, width, content.wrap);
        trim(&mut glyphs, &lines);
        let height = place_lines(&mut glyphs, &lines);
        let (column, row) = ((content.alignment - 1) % 3, (content.alignment - 1) / 3);
        align(&mut glyphs, &lines, width, column);

        // The rectangle around the text, where the first baseline is at zero.
        let top = -height.first_ascent;
        let bottom = top + height.total;
        let mut x_range: Option<(f64, f64)> = None;
        for glyph in glyphs.iter().filter(|glyph| !glyph.skip) {
            let end = glyph.x + glyph.advance;
            let (min, max) = x_range.unwrap_or((glyph.x, end));
            x_range = Some((min.min(glyph.x), max.max(end)));
        }
        let (x_min, x_max) = x_range.unwrap_or_default();

        let (x, y) = if let Some(p) = content.position {
            let anchor_x = [x_min, f64::midpoint(x_min, x_max), x_max][usize::from(column)];
            let anchor_y = [bottom, f64::midpoint(top, bottom), top][usize::from(row)];
            (across(p.x) - anchor_x, p.y * scale.y - anchor_y)
        } else {
            let y = match row {
                0 => (f64::from(play_y) - margin_v) * scale.y - bottom,
                1 => f64::from(play_y) / 2.0 * scale.y - f64::midpoint(top, bottom),
                _ => margin_v * scale.y - top,
            };
            (left, y)
        };
        for glyph in &mut glyphs {
            glyph.x += x;
            glyph.y += y;
        }

        let formats = &content.formats;
        let border = |range: &[Glyph], get: fn(&Format) -> f64, scale: f64| {
            let widest = range
                .iter()
                .filter(|glyph| !glyph.skip)
                .map(|glyph| get(&formats[glyph.format]))
                .fold(0.0, f64::max);
            (widest * scale + 0.5).floor()
        };
        let second = lines.get(1).copied().unwrap_or(glyphs.len());
        let last = lines.last().copied().unwrap_or(0);
        let border_top = border(&glyphs[..second], |f| f.border.y, scale.border_y);
        let border_bottom = border(&glyphs[last..], |f| f.border.y, scale.border_y);
        let border_x = border(&glyphs, |f| f.border.x, scale.border_x);
        // The casts round towards zero and cannot overflow.
        let y0 = (y + top - border_top) as i32;
        let x0 = ((x + x_min) * scale.aspect - border_x + 0.5) as i32;
        let area = Area {
            x0,
            y0,
            x1: x0.saturating_add(((x_max - x_min) * scale.aspect + 2.0 * border_x + 0.5) as i32),
            y1: y0.saturating_add((height.total + border_top + border_bottom) as i32),
        };
        Some(Self {
            positioned: content.position.is_some(),
            moves_up: row == 0,
            content,
            glyphs,
            lines,
            scale,
            area,
        })
    }

    /// Moves everything down by whole pixels.
    pub(super) fn shift(&mut self, by: i32) {
        self.area.y0 += by;
        self.area.y1 += by;
        for glyph in &mut self.glyphs {
            glyph.y += f64::from(by);
        }
    }
}

/// Chooses fonts and glyphs, and lines them up without line breaks.
fn shape(content: &Content, fonts: &FontSet, scale: Scale) -> Option<Vec<Glyph>> {
    let mut chosen: HashMap<(usize, char), usize> = HashMap::new();
    let mut font_for = |format: usize, c: char| {
        // Line breaks have the height of a space.
        let c = if c == '\n' { ' ' } else { c };
        if let Some(font) = chosen.get(&(format, c)) {
            return Some(*font);
        }
        let wanted = &content.formats[format];
        let font = fonts.find(&wanted.font_name, wanted.weight, wanted.italic, c)?;
        chosen.insert((format, c), font);
        Some(font)
    };
    let mut glyphs: Vec<Glyph> = Vec::with_capacity(content.symbols.len());
    // The font of each glyph that has one, for finding runs.
    let mut run: Vec<(u16, usize)> = Vec::new();
    let mut run_font = None;
    for (i, (symbol, index)) in content.symbols.iter().enumerate() {
        let format = &content.formats[*index];
        match symbol {
            Symbol::Char(c) => {
                let font = font_for(*index, *c);
                let same = i > 0 && glyphs[i - 1].format == *index && run_font == font;
                if !same || *c == '\n' {
                    finish_run(&mut run, run_font, content, fonts, scale, &mut glyphs);
                    run_font = font;
                }
                let mut glyph = Glyph {
                    shape: Shape::None,
                    format: *index,
                    advance: 0.0,
                    ascent: 0.0,
                    descent: 0.0,
                    x: 0.0,
                    y: 0.0,
                    edges: (0.0, 0.0),
                    symbol: *c,
                    skip: false,
                };
                if let Some(index) = font {
                    let font = fonts.get(index);
                    let size = format.font_scale(font, scale) * format.scale.y;
                    glyph.ascent = round(font.ascent * size);
                    glyph.descent = round(font.descent * size);
                    if *c != '\n' {
                        run.push((font.glyph(*c).unwrap_or(0), i));
                    }
                }
                glyphs.push(glyph);
            }
            Symbol::Drawing {
                commands,
                scale: factor,
                baseline_offset,
            } => {
                finish_run(&mut run, run_font, content, fonts, scale, &mut glyphs);
                run_font = None;
                glyphs.push(drawing(
                    commands,
                    Point {
                        x: format.scale.x * factor * scale.x / scale.aspect,
                        y: format.scale.y * factor * scale.y,
                    },
                    *baseline_offset,
                    *index,
                ));
            }
        }
    }
    finish_run(&mut run, run_font, content, fonts, scale, &mut glyphs);
    // An upright letter must not touch the slanted one before it.
    for i in 1..glyphs.len() {
        let italic = |glyph: &Glyph| content.formats[glyph.format].italic;
        if italic(&glyphs[i - 1]) && !italic(&glyphs[i]) {
            let last = glyphs[..i]
                .iter()
                .rposition(|glyph| glyph.edges.1 > glyph.edges.0 || !italic(glyph));
            if let Some(glyph) = last.map(|last| &mut glyphs[last]) {
                glyph.advance = glyph.advance.max(glyph.edges.1);
            }
        }
    }
    let mut x = 0.0;
    for glyph in &mut glyphs {
        let format = &content.formats[glyph.format];
        if !matches!(glyph.shape, Shape::Drawing(_)) && glyph.symbol != '\n' {
            glyph.advance += round(format.spacing * scale.x / scale.aspect * format.scale.x);
        }
        glyph.x = x;
        x += glyph.advance;
    }
    (!glyphs.is_empty()).then_some(glyphs)
}

/// Turns characters that share a font and a format into glyphs.
fn finish_run(
    run: &mut Vec<(u16, usize)>,
    font: Option<usize>,
    content: &Content,
    fonts: &FontSet,
    scale: Scale,
    glyphs: &mut [Glyph],
) {
    let (Some(index), Some((_, first))) = (font, run.first()) else {
        run.clear();
        return;
    };
    let font = fonts.get(index);
    let format = &content.formats[glyphs[*first].format];
    font.substitute(run, format.spacing == 0.0);
    let size = format.font_scale(font, scale);
    for (id, i) in run.drain(..) {
        let glyph = &mut glyphs[i];
        glyph.advance = round(font.advance(id) * size * format.scale.x);
        glyph.shape = Shape::Glyph { font: index, id };
        if let Some(bounds) = glyph_path(font, id, format, scale).bounds() {
            glyph.edges = (bounds.min.x, bounds.max.x);
        }
    }
}

/// The shape of a glyph in pixels, with its baseline starting at zero.
pub(super) fn glyph_path(font: &Font, id: u16, format: &Format, scale: Scale) -> Path {
    let size = format.font_scale(font, scale);
    let pixels = font.units_per_em * size * format.scale.x.max(format.scale.y);
    if pixels > MAX_SIZE {
        return Path::default();
    }
    let mut path = font.outline(id);
    if format.italic && !font.italic {
        for segment in &mut path.segments {
            use crate::path::Segment::{Curve, Line, Move};
            let slant = |p: &mut Point| p.x += p.y * SLANT;
            match segment {
                Move(p) | Line(p) => slant(p),
                Curve(a, b, p) => [a, b, p].into_iter().for_each(slant),
            }
        }
    }
    let factor = Point {
        x: size * format.scale.x,
        y: -size * format.scale.y,
    };
    path.placed(factor, Point::default())
}

fn drawing(commands: &[DrawCommand], scale: Point, baseline_offset: f64, format: usize) -> Glyph {
    let path = Path::from_drawing(commands);
    // Points that the pen only moves to count for the size as well.
    let mut all = path.clone();
    for command in commands {
        if let DrawCommand::Move(p) | DrawCommand::MoveOpen(p) = command {
            all.move_to(*p);
        }
    }
    let zero = Point::default();
    let bounds = all.bounds().unwrap_or(Bounds {
        min: zero,
        max: zero,
    });
    let ascent = (bounds.max.y - bounds.min.y - baseline_offset) * scale.y;
    Glyph {
        shape: Shape::Drawing(path.placed(scale, Point { x: 0.0, y: -ascent })),
        format,
        advance: round((bounds.max.x - bounds.min.x) * scale.x),
        ascent,
        descent: baseline_offset * scale.y,
        x: 0.0,
        y: 0.0,
        edges: (bounds.min.x * scale.x, bounds.max.x * scale.x),
        symbol: '\u{fffc}',
        skip: false,
    }
}

/// Decides where lines start, and returns the first glyph of each.
fn wrap(glyphs: &mut [Glyph], width: f64, style: WrapStyle) -> Vec<usize> {
    let mut lines = vec![(0, Break::Hard)];
    let mut last_space = None;
    for (i, glyph) in glyphs.iter().enumerate() {
        let start = &glyphs[lines[lines.len() - 1].0];
        let length = glyph.x + glyph.edges.1 - start.x - start.edges.0;
        let mut at = None;
        if glyph.symbol == '\n' {
            at = Some((i + 1, Break::Hard));
        } else if length >= width && glyph.symbol != ' ' && style != WrapStyle::None {
            at = last_space.map(|space| (space + 1, Break::Soft));
        }
        if glyph.symbol == ' ' {
            last_space = Some(i);
        }
        if let Some((start, kind)) = at
            && start < glyphs.len()
        {
            lines.push((start, kind));
            last_space = None;
        }
    }
    if matches!(style, WrapStyle::Even | WrapStyle::EvenLower) {
        balance(glyphs, &mut lines);
    }
    lines.into_iter().map(|(start, _)| start).collect()
}

/// Moves words to the next line while that makes the two more equal.
fn balance(glyphs: &[Glyph], lines: &mut [(usize, Break)]) {
    let length = |from: usize, last: usize| {
        let (from, last) = (&glyphs[from], &glyphs[last]);
        last.x + last.edges.1 - from.x - from.edges.0
    };
    // The last glyph before `end` that is not a space.
    let last_letter = |start: usize, end: usize| {
        (start + 1..end)
            .rev()
            .find(|i| glyphs[*i].symbol != ' ')
            .unwrap_or(start)
    };
    // Each round moves at least one word, so this many are always enough.
    for _ in 0..glyphs.len() {
        let mut changed = false;
        for i in 1..lines.len() {
            let (start, (middle, kind)) = (lines[i - 1].0, lines[i]);
            if kind != Break::Soft {
                continue;
            }
            let end = lines.get(i + 1).map_or(glyphs.len(), |line| line.0);
            let first_end = last_letter(start, middle);
            let Some(space) = (start + 1..first_end)
                .rev()
                .find(|i| glyphs[*i].symbol == ' ')
            else {
                continue;
            };
            let second_end = last_letter(middle, end);
            let old = length(start, first_end) - length(middle, second_end);
            let new = length(start, last_letter(start, space)) - length(space + 1, second_end);
            if new.abs() < old.abs() {
                lines[i].0 = space + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// The glyphs of each line.
fn ranges(lines: &[usize], end: usize) -> impl Iterator<Item = std::ops::Range<usize>> {
    let ends = lines.iter().skip(1).copied().chain(std::iter::once(end));
    lines
        .iter()
        .copied()
        .zip(ends)
        .map(|(start, end)| start..end)
}

fn trim(glyphs: &mut [Glyph], lines: &[usize]) {
    let blank = |glyph: &&mut Glyph| matches!(glyph.symbol, ' ' | '\n');
    for range in ranges(lines, glyphs.len()) {
        let line = &mut glyphs[range];
        line.iter_mut()
            .take_while(blank)
            .for_each(|g| g.skip = true);
        line.iter_mut()
            .rev()
            .take_while(blank)
            .for_each(|g| g.skip = true);
    }
}

struct Height {
    first_ascent: f64,
    total: f64,
}

/// Puts lines below each other. The baseline of the first one is at zero.
fn place_lines(glyphs: &mut [Glyph], lines: &[usize]) -> Height {
    let mut height = Height {
        first_ascent: 0.0,
        total: 0.0,
    };
    for (i, range) in ranges(lines, glyphs.len()).enumerate() {
        let line = &mut glyphs[range];
        let empty = line.iter().all(|glyph| glyph.skip);
        // A line with nothing at all has half the usual height.
        let factor = if line.iter().all(|glyph| glyph.symbol == '\n') {
            0.5
        } else {
            1.0
        };
        let (mut ascent, mut descent) = (0.0f64, 0.0f64);
        for glyph in line.iter().filter(|glyph| empty || !glyph.skip) {
            ascent = ascent.max(glyph.ascent * factor);
            descent = descent.max(glyph.descent * factor);
        }
        if i == 0 {
            height.first_ascent = ascent;
        }
        let baseline = height.total + ascent - height.first_ascent;
        height.total += ascent + descent;
        let mut x = 0.0;
        for glyph in line {
            glyph.x = x;
            glyph.y = baseline;
            if !glyph.skip {
                x += glyph.advance;
            }
        }
    }
    height
}

fn align(glyphs: &mut [Glyph], lines: &[usize], width: f64, column: u8) {
    for range in ranges(lines, glyphs.len()) {
        let line = &mut glyphs[range];
        let length: f64 = line.iter().filter(|g| !g.skip).map(|g| g.advance).sum();
        let shift = (width - length) * f64::from(column) / 2.0;
        line.iter_mut().for_each(|glyph| glyph.x += shift);
    }
}
