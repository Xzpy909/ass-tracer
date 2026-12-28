//! Choosing fonts and glyphs for the text of an event.

use std::collections::HashMap;
use std::ops::Range;

use super::direction::{Direction, scripts};
use super::event::{Format, Look, Program, Symbol};
use crate::font::{Font, FontSet, Options, Placed, Wanted, lies_down};
use crate::unicode;

/// How many characters are turned into glyphs together, at most. No line is
/// that long.
const LONGEST: usize = 2048;

/// How much of the text around them is looked at.
const AROUND: usize = 64;

/// The text of an event as glyphs. All measures are in font units, so sizes
/// can change without doing this again.
#[derive(Debug, Default)]
pub(super) struct Shaped {
    /// One for each symbol of the event.
    pub(super) letters: Vec<Shape>,
    /// Those of a letter are next to each other, from left to right.
    pub(super) glyphs: Vec<Glyph>,
    pub(super) direction: Direction,
}

/// The glyphs of a character. If it is a part of another, it has none.
#[derive(Clone, Debug, Default)]
pub(super) struct Shape {
    /// There is no font for drawings, and none at all if none was added.
    pub(super) font: Option<usize>,
    pub(super) glyphs: Range<usize>,
    /// What it is measured by: its first glyph. If it is a part of another
    /// character, it is the glyph that it would have on its own.
    pub(super) extent: Extent,
    /// Whether it is drawn apart from the one before.
    pub(super) starts_run: bool,
}

/// The width of a glyph, and where its left and right edge are.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Extent {
    pub(super) width: f64,
    pub(super) left: f64,
    pub(super) right: f64,
}

/// A glyph of a font.
#[derive(Clone, Copy, Debug)]
pub(super) struct Glyph {
    /// Empty space has no glyph.
    pub(super) id: Option<u16>,
    pub(super) width: f64,
    pub(super) advance: f64,
    /// How far it is drawn from where it would normally be, with y upwards.
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) is_visible: bool,
    /// Whether it lies on its side.
    pub(super) lies_down: bool,
}

impl Extent {
    fn new(font: &Font, glyph: u16, look: &Look, lies_down: bool) -> Self {
        let is_slanted = font.slant(look.italic) != 0.0 && !lies_down;
        let bolder = font.bolder(look.weight);
        let bounds = font.outline(glyph).bounds(is_slanted);
        let (left, right) = bounds.map_or((0.0, 0.0), |bounds| {
            if lies_down {
                let [top, bottom] = [bounds.max, bounds.min].map(|p| font.laid_down(glyph, p));
                (top.x - bolder, bottom.x)
            } else {
                (bounds.min.x, bounds.max.x + bolder)
            }
        });
        Self {
            width: width(font, glyph, lies_down),
            left,
            right,
        }
    }
}

fn width(font: &Font, glyph: u16, lies_down: bool) -> f64 {
    if lies_down {
        font.height(glyph)
    } else {
        font.width(glyph)
    }
}

/// Whether two formats need the same glyphs.
fn is_same_font(a: &Format, b: &Format) -> bool {
    let (a, b) = (&a.look, &b.look);
    (a.family, a.weight, a.italic) == (b.family, b.weight, b.italic)
        && (a.spacing == 0.0) == (b.spacing == 0.0)
}

/// Whether text has the same glyphs after its look has changed.
pub(super) fn has_same_glyphs(a: &[(Format, usize)], b: &[(Format, usize)]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|((a, a_end), (b, b_end))| a_end == b_end && is_same_font(a, b))
}

impl Shaped {
    /// Every format comes with the symbol before which it ends.
    ///
    /// `left` is about how many nanoseconds it may take, and gets lower. What
    /// comes after that has no glyphs.
    pub(super) fn new(
        program: &Program,
        formats: &[(Format, usize)],
        fonts: &mut FontSet,
        kerning: bool,
        left: &mut usize,
    ) -> Self {
        let symbols = &program.symbols;
        let mut letters: Vec<Shape> = vec![Shape::default(); symbols.len()];
        let mut start = 0;
        // Letters come again and again.
        let mut found: HashMap<(Wanted, char), Option<usize>> = HashMap::new();
        for (format, end) in formats {
            let look = &format.look;
            let wanted = Wanted {
                family: look.family,
                weight: look.weight,
                italic: look.italic,
            };
            let order = fonts.order(wanted, left);
            for i in start..*end {
                letters[i].starts_run = i == start || starts_run(program, i);
                let Symbol::Char(c) = symbols[i] else {
                    continue;
                };
                // What is invisible does not need another font.
                let last = if i > start { letters[i - 1].font } else { None };
                let last = last.filter(|_| !letters[i].starts_run && unicode::is_invisible(c));
                // Line breaks have the height of a space.
                let c = if c == '\n' { ' ' } else { c };
                letters[i].font = last.or_else(|| {
                    let find = || fonts.find(&order, c, left);
                    *found.entry((wanted, c)).or_insert_with(find)
                });
            }
            start = *end;
        }
        let mut shaped = Self {
            letters,
            ..Self::default()
        };
        shaped.fill(program, formats, fonts, kerning, left);
        shaped
    }

