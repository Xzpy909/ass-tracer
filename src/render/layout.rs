//! Lines, alignment and positions: where every letter goes.

use std::ops::Range;

use super::event::{Format, Karaoke, Look, Moment, Program, Symbol};
use super::scale::Scale;
use super::text::{Extent, Shape, Shaped};
use crate::drawing::Point;
use crate::font::{Font, FontSet};
use crate::raster::Area;
use crate::script::{Effect, WrapStyle};
use crate::tags::KaraokeKind;

/// Where all letters of an event are. It can be moved as a whole.
#[derive(Debug, Default)]
pub(super) struct Arrangement {
    /// One for each symbol of the event.
    pub(super) letters: Vec<Letter>,
    /// The place of each glyph, from the start of its letter.
    pub(super) offsets: Vec<Point>,
    pub(super) runs: Vec<Run>,
    /// The rectangle around the text. The first baseline is at zero, and so is
    /// the left margin.
    min: Point,
    max: Point,
    /// The widest border in pixels: in the first line, in the last one, and
    /// anywhere at all.
    borders: [f64; 3],
}

/// A letter or drawing in its place. Measures are in pixels, with y downwards,
/// but before the correction for pixels that are not square.
#[derive(Clone, Debug)]
pub(super) struct Letter {
    /// The index of the format.
    pub(super) format: usize,
    /// The start of the baseline.
    pub(super) x: f64,
    pub(super) y: f64,
    /// How far the next letter is, and how far the glyphs alone reach.
    pub(super) advance: f64,
    own_advance: f64,
    /// Where its first glyph is, from there.
    first: f64,
    /// The start and end of a line below it. Extra space after it does not
    /// get any.
    pub(super) line: (f64, f64),
    pub(super) ascent: f64,
    pub(super) descent: f64,
    /// The left and right edge of its first glyph.
    edges: (f64, f64),
    /// The character. Drawings use U+FFFC.
    c: char,
    /// Nothing is drawn for parts of other letters, and for space at the start
    /// or end of a line.
    pub(super) skip: bool,
    starts_run: bool,
}

/// Letters next to each other that look the same and are drawn together.
#[derive(Clone, Debug)]
pub(super) struct Run {
    pub(super) letters: Range<usize>,
    pub(super) format: usize,
    /// The width of everything that is not skipped.
    pub(super) width: f64,
    pub(super) syllable: Option<Syllable>,
}

/// When karaoke reaches a run, in milliseconds from the start of the event.
#[derive(Clone, Copy, Debug)]
pub(super) struct Syllable {
    pub(super) kind: KaraokeKind,
    pub(super) start: f64,
    pub(super) end: f64,
}

/// Where an event is at a moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Place {
    /// Where the first baseline and the left margin meet.
    pub(super) start: Point,
    /// The point that rotations turn around.
    pub(super) center: Point,
    /// The rows of the screen that scrolling text appears in.
    pub(super) rows: Option<(i32, i32)>,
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

impl Look {
    /// Pixels per font unit, with y upwards. The font size is the distance
    /// from the highest to the lowest point of the font.
    pub(super) fn font_scale(&self, font: &Font, scale: Scale) -> Point {
        let size = self.font_size * scale.y / (font.ascent + font.descent);
        Point {
            x: size * self.scale.x,
            y: size * self.scale.y,
        }
    }

    /// Pixels per unit of a drawing.
    pub(super) fn drawing_scale(&self, factor: f64, scale: Scale) -> Point {
        Point {
            x: self.scale.x * factor * scale.x / scale.aspect,
            y: self.scale.y * factor * scale.y,
        }
    }
}

