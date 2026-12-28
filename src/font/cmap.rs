//! Finding the glyphs for characters.

use super::reader::{slice, u16_at, u32_at};
use super::{compare_range, search};

/// Limit for broken or hostile fonts: the most tables to choose from.
const MAX_CHOICES: usize = 256;

/// Which characters a font has.
#[derive(Clone, Copy, Debug)]
pub(super) struct Cmap {
    /// Where the best table starts.
    offset: usize,
    numbers: Numbers,
    /// Where the table for characters with another one that chooses a variant
    /// starts.
    variants: Option<usize>,
}

/// What the numbers in the table stand for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Numbers {
    Characters,
    /// Symbols have private characters.
    Symbols,
    /// So do letters in Arabic fonts that are older than Unicode. There are
    /// two orders, and this is where they start.
    Arabic(u32, &'static [(u32, &'static [u8])]),
}

impl Cmap {
    /// Chooses the best table, like Windows if there is one for it. The number
    /// for the kind of the characters comes from the table `OS/2`.
    pub(super) fn find(table: &[u8], charset: u8) -> Option<Self> {
        let count = usize::from(u16_at(table, 2)?).min(MAX_CHOICES);
        let mut best: Option<(u8, usize)> = None;
        let mut variants = None;
        for i in 0..count {
            let Some(record) = slice(table, 4 + 8 * i, 8) else {
                break;
            };
            let platform = (u16_at(record, 0)?, u16_at(record, 2)?);
            let offset = u32_at(record, 4)? as usize;
            let score = match (platform, u16_at(table, offset)) {
                ((0, 5), Some(14)) => {
                    variants = Some(offset);
                    continue;
                }
                (_, Some(0 | 4 | 6 | 10 | 12 | 13)) => match platform {
                    (3, 10) => 6,
                    (3, 1) => 5,
                    (3, 0) => SYMBOLS,
                    (0, 4 | 6) => 3,
                    (0, _) => 2,
                    (1, 0) => 1,
                    _ => continue,
                },
                _ => continue,
            };
            if best.is_none_or(|(other, _)| score > other) {
                best = Some((score, offset));
            }
        }
        let (score, offset) = best?;
        let numbers = match charset {
            _ if score != SYMBOLS => Numbers::Characters,
            178 => Numbers::Arabic(0xf100, SIMPLIFIED_ARABIC),
            179 => Numbers::Arabic(0xf200, TRADITIONAL_ARABIC),
            _ => Numbers::Symbols,
        };
        Some(Self {
            offset,
            numbers,
            variants,
        })
    }

    /// The glyph for a character, or `None` if the font does not have it.
    pub(super) fn glyph(&self, table: &[u8], c: char) -> Option<u16> {
        let table = table.get(self.offset..)?;
        let find = |code| lookup(table, code).filter(|glyph| *glyph != 0);
        let code = u32::from(c);
        match self.numbers {
            Numbers::Characters => find(code),
            // Some old fonts have their symbols at the usual characters.
            Numbers::Symbols => find(0xf000 | code).or_else(|| find(code)),
            Numbers::Arabic(start, order) => {
                let run = order.iter().rev().find(|(first, _)| *first <= code);
                let letter = run.and_then(|(first, run)| run.get((code - first) as usize));
                find(letter.map_or(code, |letter| start + u32::from(*letter)))
            }
        }
    }

    /// The glyph for a character in the variant that a second one chooses.
    pub(super) fn variant(&self, table: &[u8], c: char, selector: char) -> Option<u16> {
        let whole = table;
        let table = table.get(self.variants?..)?;
        let (code, selector) = (u32::from(c), u32::from(selector));
        // Three bytes, and what is after them.
        let start = |list: usize, i: usize, size: usize| {
            let at = list + 4 + size * i;
            Some((u32_at(table, at)? >> 8, at + 3))
        };
        let find = |list: usize, size: usize, wanted: u32| {
            let count = u32_at(table, list)? as usize;
            let i = search(count, |i| Some(start(list, i, size)?.0.cmp(&wanted)))?;
            Some(start(list, i, size)?.1)
        };
        let lists = find(6, 11, selector)?;
        let [usual, other] = [0, 4].map(|i| u32_at(table, lists + i).filter(|list| *list != 0));
        // Ranges of characters that look like this anyway.
        let is_usual = |list: usize| {
            let count = u32_at(table, list)? as usize;
            search(count, |i| {
                let (first, more) = start(list, i, 4)?;
                let last = first + u32::from(*table.get(more)?);
                Some(compare_range(&(first..=last), &code))
            })
        };
        if usual.and_then(|list| is_usual(list as usize)).is_some() {
            return self.glyph(whole, c);
        }
        let glyph = u16_at(table, find(other? as usize, 5, code)?)?;
        (glyph != 0).then_some(glyph)
    }
}

