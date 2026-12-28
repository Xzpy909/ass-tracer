//! The old table for kerning, which fonts without `GPOS` have.

use super::table::Buffer;
use super::{Hidden, Kind};
use crate::font::reader::{i16_at, u16_at, u32_at};
use crate::font::search;

/// Limit for broken or hostile fonts.
const MAX_SUBTABLES: u32 = 32;

pub(super) fn apply(table: &[u8], buffer: &mut Buffer, right_to_left: bool) {
    let is_letter = |i: &usize| {
        let glyph = &buffer.glyphs[*i];
        glyph.kind != Kind::Mark && glyph.hidden == Hidden::No
    };
    let letters: Vec<usize> = (0..buffer.glyphs.len()).filter(is_letter).collect();
    let subtables = subtables(table);
    for pair in letters.windows(2) {
        // The table has the one on the left first.
        let (left, right) = if right_to_left {
            (pair[1], pair[0])
        } else {
            (pair[0], pair[1])
        };
        let ids = (buffer.glyphs[left].id, buffer.glyphs[right].id);
        let distances = subtables.iter().filter_map(|table| table.find(ids));
        let by: f64 = distances.map(f64::from).sum();
        // Both sides get the same share.
        buffer.positions[left].advance += by / 2.0;
        buffer.positions[right].advance += by / 2.0;
        buffer.positions[right].x += by / 2.0;
    }
}

/// Distances between glyphs.
struct Subtable<'a> {
    format: u16,
    table: &'a [u8],
    /// Where the part starts that depends on the format.
    start: usize,
}

/// The subtables for horizontal text.
fn subtables(table: &[u8]) -> Vec<Subtable<'_>> {
    let mut subtables = Vec::new();
    // Fonts for old Apple computers have another header.
    let is_old = u32_at(table, 0) == Some(0x0001_0000);
    let (count, mut rest) = if is_old {
        (u32_at(table, 4), table.get(8..))
    } else {
        let count = u16_at(table, 2).filter(|_| u16_at(table, 0) == Some(0));
        (count.map(u32::from), table.get(4..))
    };
    for i in 0..count.unwrap_or(0).min(MAX_SUBTABLES) {
        let Some(table) = rest else {
            break;
        };
        let (length, flags) = if is_old {
            (u32_at(table, 0), u16_at(table, 4))
        } else {
            (u16_at(table, 2).map(u32::from), u16_at(table, 4))
        };
        let (Some(length), Some(flags)) = (length, flags) else {
            break;
        };
        // Neither vertical text nor shifts, nor limits.
        let (is_wanted, format, start) = if is_old {
            (flags >> 8 == 0, flags & 0xff, 8)
        } else {
            (flags & 7 == 1, flags >> 8, 6)
        };
        if is_wanted {
            subtables.push(Subtable {
                format,
                table,
                start,
            });
        }
        // The length of the last one can be too large for its field.
        if i + 1 < count.unwrap_or(0) {
            rest = table.get((length as usize).max(start)..);
        }
    }
    subtables
}

impl Subtable<'_> {
    fn find(&self, (left, right): (u16, u16)) -> Option<i16> {
        let Self { table, start, .. } = *self;
        match self.format {
            // A list of pairs.
            0 => {
                let count = usize::from(u16_at(table, start)?);
                let wanted = u32::from(left) << 16 | u32::from(right);
                let place = |i: usize| start + 8 + 6 * i;
                let i = search(count, |i| Some(u32_at(table, place(i))?.cmp(&wanted)))?;
                i16_at(table, place(i) + 4)
            }
            // Classes of glyphs. Their numbers are offsets, which are added.
            2 => {
                let class = |position: usize, glyph: u16| {
                    let classes = table.get(usize::from(u16_at(table, position)?)..)?;
                    let index = glyph.checked_sub(u16_at(classes, 0)?);
                    let index = index.filter(|index| Some(*index) < u16_at(classes, 2));
                    u16_at(classes, 4 + 2 * usize::from(index?)).map(usize::from)
                };
                let sum =
                    class(start + 2, left).unwrap_or(0) + class(start + 4, right).unwrap_or(0);
                i16_at(table, sum.max(usize::from(u16_at(table, start + 6)?)))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::font::sample::{Sample, table, words};

    /// The advances and shifts of letters, which are 1000 wide.
    fn place(kern: Vec<u8>, text: &str) -> Vec<[f64; 2]> {
        let font = Sample::new("abc\u{5d0}\u{5d1}\u{301}").with(b"kern", kern);
        let placed = font.place(text).into_iter();
        placed.map(|placed| [placed.advance, placed.x]).collect()
    }

    #[test]
    fn pairs() {
        // The first letter is closer to the second one, and the first letter
        // of Hebrew is on the right of the second one.
        let pairs = &[2, 0, 0, 0, 1, 2, -200, 5, 4, 100][..];
        let modern = table![0, 1, 0, 34, 1, pairs];
        let old = table![1, 0, 0, 1, 0, 36, 0, 0, pairs];
        for kern in [modern, old] {
            let both_sides = [[900.0, 0.0], [900.0, -100.0], [1000.0, 0.0]];
            assert_eq!(place(kern.clone(), "abb"), both_sides);
            assert_eq!(place(kern.clone(), "a\u{301}b")[2], [900.0, -100.0]);
            let hebrew = place(kern, "\u{5d0}\u{5d1}");
            assert_eq!(hebrew, [[1050.0, 50.0], [1050.0, 0.0]]);
        }
    }

    #[test]
    fn classes() {
        // One row for "b", and one column for "c". The numbers are places in
        // the table.
        let head = words(&[0, 42, 0x0201, 4, 22, 32, 14]);
        let values = words(&[0, 0, 0, -200]);
        let left = words(&[1, 3, 14, 18, 14]);
        let right = words(&[1, 3, 0, 0, 2]);
        let table = [head, values, left, right].concat();
        let kern = [words(&[0, 1]), table].concat();
        assert_eq!(place(kern.clone(), "bc"), [[900.0, 0.0], [900.0, -100.0]]);
        assert_eq!(place(kern, "ac"), [[1000.0, 0.0]; 2]);
    }

    #[test]
    fn some_tables_are_not_for_this() {
        // This one is for vertical text.
        let pairs = &[1, 0, 0, 0, 1, 2, -200][..];
        let kern = table![0, 1, 0, 28, 0, pairs];
        assert_eq!(place(kern, "ab"), [[1000.0, 0.0]; 2]);
    }
}
