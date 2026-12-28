//! Puts marks where they belong if the font does not say where.

use super::table::Buffer;
use super::{Font, Kind};
use crate::unicode;

/// The distance between a letter and its marks, compared to the font size.
const GAP: f64 = 1.0 / 16.0;

/// Takes away the space that marks need, and moves them over the letter
/// before them if asked to.
pub(super) fn remove_widths(buffer: &mut Buffer, shifts: bool) {
    for (glyph, position) in buffer.glyphs.iter().zip(&mut buffer.positions) {
        if glyph.kind == Kind::Mark {
            let advance = std::mem::take(&mut position.advance);
            if shifts {
                position.x -= advance;
            }
        }
    }
}

/// The room that a letter and the marks on it take up.
#[derive(Clone, Copy, Debug, Default)]
struct Room {
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
}

impl Room {
    fn center(self) -> f64 {
        f64::midpoint(self.left, self.right)
    }

    /// The room for a part of a letter, if all have the same width.
    fn part(self, index: usize, count: usize) -> Self {
        let width = (self.right - self.left) / count as f64;
        let left = self.left + width * index as f64;
        Self {
            left,
            right: left + width,
            ..self
        }
    }
}

impl Font {
    /// Puts all marks above, below or inside of their letters.
    pub(super) fn place_marks(&self, buffer: &mut Buffer, right_to_left: bool) {
        let count = buffer.glyphs.len();
        let mut letter = 0;
        while letter < count {
            let is_mark = |i: &usize| unicode::is_mark(buffer.glyphs[*i].c);
            let end = (letter + 1..count).find(|i| !is_mark(i)).unwrap_or(count);
            if !is_mark(&letter) && end > letter + 1 {
                self.place_around(buffer, letter, end, right_to_left);
            }
            letter = end;
        }
    }

    /// Puts the marks that come after a letter on it.
    fn place_around(&self, buffer: &mut Buffer, letter: usize, end: usize, right_to_left: bool) {
        let gap = self.units_per_em * GAP;
        let (glyphs, positions) = (&buffer.glyphs, &mut buffer.positions);
        let room = |id: u16| {
            let bounds = self.outline(id).bounds(false);
            bounds.map_or_else(Room::default, |bounds| Room {
                left: bounds.min.x,
                right: bounds.max.x,
                top: bounds.max.y,
                bottom: bounds.min.y,
            })
        };
        let base = &glyphs[letter];
        let mut whole = room(base.id);
        (whole.left, whole.right) = (0.0, self.advance(base.id));
        whole.top += positions[letter].y;
        whole.bottom += positions[letter].y;
        // The way from where the mark would be to the start of the letter.
        let (sign, mut back) = if right_to_left {
            (1.0, 0.0)
        } else {
            (-1.0, -positions[letter].advance)
        };
        // Marks at the same place are put on top of each other.
        let (mut last, mut free) = (None, whole);
        for i in letter + 1..end {
            let (glyph, position) = (&glyphs[i], &mut positions[i]);
            if glyph.order == 0 {
                back += sign * position.advance;
                continue;
            }
            let part = match glyph.component {
                0 => base.parts,
                _ if glyph.ligature != base.ligature || base.ligature == 0 => base.parts,
                component => component.min(base.parts),
            };
            let place = place(glyph.order);
            if last != Some((part, place)) {
                last = Some((part, place));
                let from_right = base.parts - part;
                let index = if right_to_left { from_right } else { part - 1 };
                free = whole.part(index, base.parts);
            }
            let mark = room(glyph.id);
            let x = match place {
                200 | 218 | 228 => free.left - mark.left,
                216 | 222 | 232 => free.right - mark.right,
                // Between two letters.
                233 | 234 if right_to_left => free.left - mark.center(),
                233 | 234 => free.right - mark.center(),
                _ => free.center() - mark.center(),
            };
            let mut y = 0.0;
            match place {
                200 | 202 | 218 | 220 | 222 | 233 => {
                    if place >= 218 {
                        free.bottom -= gap;
                    }
                    y = (free.bottom - mark.top).min(0.0);
                    free.bottom = y + mark.bottom;
                }
                214 | 216 | 228 | 230 | 232 | 234 => {
                    if place >= 228 {
                        free.top += gap;
                    }
                    y = free.top - mark.bottom;
                    // Marks that are high enough already are not moved far.
                    if y < 0.0 {
                        y /= 2.0;
                    }
                    free.top = y + mark.top;
                }
                _ => {}
            }
            position.advance = 0.0;
            position.x = x + back;
            position.y = y;
        }
    }
}

/// Where a mark belongs on its letter, as the combining class that Unicode has
/// for this place. The classes of some scripts only say what comes first.
fn place(order: u8) -> u8 {
    match order {
        // Hebrew: the dots of shin and sin, holam and rafe.
        10 => 232,
        11 | 14 => 228,
        13 => 214,
        // Hebrew, Arabic and Tibetan: vowels below, then those above.
        15..=25 | 30 | 33 | 129 | 131 => 220,
        26..=29 | 31 | 32 | 34..=36 | 132 => 230,
        class => class,
    }
}

#[cfg(test)]
mod tests {
    use crate::font::sample::Sample;

    /// Where marks go. Letters are from 100 to 900 and up to 700, and the
    /// space for them is 1000 wide.
    fn place(text: &str) -> Vec<[f64; 3]> {
        let font = Sample::new("ag\u{301}\u{302}\u{323}\u{327}\u{5d0}\u{5b8}\u{5c1}")
            .with_box('g', [100, -200, 900, 700], 1000)
            .with_box('\u{301}', [0, 600, 200, 800], 500)
            .with_box('\u{302}', [0, 600, 200, 800], 500)
            .with_box('\u{323}', [0, -200, 200, -100], 500)
            .with_box('\u{327}', [0, -200, 200, 0], 500)
            .with_box('\u{5b8}', [0, -200, 200, -100], 500)
            .with_box('\u{5c1}', [0, 700, 100, 800], 500);
        let placed = font.place(text).into_iter();
        placed
            .map(|placed| [placed.advance, placed.x, placed.y])
            .collect()
    }

    #[test]
    fn marks_do_not_touch_letters() {
        // The gap is 62.5. Above, the first mark is on the letter, and the
        // second one on the first.
        let above = place("a\u{301}\u{302}");
        assert_eq!(above[0], [1000.0, 0.0, 0.0]);
        assert_eq!(above[1], [0.0, -600.0, 162.5]);
        assert_eq!(above[2], [0.0, -600.0, 425.0]);
        // Below, there is enough space already, or not. A cedilla touches the
        // letter.
        assert_eq!(place("a\u{323}")[1], [0.0, -600.0, 0.0]);
        assert_eq!(place("g\u{323}")[1], [0.0, -600.0, -162.5]);
        assert_eq!(place("g\u{327}")[1], [0.0, -600.0, -200.0]);
        // Without a letter, nothing happens but that there is no space.
        assert_eq!(place("\u{301}"), [[0.0, -500.0, 0.0]]);
    }

    #[test]
    fn marks_of_other_scripts() {
        // From right to left, the way to the letter is another one. The dot of
        // shin is on its right, and comes before a vowel, which is below.
        let hebrew = place("\u{5d0}\u{5b8}\u{5c1}");
        assert_eq!(hebrew[0], [1000.0, 0.0, 0.0]);
        assert_eq!(hebrew[1], [0.0, 900.0, 62.5]);
        assert_eq!(hebrew[2], [0.0, 400.0, 0.0]);
    }
}