/// How good a table for symbols is.
const SYMBOLS: u8 = 4;

/// Looks up a number in a table of any format.
fn lookup(table: &[u8], code: u32) -> Option<u16> {
    let small = u16::try_from(code).ok();
    match u16_at(table, 0)? {
        0 => slice(table, 6 + code as usize, 1)
            .filter(|_| code < 256)
            .map(|b| u16::from(b[0])),
        4 => {
            let code = small?;
            let segments = usize::from(u16_at(table, 6)? / 2);
            let ends = 14;
            let starts = ends + 2 * segments + 2;
            let deltas = starts + 2 * segments;
            let offsets = deltas + 2 * segments;
            let i = search(segments, |i| {
                let range = u16_at(table, starts + 2 * i)?..=u16_at(table, ends + 2 * i)?;
                Some(compare_range(&range, &code))
            })?;
            let from_start = code - u16_at(table, starts + 2 * i)?;
            let delta = u16_at(table, deltas + 2 * i)?;
            let position = offsets + 2 * i;
            let offset = u16_at(table, position)?;
            if offset == 0 {
                return Some(code.wrapping_add(delta));
            }
            let glyph = u16_at(
                table,
                position + usize::from(offset) + 2 * usize::from(from_start),
            )?;
            (glyph != 0).then(|| glyph.wrapping_add(delta))
        }
        6 => {
            let index = small?.checked_sub(u16_at(table, 6)?)?;
            (index < u16_at(table, 8)?)
                .then(|| u16_at(table, 10 + 2 * usize::from(index)))
                .flatten()
        }
        10 => {
            let index = code.checked_sub(u32_at(table, 12)?)?;
            (index < u32_at(table, 16)?)
                .then(|| u16_at(table, 20 + 2 * index as usize))
                .flatten()
        }
        format @ (12 | 13) => {
            let groups = u32_at(table, 12)? as usize;
            let group = |i: usize| slice(table, 16 + 12 * i, 12);
            let i = search(groups, |i| {
                let range = u32_at(group(i)?, 0)?..=u32_at(group(i)?, 4)?;
                Some(compare_range(&range, &code))
            })?;
            // All characters of a group can have the same glyph.
            let index = if format == 12 {
                code - u32_at(group(i)?, 0)?
            } else {
                0
            };
            u16::try_from(u32_at(group(i)?, 8)?.checked_add(index)?).ok()
        }
        _ => None,
    }
}