    /// Finds the glyphs once the fonts are known.
    fn fill(
        &mut self,
        program: &Program,
        formats: &[(Format, usize)],
        fonts: &FontSet,
        kerning: bool,
        left: &mut usize,
    ) {
        let text: Vec<char> = program
            .symbols
            .iter()
            .map(|symbol| match symbol {
                Symbol::Char(c) => *c,
                Symbol::Drawing { .. } => '\u{fffc}',
            })
            .collect();
        let mut spaced = Vec::with_capacity(text.len());
        for (format, end) in formats {
            spaced.resize(*end, format.look.spacing != 0.0);
        }
        let letters = &mut self.letters;
        let separate = (0..text.len())
            .map(|i| letters[i].starts_run || spaced[i - 1])
            .collect();
        let direction = Direction::new(&text, separate, program.whole_text);
        let scripts = scripts(&text);
        let mut formats = formats.iter().peekable();
        let mut start = 0;
        for i in 0..text.len() {
            let next = i + 1;
            let ends = next == text.len()
                || next - start == LONGEST
                || letters[next].starts_run
                || text[i] == '\n'
                || text[next] == '\n'
                || letters[next].font != letters[i].font
                || scripts[next] != scripts[i]
                || direction.levels[next] != direction.levels[i]
                || (!direction.whole && spaced[i]);
            if !ends {
                continue;
            }
            let range = start..next;
            start = next;
            while formats.next_if(|(_, end)| *end <= range.start).is_some() {}
            let Some(font) = letters[i].font.filter(|_| text[i] != '\n') else {
                continue;
            };
            let Some((format, _)) = formats.peek() else {
                continue;
            };
            let look = &format.look;
            let right_to_left = direction.is_right_to_left(i);
            let options = Options {
                right_to_left,
                script: scripts[i],
                ligatures: !spaced[i],
                kerning,
                vertical: fonts.is_vertical(look.family),
            };
            let lies_down = |c: char| options.vertical && lies_down(c);
            // Letters connect to what looks different only in whole texts.
            // Without that, the characters that control this can still be
            // next to them.
            let is_joiner = |i: usize| matches!(text[i], '\u{200c}' | '\u{200d}');
            let mut before = 0..range.start;
            let mut after = next..text.len();
            if !direction.whole {
                let first = range.start;
                let has_joiner = first > 0 && !letters[first].starts_run && is_joiner(first - 1);
                before.start = first - usize::from(has_joiner);
                let has_joiner = next < text.len() && !letters[next].starts_run && is_joiner(next);
                after.end = next + usize::from(has_joiner);
            }
            before.start = before.start.max(before.end.saturating_sub(AROUND));
            after.end = after.end.min(after.start + AROUND);
            let (before, after) = (&text[before], &text[after]);
            let font = fonts.get(font);
            let placed = font.shape(before, &text[range.clone()], after, options, left);
            for group in placed.chunk_by(|a, b| a.cluster == b.cluster) {
                let Some(letter) = letters[range.clone()].get_mut(group[0].cluster) else {
                    continue;
                };
                let first = self.glyphs.len();
                let lies_down = lies_down(text[range.start + group[0].cluster]);
                let add = |placed: &Placed| {
                    let id = placed.glyph;
                    self.glyphs.push(Glyph {
                        id,
                        width: id.map_or(0.0, |id| width(font, id, lies_down)),
                        advance: placed.advance,
                        x: placed.x,
                        y: placed.y,
                        is_visible: id.is_some_and(|id| font.outline(id).bounds(false).is_some()),
                        lies_down,
                    });
                };
                // Inside of a character, everything goes from left to right.
                if right_to_left {
                    group.iter().rev().for_each(add);
                } else {
                    group.iter().for_each(add);
                }
                letter.glyphs = first..self.glyphs.len();
            }
            for (letter, c) in letters[range.clone()].iter_mut().zip(&text[range]) {
                let glyph = if letter.glyphs.is_empty() {
                    font.glyph(*c)
                } else {
                    self.glyphs[letter.glyphs.start].id
                };
                if let Some(glyph) = glyph {
                    letter.extent = Extent::new(font, glyph, look, lies_down(*c));
                }
            }
        }
        self.direction = direction;
    }
}

/// Whether a symbol is drawn apart from the one before it, for other reasons
/// than its format.
fn starts_run(program: &Program, i: usize) -> bool {
    let is_drawing = |i: usize| matches!(program.symbols[i], Symbol::Drawing { .. });
    let new_syllable = |i: usize| {
        let karaoke = program.karaoke[i];
        let before = || program.karaoke[..i].iter().rev().find_map(|k| k.kind);
        karaoke.duration != 0 || (karaoke.kind.is_some() && karaoke.kind != before())
    };
    is_drawing(i)
        || (i > 0 && is_drawing(i - 1))
        || (!program.karaoke.is_empty() && new_syllable(i))
}