impl Arrangement {
    /// Arranges the text, except for its place on the screen.
    pub(super) fn new(
        program: &Program,
        shaped: &Shaped,
        formats: &[(Format, usize)],
        fonts: &FontSet,
        scale: Scale,
    ) -> Self {
        let mut offsets = Vec::with_capacity(shaped.glyphs.len());
        let mut letters = Vec::with_capacity(shaped.letters.len());
        let mut start = 0;
        for (i, (format, end)) in formats.iter().enumerate() {
            let look = &format.look;
            for (symbol, shape) in program.symbols[start..*end]
                .iter()
                .zip(&shaped.letters[start..*end])
            {
                letters.push(match symbol {
                    Symbol::Char(c) => Letter {
                        format: i,
                        c: *c,
                        ..character(shape, shaped, look, fonts, scale, &mut offsets)
                    },
                    Symbol::Drawing {
                        shape: drawing,
                        scale: factor,
                        baseline_offset,
                    } => {
                        let (min, max) = (drawing.bounds.min, drawing.bounds.max);
                        let size = look.drawing_scale(*factor, scale);
                        Letter {
                            format: i,
                            advance: round((max.x - min.x) * size.x),
                            own_advance: round((max.x - min.x) * size.x),
                            ascent: (max.y - min.y - baseline_offset) * size.y,
                            descent: baseline_offset * size.y,
                            edges: (min.x * size.x, max.x * size.x),
                            c: '\u{fffc}',
                            starts_run: true,
                            ..Letter::default()
                        }
                    }
                });
            }
            start = *end;
        }
        leave_room_for_slant(&mut letters, formats);
        let mut x = 0.0;
        for letter in &mut letters {
            letter.x = x;
            x += letter.advance;
        }

        let [left, right, _] = program.margins.map(f64::from);
        let width = scale.right_edge(right) - scale.left_edge(left);
        let lines = wrap(&mut letters, width, program.wrap);
        for (letter, shape) in letters.iter_mut().zip(&shaped.letters) {
            letter.skip = shape.font.is_some() && shape.glyphs.is_empty();
        }
        trim(&mut letters, &lines);
        let height = place_lines(&mut letters, &lines);
        let runs = find_runs(&letters, &program.karaoke);
        let mut order = Vec::with_capacity(letters.len());
        for range in ranges(&lines, letters.len()) {
            let first = order.len();
            order.extend(shaped.direction.order(range));
            let mut x = 0.0;
            for &i in &order[first..] {
                letters[i].x = x;
                if !letters[i].skip {
                    x += letters[i].advance;
                }
            }
        }
        align(&mut letters, &lines, width, (program.alignment - 1) % 3);
        if matches!(program.effect, Some(Effect::Banner { .. })) {
            // It starts at its left edge, whatever the alignment.
            let visible = letters.iter().filter(|letter| !letter.skip);
            let start = visible.map(|letter| letter.x).reduce(f64::min);
            let start = start.unwrap_or_default();
            letters.iter_mut().for_each(|letter| letter.x -= start);
        }
        let visible = letters.iter().filter(|letter| !letter.skip);
        let edges = visible.map(|letter| {
            let start = letter.x + letter.first;
            (start, start + letter.advance)
        });
        let edges = edges.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
        let (x_min, x_max) = edges.unwrap_or_default();
        slope(&mut letters, &mut offsets, &lines, &order, formats, shaped);

        let border = |letters: &[Letter], get: fn(&Look) -> f64, scale: f64| {
            let visible = letters.iter().filter(|letter| !letter.skip);
            let widths = visible.map(|letter| get(&formats[letter.format].0.look));
            (widths.fold(0.0, f64::max) * scale + 0.5).floor()
        };
        let second = lines.get(1).copied().unwrap_or(letters.len());
        let last = lines.last().copied().unwrap_or(0);
        let borders = [
            border(&letters[..second], |look| look.border.y, scale.border_y),
            border(&letters[last..], |look| look.border.y, scale.border_y),
            border(&letters, |look| look.border.x, scale.border_x),
        ];
        Self {
            letters,
            offsets,
            runs,
            min: Point {
                x: x_min,
                y: -height.first_ascent,
            },
            max: Point {
                x: x_max,
                y: height.total - height.first_ascent,
            },
            borders,
        }
    }

