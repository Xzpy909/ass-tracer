use std::collections::HashMap;

use super::Scale;
use super::format::{Content, Format, Item, Karaoke, Symbol};
use crate::drawing::{DrawCommand, Point};
use crate::font::{Font, FontSet};
use crate::path::{Bounds, Path};
use crate::raster::Area;
use crate::script::{Effect, Event, Script, WrapStyle};
use crate::tags::KaraokeKind;

/// The slope that stands in for a missing italic font.
const SLANT: f64 = 0.2125;

/// Letters larger than this many pixels are left out. They take long to draw
/// and are the result of a mistake or of a broken font.
const MAX_SIZE: f64 = 32768.0;

/// Where the shape of a glyph comes from.
#[derive(Clone, Debug, PartialEq)]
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
#[derive(Clone, Debug, PartialEq)]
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
    /// Whether it is drawn apart from the one before.
    pub(super) starts_run: bool,
    karaoke: Karaoke,
    pub(super) highlight: Option<Highlight>,
}

impl Glyph {
    /// The glyph without anything that depends on karaoke or on the rest of
    /// the event.
    pub(super) fn plain(&self) -> Self {
        Self {
            format: 0,
            starts_run: false,
            karaoke: Karaoke::default(),
            highlight: None,
            ..self.clone()
        }
    }
}

/// How far karaoke has come.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Highlight {
    pub(super) kind: KaraokeKind,
    /// Everything up to this distance from the glyph has been reached. It is
    /// infinite when that is all or nothing.
    pub(super) reached: f64,
    /// Whether it is the right side that has been reached.
    pub(super) reversed: bool,
}

/// An event, ready to be drawn.
#[derive(Debug)]
pub(super) struct Layout {
    pub(super) content: Content,
    pub(super) glyphs: Vec<Glyph>,
    pub(super) scale: Scale,
    /// The point that rotations turn around.
    pub(super) center: Point,
    /// The rows of the screen that scrolling text appears in.
    pub(super) rows: Option<(i32, i32)>,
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
        let mut content = Content::new(script, event, &style, time);
        let effect = event.effect();
        if effect.is_some() {
            content.movable = false;
        }
        let banner = matches!(effect, Some(Effect::Banner { .. }));
        if banner {
            content.wrap = WrapStyle::None;
        }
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
        highlight(&mut glyphs, &content.formats, (time - event.start) as f64);
        let (column, row) = ((content.alignment - 1) % 3, (content.alignment - 1) / 3);
        align(&mut glyphs, &lines, width, column);
        if banner {
            // It starts at its left edge, whatever the alignment.
            let edge = glyphs
                .iter()
                .filter(|glyph| !glyph.skip)
                .map(|glyph| glyph.x);
            let edge = edge.fold(f64::INFINITY, f64::min);
            glyphs.iter_mut().for_each(|glyph| glyph.x -= edge);
        }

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