/// The places of characters in the order "Simplified Arabic".
const SIMPLIFIED_ARABIC: &[(u32, &[u8])] = &[
    (0x0020, &[0x20, 0x21, 0x22]),
    (0x0025, &[0x25]),
    (
        0x0028,
        &[
            0x28, 0x29, 0x2a, 0x2b, 0x5e, 0x2d, 0x2e, 0x2f, 0xb0, 0xb1, 0xb2, 0xb3, 0xb4, 0xb5,
            0xb6, 0xb7, 0xb8, 0xb9, 0x3a, 0x3b,
        ],
    ),
    (0x003d, &[0x3d]),
    (0x003f, &[0x3f]),
    (0x005b, &[0x5b, 0x5c, 0x5d]),
    (0x00ab, &[0x23]),
    (0x00bb, &[0x24]),
    (0x00d7, &[0x26]),
    (0x00f7, &[0x27]),
    (0x060c, &[0x2c]),
    (0x061b, &[0x3b]),
    (0x061f, &[0x3f]),
    (
        0x0621,
        &[
            0xad, 0x45, 0x43, 0xbb, 0x47, 0xba, 0x41, 0x4a, 0xa9, 0x4c, 0x4e, 0x51, 0x54, 0x57,
            0x58, 0x59, 0x5a, 0x60, 0x62, 0x64, 0x66, 0x68, 0x69, 0x6a, 0x6e, 0x72, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x5f, 0x75, 0x78, 0x7a, 0x7c, 0x7e, 0xe1, 0xa4, 0xa5, 0xac, 0xa8,
            0xc7, 0xc8, 0xcb, 0xc4, 0xc5, 0xca, 0xc9, 0xc6, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ],
    ),
    (
        0x0660,
        &[0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39],
    ),
    (0x066b, &[0x5e, 0x5e]),
    (0x200c, &[0x0c, 0x0d, 0x0e, 0x0f]),
    (0x2018, &[0x3c, 0x3e]),
    (
        0xfe81,
        &[
            0x45, 0x46, 0x43, 0x44, 0xbb, 0xbb, 0x47, 0x48, 0xba, 0xaf, 0xae, 0xae, 0x41, 0x42,
            0x4a, 0x4a, 0x49, 0x49, 0xa9, 0xaa, 0x4c, 0x4c, 0x4b, 0x4b, 0x4e, 0x4e, 0x4d, 0x4d,
            0x51, 0x50, 0x4f, 0x4f, 0x54, 0x53, 0x52, 0x52, 0x57, 0x56, 0x55, 0x55, 0x58, 0x58,
            0x59, 0x59, 0x5a, 0x5a, 0x60, 0x60, 0x62, 0x62, 0x61, 0x61, 0x64, 0x64, 0x63, 0x63,
            0x66, 0x66, 0x65, 0x65, 0x68, 0x68, 0x67, 0x67, 0x69, 0x69, 0x69, 0x69, 0x6a, 0x6a,
            0x6a, 0x6a, 0x6e, 0x6d, 0x6b, 0x6c, 0x72, 0x71, 0x6f, 0x70, 0x75, 0x75, 0x73, 0x74,
            0x78, 0x78, 0x76, 0x77, 0x7a, 0x7a, 0x79, 0x79, 0x7c, 0x7c, 0x7b, 0x7b, 0x7e, 0x7e,
            0x7d, 0x7d, 0xe1, 0xe1, 0x7f, 0x7f, 0xa4, 0xa3, 0xa1, 0xa2, 0xa5, 0xa5, 0xac, 0xab,
            0xa8, 0xa7, 0xa6, 0xa6, 0xc0, 0xc1, 0xbe, 0xbf, 0xc2, 0xc3, 0xbd, 0xbc,
        ],
    ),
];