    /// Finds the place on the screen. The time counts from the start of the
    /// event.
    pub(super) fn place(
        &self,
        program: &Program,
        moment: &Moment,
        scale: Scale,
        time: f64,
    ) -> Place {
        let (min, max) = (self.min, self.max);
        let (column, row) = ((program.alignment - 1) % 3, (program.alignment - 1) / 3);
        let anchor = Point {
            x: [min.x, f64::midpoint(min.x, max.x), max.x][usize::from(column)],
            y: [max.y, f64::midpoint(min.y, max.y), min.y][usize::from(row)],
        };
        let mut start = if let Some(p) = moment.position {
            Point {
                x: scale.across(p.x) - anchor.x,
                y: scale.down(p.y) - anchor.y,
            }
        } else {
            let edge = f64::from(program.margins[2]);
            let y = match row {
                0 => scale.bottom_edge(edge, max.y - min.y),
                1 => scale.middle(),
                _ => scale.top_edge(edge),
            };
            Point {
                x: scale.left_edge(program.margins[0].into()),
                y: y - anchor.y,
            }
        };
        let mut rows = None;
        let (play_x, play_y) = scale.play_res();
        // Scrolling is never faster than one pixel of the video at a time.
        let shift =
            |delay: i32, unit: f64| time / ((f64::from(delay) / unit).max(1.0).floor() * unit);
        match program.effect {
            Some(Effect::Banner {
                delay,
                left_to_right,
            }) => {
                let shift = shift(delay, scale.blur_x.recip() * scale.x);
                start.x = if left_to_right {
                    scale.across(shift) - (max.x - min.x)
                } else {
                    scale.across(play_x - shift)
                };
            }
            Some(Effect::Scroll {
                up,
                top,
                bottom,
                delay,
            }) => {
                let shift = shift(delay, scale.blur_y.recip() * scale.y);
                let bottom = if top == 0 && bottom == 0 {
                    play_y
                } else {
                    f64::from(bottom)
                };
                let top = f64::from(top);
                start.y = if up {
                    scale.down(bottom - shift) - min.y
                } else {
                    scale.down(top + shift) - max.y
                };
                let row = |y: f64| scale.down(y).round() as i32;
                rows = Some((row(top), row(bottom)));
            }
            None => {}
        }
        let center = program.origin.map_or(
            Point {
                x: start.x + anchor.x,
                y: start.y + anchor.y,
            },
            |origin| Point {
                x: scale.across(origin.x),
                y: scale.down(origin.y),
            },
        );
        // The casts round towards zero and cannot overflow.
        let [above, below, beside] = self.borders;
        let y0 = (start.y + min.y - above) as i32;
        let x0 = ((start.x + min.x) * scale.aspect - beside + 0.5) as i32;
        let width = ((max.x - min.x) * scale.aspect + 2.0 * beside + 0.5) as i32;
        let height = (max.y - min.y + above + below) as i32;
        Place {
            start,
            center,
            rows,
            area: Area {
                x0,
                y0,
                x1: x0.saturating_add(width),
                y1: y0.saturating_add(height),
            },
        }
    }
}

impl Place {
    /// Moves everything down by whole pixels.
    pub(super) fn shift(&mut self, by: i32) {
        self.area = self.area.moved(0, by);
        self.start.y += f64::from(by);
        self.center.y += f64::from(by);
    }
}

impl Default for Letter {
    fn default() -> Self {
        Self {
            format: 0,
            x: 0.0,
            y: 0.0,
            advance: 0.0,
            own_advance: 0.0,
            first: 0.0,
            line: (0.0, 0.0),
            ascent: 0.0,
            descent: 0.0,
            edges: (0.0, 0.0),
            c: ' ',
            skip: false,
            starts_run: false,
        }
    }
}

/// Measures a character and the glyphs that it consists of.
fn character(
    shape: &Shape,
    shaped: &Shaped,
    look: &Look,
    fonts: &FontSet,
    scale: Scale,
    offsets: &mut Vec<Point>,
) -> Letter {
    let mut letter = Letter {
        starts_run: shape.starts_run,
        ..Letter::default()
    };
    let Some(font) = shape.font.map(|font| fonts.get(font)) else {
        return letter;
    };
    let size = look.font_scale(font, scale);
    letter.ascent = round(font.ascent * size.y);
    letter.descent = round(font.descent * size.y);
    let mut line: Option<(f64, f64)> = None;
    for glyph in &shaped.glyphs[shape.glyphs.clone()] {
        let x = letter.own_advance + round(glyph.x * size.x);
        offsets.push(Point {
            x,
            y: round(-glyph.y * size.y),
        });
        let width = glyph.id.map_or(0.0, |id| font.width(id));
        if width > 0.0 {
            let end = x + round(width * size.x);
            line = Some(line.map_or((x, end), |(a, b)| (a.min(x), b.max(end))));
        }
        letter.own_advance += round(glyph.advance * size.x);
    }
    letter.line = line.unwrap_or_default();
    letter.first = offsets[shape.glyphs.clone()].first().map_or(0.0, |p| p.x);
    let Extent { width, left, right } = shape.extent;
    letter.edges = (round(left * size.x), round(right * size.x));
    let has_line = (look.underline && font.underline.is_some())
        || (look.strike_out && font.strike_out.is_some());
    if has_line && width > 0.0 {
        let (left, right) = letter.edges;
        letter.edges = (left.min(0.0), right.max(round(width * size.x)));
    }
    let spacing = round(look.spacing * scale.x / scale.aspect * look.scale.x);
    letter.advance = letter.own_advance + spacing;
    letter
}