        let column_x = if banner { 0 } else { column };
        let anchor_x = [x_min, f64::midpoint(x_min, x_max), x_max][usize::from(column_x)];
        let anchor_y = [bottom, f64::midpoint(top, bottom), top][usize::from(row)];
        let (mut x, mut y) = if let Some(p) = content.position {
            (across(p.x) - anchor_x, p.y * scale.y - anchor_y)
        } else {
            let y = match row {
                0 => (f64::from(play_y) - margin_v) * scale.y - bottom,
                1 => f64::from(play_y) / 2.0 * scale.y - f64::midpoint(top, bottom),
                _ => margin_v * scale.y - top,
            };
            (left, y)
        };
        let mut rows = None;
        let elapsed = (time - event.start) as f64;
        // Scrolling is never faster than one pixel of the video at a time.
        let shift =
            |delay: i32, unit: f64| elapsed / ((f64::from(delay) / unit).max(1.0).floor() * unit);
        match effect {
            Some(Effect::Banner {
                delay,
                left_to_right,
            }) => {
                let shift = shift(delay, scale.blur_x.recip() * scale.x);
                x = if left_to_right {
                    across(shift) - (x_max - x_min)
                } else {
                    across(f64::from(play_x) - shift)
                };
            }
            Some(Effect::Scroll {
                up,
                top: from,
                bottom: to,
                delay,
            }) => {
                let shift = shift(delay, scale.blur_y.recip() * scale.y);
                let to = if from == 0 && to == 0 {
                    f64::from(play_y)
                } else {
                    f64::from(to)
                };
                y = if up {
                    (to - shift) * scale.y - top
                } else {
                    (f64::from(from) + shift) * scale.y - bottom
                };
                rows = Some(((f64::from(from) * scale.y) as i32, (to * scale.y) as i32));
            }
            None => {}
        }
        let center = content.origin.map_or(
            Point {
                x: x + anchor_x,
                y: y + anchor_y,
            },
            |origin| Point {
                x: across(origin.x),
                y: origin.y * scale.y,
            },
        );
        slope(&mut glyphs, &lines, &content.formats);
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
            moves_up: row == 0,
            content,
            glyphs,
            scale,
            center,
            rows,
            area,
        })
    }

    /// Moves everything down by whole pixels.
    pub(super) fn shift(&mut self, by: i32) {
        self.area.y0 += by;
        self.area.y1 += by;
        self.center.y += f64::from(by);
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
    let mut glyphs: Vec<Glyph> = Vec::with_capacity(content.items.len());
    // The font of each glyph that has one, for finding runs.
    let mut run: Vec<(u16, usize)> = Vec::new();
    let mut run_font = None;
    let mut last_kind = None;
    for (i, item) in content.items.iter().enumerate() {
        let Item {
            symbol,
            format: index,
            karaoke,
        } = item;
        let format = &content.formats[*index];
        let is_drawing = |item: &Item| matches!(item.symbol, Symbol::Drawing { .. });
        let starts_run = i == 0
            || glyphs[i - 1].format != *index
            || is_drawing(item)
            || is_drawing(&content.items[i - 1])
            || karaoke.duration != 0
            || (karaoke.kind.is_some() && karaoke.kind != last_kind);
        last_kind = karaoke.kind.or(last_kind);
        match symbol {
            Symbol::Char(c) => {
                let font = font_for(*index, *c);
                if starts_run || run_font != font || *c == '\n' {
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
                    starts_run,
                    karaoke: *karaoke,
                    highlight: None,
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
                    *karaoke,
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
        // What nobody should see must not become an empty box if the font
        // does not have it.
        let blank = match glyph.symbol {
            '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' => Some(0.0),
            '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' => Some(0.0),
            c if id == 0 => space_width(c),
            _ => None,
        };
        if let Some(width) = blank {
            glyph.advance = round(width * font.units_per_em * size * format.scale.x);
            continue;
        }
        glyph.advance = round(font.advance(id) * size * format.scale.x);
        glyph.shape = Shape::Glyph { font: index, id };
        if let Some(bounds) = glyph_path(font, id, format, scale).bounds() {
            glyph.edges = (bounds.min.x, bounds.max.x);
        }
    }
}

/// How wide a special space is, compared to the font size.
fn space_width(c: char) -> Option<f64> {
    Some(match c {
        '\u{2001}' | '\u{2003}' | '\u{3000}' => 1.0,
        '\u{2000}' | '\u{2002}' | '\u{2007}' => 1.0 / 2.0,
        '\u{2004}' => 1.0 / 3.0,
        '\u{a0}' | '\u{2005}' | '\u{2008}' => 1.0 / 4.0,
        '\u{205f}' => 4.0 / 18.0,
        '\u{2009}' => 1.0 / 5.0,
        '\u{2006}' | '\u{202f}' => 1.0 / 6.0,
        '\u{200a}' => 1.0 / 16.0,
        _ => return None,
    })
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

fn drawing(
    commands: &[DrawCommand],
    scale: Point,
    baseline_offset: f64,
    format: usize,
    karaoke: Karaoke,
) -> Glyph {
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
        starts_run: true,
        karaoke,
        highlight: None,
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
        if let Some(first) = line.iter_mut().find(|glyph| !glyph.skip) {
            first.starts_run = true;
        }
    }
}

/// Finds out how far karaoke has come in each run. The time is counted from the
/// start of the event.
///
/// A syllable ends where its run ends. If the look changes inside of it, the
/// rest counts as a new syllable that lasts no time.
fn highlight(glyphs: &mut [Glyph], formats: &[Format], now: f64) {
    let mut kind = None;
    let mut time = 0i64;
    for run in glyphs.chunk_by_mut(|_, next| !next.starts_run) {
        let Karaoke {
            duration,
            skip,
            restart,
            ..
        } = run[0].karaoke;
        kind = run[0].karaoke.kind.or(kind);
        let Some(kind) = kind else {
            continue;
        };
        if restart {
            time = 0;
        }
        let start = time + i64::from(skip);
        let end = start + i64::from(duration);
        time = end;
        // Tags that did not start a run only move the next one.
        let mut later = 0;
        for glyph in &run[1..] {
            if glyph.karaoke.restart {
                time = 0;
                later = 0;
            }
            later += i64::from(glyph.karaoke.skip);
        }
        time += later;

        let (start, end) = (start as f64, end as f64);
        let mut reversed = false;
        let reached = if now < start {
            f64::NEG_INFINITY
        } else if kind != KaraokeKind::Sweep || now >= end {
            f64::INFINITY
        } else {
            let first = run.iter().find(|glyph| !glyph.skip).unwrap_or(&run[0]);
            let last = run.iter().rfind(|glyph| !glyph.skip);
            let last = last.unwrap_or(&run[run.len() - 1]);
            let mut part = (now - start) / (end - start);
            // Upside down text is still read from left to right.
            let turned = formats[run[0].format].rotation[2] % 360.0;
            if turned > 90.0 && turned < 270.0 {
                reversed = true;
                part = 1.0 - part;
            }
            first.x + (last.x + last.advance - first.x) * part
        };
        for glyph in run {
            glyph.highlight = Some(Highlight {
                kind,
                reached: reached - glyph.x,
                reversed,
            });
        }
    }
}

/// Lets the baseline of each run rise or fall with its vertical slant.
fn slope(glyphs: &mut [Glyph], lines: &[usize], formats: &[Format]) {
    for range in ranges(lines, glyphs.len()) {
        let mut down = 0.0;
        for glyph in &mut glyphs[range] {
            if glyph.starts_run {
                down = 0.0;
            }
            let format = &formats[glyph.format];
            glyph.y += down;
            if !glyph.skip && format.scale.x > 0.0 {
                down += format.shear.y * format.scale.y / format.scale.x * glyph.advance;
            }
        }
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