/// The same for "Traditional Arabic", which has more ligatures.
const TRADITIONAL_ARABIC: &[(u32, &[u8])] = &[
    (0x0020, &[0x20, 0x21, 0x22]),
    (0x0025, &[0x25]),
    (0x0028, &[0x28, 0x29, 0x2a, 0x2b, 0x5e, 0x2d, 0x2e, 0x2f]),
    (0x003a, &[0x3a, 0x3b]),
    (0x003d, &[0x3d]),
    (0x003f, &[0x3f]),
    (0x005b, &[0x5b]),
    (0x005d, &[0x5d]),
    (0x00ab, &[0x23]),
    (0x00bb, &[0x24]),
    (0x00d7, &[0x26]),
    (0x00f7, &[0x27]),
    (0x060c, &[0x2c]),
    (0x061b, &[0x3b]),
    (0x061f, &[0x3f]),
    (
        0x0621,
        &[
            0xd5, 0x45, 0x43, 0xda, 0x47, 0xd9, 0x41, 0x4c, 0xd1, 0x50, 0x54, 0x58, 0x60, 0x64,
            0x65, 0x67, 0x69, 0x6b, 0x70, 0x74, 0x78, 0x7e, 0xa2, 0xa3, 0xaa, 0xae, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x5f, 0xb2, 0xb6, 0xba, 0xbe, 0xc2, 0xc6, 0xca, 0xcb, 0xd4, 0xd0,
            0xe7, 0xe8, 0xeb, 0xe4, 0xe5, 0xea, 0xe9, 0xe6, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ],
    ),
    (
        0x0660,
        &[0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39],
    ),
    (0x066b, &[0x5e, 0x5e]),
    (0x200c, &[0x0c, 0x0d, 0x0e, 0x0f]),
    (0x201c, &[0x3c, 0x3e]),
    (0xfc08, &[0x02]),
    (0xfc0a, &[0x1d]),
    (0xfc0e, &[0x03]),
    (0xfc10, &[0x1e]),
    (0xfc12, &[0x04]),
    (0xfc32, &[0x9f]),
    (0xfc3f, &[0x12, 0x13, 0x14, 0x05, 0x95, 0x1c]),
    (0xfc4e, &[0x06]),
    (0xfc50, &[0x1f]),
    (0xfc5e, &[0xef]),
    (0xfc60, &[0xec, 0xed, 0xf0]),
    (0xfc6a, &[0x15]),
    (0xfc6d, &[0x92]),
    (0xfc70, &[0x16]),
    (0xfc73, &[0x93]),
    (0xfc91, &[0x17]),
    (0xfc94, &[0x94]),
    (0xfc9c, &[0x80, 0x81, 0x82, 0x96]),
    (0xfca1, &[0x83, 0x84, 0x85, 0x97]),
    (0xfca8, &[0x9a]),
    (0xfcaa, &[0x9b]),
    (0xfcac, &[0x9c]),
    (0xfcb0, &[0x18]),
    (
        0xfcc9,
        &[
            0x86, 0x87, 0x88, 0x9d, 0x1a, 0x89, 0x8a, 0x8b, 0x9e, 0x8d, 0x8e,
        ],
    ),
    (0xfcd5, &[0x98]),
    (0xfcda, &[0x8f, 0x90, 0x91, 0x99]),
    (0xfd30, &[0x19]),
    (0xfd3e, &[0x7b, 0x7d]),
    (0xfd88, &[0x10]),
    (
        0xfe81,
        &[
            0x45, 0x46, 0x43, 0x44, 0xda, 0xdb, 0x47, 0x48, 0xd9, 0xd8, 0xd6, 0xd7, 0x41, 0x42,
            0x4c, 0x4b, 0x49, 0x4a, 0xd1, 0xd2, 0x50, 0x4f, 0x4d, 0x4e, 0x54, 0x53, 0x51, 0x52,
            0x58, 0x57, 0x55, 0x56, 0x60, 0x5c, 0x59, 0x5a, 0x64, 0x63, 0x61, 0x62, 0x65, 0x66,
            0x67, 0x68, 0x69, 0x6a, 0x6b, 0x6c, 0x70, 0x6f, 0x6d, 0x6e, 0x74, 0x73, 0x71, 0x72,
            0x78, 0x77, 0x75, 0x76, 0x7e, 0x7c, 0x79, 0x7a, 0xa2, 0xa1, 0x7f, 0xf1, 0xa6, 0xa5,
            0xa3, 0xa4, 0xaa, 0xa9, 0xa7, 0xa8, 0xae, 0xad, 0xab, 0xac, 0xb2, 0xb1, 0xaf, 0xb0,
            0xb6, 0xb5, 0xb3, 0xb4, 0xba, 0xb9, 0xb7, 0xb8, 0xbe, 0xbd, 0xbb, 0xbc, 0xc2, 0xc1,
            0xbf, 0xc0, 0xc6, 0xc5, 0xc3, 0xc4, 0xca, 0xc9, 0xc7, 0xc8, 0xcb, 0xcc, 0xd4, 0xd3,
            0xd0, 0xcf, 0xcd, 0xce, 0xe0, 0xe1, 0xde, 0xdf, 0xe2, 0xe3, 0xdc, 0xdd,
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::sample::{far, table, words};

    /// Glyphs from a list that is for characters.
    fn glyphs(list: Vec<u8>, text: &str) -> Vec<Option<u16>> {
        let table = table![0, 1, 3, 10, far(list)];
        let cmap = Cmap::find(&table, 0).unwrap();
        text.chars().map(|c| cmap.glyph(&table, c)).collect()
    }

    #[test]
    fn all_formats() {
        let mut bytes = words(&[0, 262, 0]);
        bytes.extend((0..=255).map(|c| {
            if c == b'b' {
                6
            } else {
                5 * u8::from(c == b'a')
            }
        }));
        // The one in parts has a difference to the characters, or a list.
        let difference = [4, 0, 0, 4, 0, 0, 0, 98, -1, 0, 97, -1, -92, 1, 0, 0];
        let list = [4, 0, 0, 4, 0, 0, 0, 98, -1, 0, 97, -1, 0, 1, 4, 0, 5, 6];
        let lists = [
            bytes,
            words(&difference),
            words(&list),
            words(&[6, 0, 0, 97, 2, 5, 6]),
            words(&[10, 0, 0, 0, 0, 0, 0, 97, 0, 2, 5, 6]),
            words(&[12, 0, 0, 0, 0, 0, 0, 1, 0, 97, 0, 98, 0, 5]),
        ];
        for list in lists {
            let format = list[1];
            let found = glyphs(list, "`abc\u{10061}");
            assert_eq!(found, [None, Some(5), Some(6), None, None], "{format}");
        }
        // Many characters with one glyph.
        let same = words(&[13, 0, 0, 0, 0, 0, 0, 1, 0, 97, 1, 98, 0, 5]);
        let found = glyphs(same, "`ab\u{10061}\u{10063}");
        assert_eq!(found, [None, Some(5), Some(5), Some(5), None]);
    }

    /// A list with one character.
    fn single(c: i32, glyph: i32) -> crate::font::sample::Field {
        far(words(&[6, 0, 0, c, 1, glyph]))
    }

    #[test]
    fn the_best_list_counts() {
        let glyph = |table: &[u8]| Cmap::find(table, 0)?.glyph(table, 'a');
        let [mac, unicode, windows, large] = [(1, 0), (0, 3), (3, 1), (3, 10)];
        let both = |a: (i32, i32), b: (i32, i32)| {
            let table = table![0, 2, a.0, a.1, single(97, 1), b.0, b.1, single(97, 2)];
            glyph(&table)
        };
        assert_eq!(both(mac, unicode), Some(2));
        assert_eq!(both(windows, unicode), Some(1));
        assert_eq!(both(windows, large), Some(2));
        assert_eq!(glyph(&table![0, 1, 7, 7, single(97, 1)]), None);
    }

    #[test]
    fn symbols_and_old_arabic_fonts() {
        let find = |c: i32, charset: u8, wanted: char| {
            let table = table![0, 1, 3, 0, single(c, 1)];
            Cmap::find(&table, charset)?.glyph(&table, wanted)
        };
        assert_eq!(find(0xf061, 0, 'a'), Some(1));
        assert_eq!(find(0x61, 0, 'a'), Some(1));
        assert_eq!(find(0x62, 0, 'a'), None);
        // The letter beh in the two orders.
        assert_eq!(find(0xf14a, 178, '\u{628}'), Some(1));
        assert_eq!(find(0xf24a, 179, '\u{628}'), None);
        let place = TRADITIONAL_ARABIC.iter().find(|(first, _)| *first == 0x621);
        let place = 0xf200 + i32::from(place.unwrap().1[7]);
        assert_eq!(find(place, 179, '\u{628}'), Some(1));
        assert_eq!(find(0xf14a, 0, '\u{628}'), None);
    }

    #[test]
    fn variants() {
        // One "a" looks like this anyway, and "b" has another glyph.
        let mut variants = words(&[14, 0, 0, 0, 1]);
        variants.extend([0, 0xfe, 0, 0, 0, 0, 21, 0, 0, 0, 29]);
        variants.extend([0, 0, 0, 1, 0, 0, b'a', 0]);
        variants.extend([0, 0, 0, 1, 0, 0, b'b', 0, 9]);
        let letters = far(words(&[6, 0, 0, 97, 2, 5, 6]));
        let table = table![0, 2, 0, 5, far(variants), 3, 10, letters];
        let cmap = Cmap::find(&table, 0).unwrap();
        assert_eq!(cmap.variant(&table, 'a', '\u{fe00}'), Some(5));
        assert_eq!(cmap.variant(&table, 'b', '\u{fe00}'), Some(9));
        assert_eq!(cmap.variant(&table, 'c', '\u{fe00}'), None);
        assert_eq!(cmap.variant(&table, 'a', '\u{fe01}'), None);
        assert_eq!(cmap.glyph(&table, 'b'), Some(6));
    }
}