/// An upright letter must not touch the slanted one before it.
fn leave_room_for_slant(letters: &mut [Letter], formats: &[(Format, usize)]) {
    let italic = |letter: &Letter| formats[letter.format].0.look.italic;
    for i in 1..letters.len() {
        if italic(&letters[i - 1]) && !italic(&letters[i]) {
            let last = letters[..i]
                .iter()
                .rposition(|letter| letter.edges.1 > letter.edges.0 || !italic(letter));
            if let Some(letter) = last.map(|last| &mut letters[last]) {
                letter.advance = letter.advance.max(letter.edges.1);
            }
        }
    }
}

/// Decides where lines start, and returns the first letter of each.
fn wrap(letters: &mut [Letter], width: f64, style: WrapStyle) -> Vec<usize> {
    let mut lines = vec![(0, Break::Hard)];
    let mut last_space = None;
    for (i, letter) in letters.iter().enumerate() {
        let start = &letters[lines[lines.len() - 1].0];
        let length = letter.x + letter.edges.1 - start.x - start.edges.0;
        let mut at = None;
        if letter.c == '\n' {
            at = Some((i + 1, Break::Hard));
        } else if length >= width && letter.c != ' ' && style != WrapStyle::None {
            at = last_space.map(|space| (space + 1, Break::Soft));
        }
        if letter.c == ' ' {
            last_space = Some(i);
        }
        if let Some((start, kind)) = at
            && start < letters.len()
        {
            lines.push((start, kind));
            last_space = None;
        }
    }
    if matches!(style, WrapStyle::Even | WrapStyle::EvenLower) {
        balance(letters, &mut lines);
    }
    lines.into_iter().map(|(start, _)| start).collect()
}

