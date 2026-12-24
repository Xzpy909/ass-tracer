//! Turning characters into glyphs with the rules that a font contains:
//! ligatures, connected letters, kerning and marks in their places.

mod gpos;
mod gsub;
mod kern;
mod table;

use super::Font;
use crate::unicode::{self, Joining};
use table::{Buffer, Gdef, Layout};

/// How to shape a piece of text.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Options {
    /// Whether the text is read from right to left.
    pub(crate) right_to_left: bool,
    /// The four letter code of the script in lowercase.
    pub(crate) script: [u8; 4],
    /// Whether to form ligatures that are only there for their looks.
    pub(crate) ligatures: bool,
    pub(crate) kerning: bool,
}

/// A glyph and where it goes. Measures are in font units, with y upwards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placed {
    /// Empty space has no glyph.
    pub(crate) glyph: Option<u16>,
    /// The index of the character that it belongs to.
    pub(crate) cluster: usize,
    pub(crate) advance: f64,
    /// How far it is drawn from where it would normally be.
    pub(crate) x: f64,
    pub(crate) y: f64,
}

/// The shape of a letter that depends on its neighbours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    Isolated,
    Initial,
    Medial,
    Final,
}

/// A glyph while rules are being applied.
#[derive(Clone, Debug)]
struct Glyph {
    id: u16,
    cluster: usize,
    form: Option<Form>,
    /// The width of a space that the font does not have.
    space: Option<f64>,
    /// Kept only to separate its neighbours.
    hidden: bool,
    kind: Kind,
    mark_class: u16,
    /// Which ligature it is, or which one it sits on, and at which part.
    /// Zero is none.
    ligature: u32,
    component: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Other,
    Base,
    Ligature,
    Mark,
}

impl Font {
    /// Chooses and places the glyphs for characters, in the order in which
    /// they are read. The text around them only matters for letters that
    /// connect.
    pub(crate) fn shape(
        &self,
        before: &[char],
        text: &[char],
        after: &[char],
        options: Options,
    ) -> Vec<Placed> {
        let gdef = Gdef::new(self.table(b"GDEF").unwrap_or_default());
        let mut buffer = Buffer::new(self.glyphs(before, text, after, options), gdef);
        if let Some(table) = self.table(b"GSUB") {
            Layout::new(table, false).substitute(&mut buffer, options);
        }
        for glyph in &buffer.glyphs {
            let advance = match glyph.space {
                Some(width) => width * self.units_per_em,
                None if glyph.hidden => 0.0,
                None => self.advance(glyph.id),
            };
            buffer.positions.push(gpos::Position {
                advance,
                ..gpos::Position::default()
            });
        }
        let mut kerned = false;
        let gpos = self.table(b"GPOS");
        if let Some(table) = gpos {
            kerned = Layout::new(table, true).position(&mut buffer, options);
        }
        if options.kerning
            && !kerned
            && let Some(table) = self.table(b"kern")
        {
            kern::apply(table, &mut buffer);
        }
        self.place_marks(&mut buffer, gpos.is_none(), options.right_to_left);
        let glyphs = buffer.glyphs.iter().zip(&buffer.positions);
        glyphs
            .map(|(glyph, position)| Placed {
                glyph: (glyph.space.is_none() && !glyph.hidden).then_some(glyph.id),
                cluster: glyph.cluster,
                advance: position.advance,
                x: position.x,
                y: position.y,
            })
            .collect()
    }

    /// The glyphs before any rules are applied.
    fn glyphs(
        &self,
        before: &[char],
        text: &[char],
        after: &[char],
        options: Options,
    ) -> Vec<Glyph> {
        let forms = forms(before, text, after);
        let mut glyphs: Vec<Glyph> = Vec::with_capacity(text.len());
        let mut start = 0;
        for cluster in text.chunk_by(|_, next| unicode::is_mark(*next)) {
            let mut letters: Vec<(char, Option<Form>)> = cluster
                .iter()
                .copied()
                .zip(forms[start..].iter().copied())
                .collect();
            if letters.len() > 1 {
                self.normalize(&mut letters);
            }
            for (c, form) in letters {
                let separates = c == '\u{200c}';
                if unicode::is_invisible(c) && !separates {
                    continue;
                }
                let mirrored = unicode::mirrored(c).filter(|_| options.right_to_left);
                let id = mirrored
                    .and_then(|c| self.glyph(c))
                    .or_else(|| self.glyph(c));
                let is_mark = unicode::is_mark(c);
                glyphs.push(Glyph {
                    id: id.unwrap_or(0),
                    cluster: start,
                    form,
                    space: if id.is_none() { space_width(c) } else { None },
                    hidden: separates,
                    kind: if is_mark { Kind::Mark } else { Kind::Base },
                    mark_class: 0,
                    ligature: 0,
                    component: 0,
                });
            }
            start += cluster.len();
        }
        glyphs
    }