/// Moves words to the next line while that makes the two more equal.
fn balance(letters: &[Letter], lines: &mut [(usize, Break)]) {
    let length = |from: usize, last: usize| {
        let (from, last) = (&letters[from], &letters[last]);
        last.x + last.edges.1 - from.x - from.edges.0
    };
    // The last letter before `end` that is not a space.
    let last_letter = |start: usize, end: usize| {
        (start + 1..end)
            .rev()
            .find(|i| letters[*i].c != ' ')
            .unwrap_or(start)
    };
    // Each round moves at least one word, so this many are always enough.
    for _ in 0..letters.len() {
        let mut changed = false;
        for i in 1..lines.len() {
            let (start, (middle, kind)) = (lines[i - 1].0, lines[i]);
            if kind != Break::Soft {
                continue;
            }
            let end = lines.get(i + 1).map_or(letters.len(), |line| line.0);
            let first_end = last_letter(start, middle);
            let Some(space) = (start + 1..first_end).rev().find(|i| letters[*i].c == ' ') else {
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

/// The letters of each line.
fn ranges(lines: &[usize], end: usize) -> impl Iterator<Item = Range<usize>> {
    let ends = lines.iter().skip(1).copied().chain(std::iter::once(end));
    lines
        .iter()
        .copied()
        .zip(ends)
        .map(|(start, end)| start..end)
}

fn trim(letters: &mut [Letter], lines: &[usize]) {
    let blank = |letter: &&mut Letter| matches!(letter.c, ' ' | '\n');
    for range in ranges(lines, letters.len()) {
        let line = &mut letters[range];
        line.iter_mut()
            .take_while(blank)
            .for_each(|letter| letter.skip = true);
        line.iter_mut()
            .rev()
            .take_while(blank)
            .for_each(|letter| letter.skip = true);
        if let Some(first) = line.iter_mut().find(|letter| !letter.skip) {
            first.starts_run = true;
        }
    }
}

struct Height {
    first_ascent: f64,
    total: f64,
}

/// Puts lines below each other. The baseline of the first one is at zero.
fn place_lines(letters: &mut [Letter], lines: &[usize]) -> Height {
    let mut height = Height {
        first_ascent: 0.0,
        total: 0.0,
    };
    for (i, range) in ranges(lines, letters.len()).enumerate() {
        let line = &mut letters[range];
        let empty = line.iter().all(|letter| letter.skip);
        // A line with nothing at all has half the usual height.
        let factor = if line.iter().all(|letter| letter.c == '\n') {
            0.5
        } else {
            1.0
        };
        let (mut ascent, mut descent) = (0.0f64, 0.0f64);
        for letter in line.iter().filter(|letter| empty || !letter.skip) {
            ascent = ascent.max(letter.ascent * factor);
            descent = descent.max(letter.descent * factor);
        }
        if i == 0 {
            height.first_ascent = ascent;
        }
        let baseline = height.total + ascent - height.first_ascent;
        height.total += ascent + descent;
        line.iter_mut().for_each(|letter| letter.y = baseline);
    }
    height
}

fn align(letters: &mut [Letter], lines: &[usize], width: f64, column: u8) {
    for range in ranges(lines, letters.len()) {
        let line = &mut letters[range];
        let visible = line.iter().filter(|letter| !letter.skip);
        let length: f64 = visible.map(|letter| letter.advance).sum();
        let shift = (width - length) * f64::from(column) / 2.0;
        line.iter_mut().for_each(|letter| letter.x += shift);
    }
}

/// Lets the baseline of each run rise or fall with its vertical slant.
fn slope(
    letters: &mut [Letter],
    offsets: &mut [Point],
    lines: &[usize],
    order: &[usize],
    formats: &[(Format, usize)],
    shaped: &Shaped,
) {
    if formats.iter().all(|(format, _)| format.look.shear.y == 0.0) {
        return;
    }
    for range in ranges(lines, letters.len()) {
        let mut down = 0.0;
        for place in range {
            // Runs are told by their place, also if they are out of order.
            if letters[place].starts_run {
                down = 0.0;
            }
            let letter = &mut letters[order[place]];
            let look = &formats[letter.format].0.look;
            letter.y += down;
            if !letter.skip && look.scale.x > 0.0 {
                let slope = look.shear.y * look.scale.y / look.scale.x;
                for offset in &mut offsets[shaped.letters[order[place]].glyphs.clone()] {
                    offset.y += slope * offset.x;
                }
                down += slope * letter.own_advance;
            }
        }
    }
}

/// Divides the text into runs, and finds out when karaoke reaches each.
///
/// A syllable ends where its run ends. If the look changes inside of it, the
/// rest counts as a new syllable that lasts no time.
fn find_runs(letters: &[Letter], karaoke: &[Karaoke]) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut start = 0;
    let mut kind = None;
    let mut time = 0i64;
    for run in letters.chunk_by(|_, next| !next.starts_run) {
        let range = start..start + run.len();
        start = range.end;
        let mut syllable = None;
        if let Some([first, rest @ ..]) = karaoke.get(range.clone()) {
            kind = first.kind.or(kind);
            if let Some(kind) = kind {
                if first.restart {
                    time = 0;
                }
                let start = time + i64::from(first.skip);
                let end = start + i64::from(first.duration);
                time = end;
                // Tags that did not start a run only move the next one.
                for karaoke in rest {
                    if karaoke.restart {
                        time = 0;
                    }
                    time += i64::from(karaoke.skip);
                }
                syllable = Some(Syllable {
                    kind,
                    start: start as f64,
                    end: end as f64,
                });
            }
        }
        let visible = run.iter().filter(|letter| !letter.skip);
        runs.push(Run {
            letters: range,
            format: run[0].format,
            width: visible.map(|letter| letter.advance).sum(),
            syllable,
        });
    }
    runs
}