    /// Brings the marks of a letter into the order that fonts expect, and
    /// uses single characters for letters with marks if the font has them.
    fn normalize(&self, letters: &mut Vec<(char, Option<Form>)>) {
        let mut i = 0;
        while i < letters.len() {
            // Each step makes the letter simpler, so this ends.
            match unicode::decomposed(letters[i].0) {
                Some((letter, mark)) if [letter, mark].iter().all(|c| self.glyph(*c).is_some()) => {
                    letters[i].0 = letter;
                    letters.insert(i + 1, (mark, None));
                }
                _ => i += 1,
            }
        }
        for marks in letters.chunk_by_mut(|(a, _), (b, _)| {
            unicode::mark_order(*a) != 0 && unicode::mark_order(*b) != 0
        }) {
            marks.sort_by_key(|(c, _)| unicode::mark_order(*c));
        }
        let mut last_order = 0;
        let mut i = 1;
        while i < letters.len() {
            let order = unicode::mark_order(letters[i].0);
            // A mark cannot go past another one of its kind.
            let is_free = i == 1 || (last_order != 0 && last_order < order);
            let whole = unicode::composed(letters[0].0, letters[i].0)
                .filter(|whole| is_free && self.glyph(*whole).is_some());
            if let Some(whole) = whole {
                letters[0].0 = whole;
                letters.remove(i);
            } else {
                last_order = order;
                i += 1;
            }
        }
    }

    /// Gives marks no width, and moves them to where their letter is.
    fn place_marks(&self, buffer: &mut Buffer, without_rules: bool, right_to_left: bool) {
        for i in 0..buffer.glyphs.len() {
            if buffer.glyphs[i].kind != Kind::Mark {
                continue;
            }
            let advance = std::mem::take(&mut buffer.positions[i].advance);
            if !without_rules {
                continue;
            }
            // Without any help from the font, the middle is the best guess.
            let base = (0..i)
                .rev()
                .find(|base| buffer.glyphs[*base].kind != Kind::Mark);
            let middle = |i: usize| {
                let bounds = self.outline(buffer.glyphs[i].id).bounds()?;
                Some(f64::midpoint(bounds.min.x, bounds.max.x))
            };
            let position = match base.and_then(|base| Some((middle(base)?, base))) {
                Some((base_middle, base)) if advance > 0.0 => {
                    let start = if right_to_left {
                        0.0
                    } else {
                        -buffer.positions[base].advance
                    };
                    middle(i).map(|middle| start + base_middle - middle)
                }
                _ => None,
            };
            if let Some(x) = position {
                buffer.positions[i].x = x;
            }
        }
        gpos::follow(&mut buffer.positions, right_to_left);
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

/// Finds out how each letter connects to those around it.
fn forms(before: &[char], text: &[char], after: &[char]) -> Vec<Option<Form>> {
    let visible = |c: &char| unicode::joining(*c) != Joining::Transparent;
    let connects_on = |c: char| {
        let joining = unicode::joining(c);
        matches!(joining, Joining::Dual | Joining::Left | Joining::Causing)
    };
    let connects_back = |c: char| {
        let joining = unicode::joining(c);
        matches!(joining, Joining::Dual | Joining::Right | Joining::Causing)
    };
    let mut forms = vec![None; text.len()];
    let mut last = before.iter().copied().rfind(visible);
    // The latest letter, whose form depends on what comes next.
    let mut open: Option<usize> = None;
    let next = after.iter().copied().find(visible);
    let letters = text.iter().copied().enumerate();
    let letters = letters.map(|(i, c)| (Some(i), c));
    for (i, c) in letters.chain(next.map(|c| (None, c))) {
        if !visible(&c) {
            continue;
        }
        let connected = last.is_some_and(connects_on) && connects_back(c);
        if let Some(open) = open.take().filter(|_| connected) {
            forms[open] = Some(match forms[open] {
                Some(Form::Final) => Form::Medial,
                _ => Form::Initial,
            });
        }
        last = Some(c);
        if let Some(i) = i {
            let joining = unicode::joining(c);
            if matches!(joining, Joining::Dual | Joining::Right | Joining::Left) {
                forms[i] = Some(if connected {
                    Form::Final
                } else {
                    Form::Isolated
                });
            }
            open = matches!(joining, Joining::Dual | Joining::Left).then_some(i);
        }
    }
    forms
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_connect() {
        use Form::{Final, Initial, Isolated, Medial};
        let forms = |before: &str, text: &str, after: &str| {
            let chars = |s: &str| s.chars().collect::<Vec<char>>();
            super::forms(&chars(before), &chars(text), &chars(after))
        };
        // Beh connects on both sides, alef only to what is before it.
        assert_eq!(forms("", "\u{628}", ""), [Some(Isolated)]);
        assert_eq!(
            forms("", "\u{628}\u{628}\u{627}\u{628}", ""),
            [Some(Initial), Some(Medial), Some(Final), Some(Isolated)]
        );
        // Marks do not get in the way.
        assert_eq!(
            forms("", "\u{628}\u{64e}\u{628} a", ""),
            [Some(Initial), None, Some(Final), None, None]
        );
        assert_eq!(forms("\u{628}", "\u{628}", "\u{628}"), [Some(Medial)]);
        // Characters that connect, or prevent it.
        assert_eq!(forms("", "\u{628}\u{200d}", ""), [Some(Initial), None]);
        assert_eq!(
            forms("", "\u{628}\u{200c}\u{628}", ""),
            [Some(Isolated), None, Some(Isolated)]
        );
    }
}
