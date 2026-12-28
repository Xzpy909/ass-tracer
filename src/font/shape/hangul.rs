//! Korean: letters that are put together to blocks, one for each syllable.

use super::table::bit;
use super::{Font, Glyph};

const FIRST_BLOCK: u32 = 0xac00;
/// How many blocks there are for one first letter, and for one vowel.
const PER_FIRST: u32 = 21 * PER_VOWEL;
const PER_VOWEL: u32 = 28;

/// The first letters, vowels and last letters that blocks consist of. The
/// first of the last ones stands for none.
const FIRSTS: u32 = 0x1100;
const VOWELS: u32 = 0x1161;
const LASTS: u32 = 0x11a7;

fn is_first(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{115f}' | '\u{a960}'..='\u{a97c}')
}

fn is_vowel(c: char) -> bool {
    matches!(c, '\u{1160}'..='\u{11a7}' | '\u{d7b0}'..='\u{d7c6}')
}

fn is_last(c: char) -> bool {
    matches!(c, '\u{11a8}'..='\u{11ff}' | '\u{d7cb}'..='\u{d7fb}')
}

/// The single character for the letters of a syllable. Old letters have none.
fn block(first: char, vowel: char, last: Option<char>) -> Option<char> {
    let index = |c: char, start: u32, count: u32| {
        let index = u32::from(c).checked_sub(start)?;
        (index < count).then_some(index)
    };
    let last = last.map_or(Some(0), |c| index(c, LASTS, PER_VOWEL))?;
    let first = index(first, FIRSTS, 19)?;
    let vowel = index(vowel, VOWELS, PER_FIRST / PER_VOWEL)?;
    char::from_u32(FIRST_BLOCK + first * PER_FIRST + vowel * PER_VOWEL + last)
}

/// The letters of a block.
fn letters(block: char) -> Option<(char, char, Option<char>)> {
    let index = u32::from(block).checked_sub(FIRST_BLOCK)?;
    let first = char::from_u32(FIRSTS + index / PER_FIRST).filter(|_| index < 19 * PER_FIRST)?;
    let vowel = char::from_u32(VOWELS + index % PER_FIRST / PER_VOWEL)?;
    let last = match index % PER_VOWEL {
        0 => None,
        last => char::from_u32(LASTS + last),
    };
    Some((first, vowel, last))
}

impl Font {
    /// Uses one character for each syllable if the font has it, and otherwise
    /// one for each letter, which rules of the font can put together.
    pub(super) fn join_hangul(&self, glyphs: Vec<Glyph>) -> Vec<Glyph> {
        let has = |c: char| self.glyph(c).is_some();
        let mut joined: Vec<Glyph> = Vec::with_capacity(glyphs.len());
        // Where the last syllable starts, if there is nothing after it.
        let mut syllable = None;
        let mut i = 0;
        while i < glyphs.len() {
            let c = glyphs[i].c;
            let next = |by: usize| glyphs.get(i + by).map(|glyph| glyph.c);
            // Marks for tones come before the syllable in fonts.
            if matches!(c, '\u{302e}' | '\u{302f}') {
                let is_narrow = self.glyph(c).is_some_and(|id| self.advance(id) == 0.0);
                let cluster = glyphs[i].cluster;
                let start = syllable.take().unwrap_or_else(|| {
                    // There is nothing to put it on.
                    if has('\u{25cc}') {
                        joined.push(Glyph::new('\u{25cc}', cluster));
                        joined.len() - 1
                    } else {
                        joined.len()
                    }
                });
                let cluster = joined.get(start).map_or(cluster, |glyph| glyph.cluster);
                let place = if is_narrow { joined.len() } else { start };
                joined.insert(place, Glyph::new(c, cluster));
                i += 1;
                continue;
            }
            // The letters here, and how many characters they are.
            let found = if is_first(c) {
                next(1).filter(|c| is_vowel(*c)).map(|vowel| {
                    let last = next(2).filter(|c| is_last(*c));
                    ((c, vowel, last), if last.is_some() { 3 } else { 2 })
                })
            } else {
                letters(c).map(|letters| match (letters, next(1)) {
                    ((first, vowel, None), Some(last)) if is_last(last) => {
                        ((first, vowel, Some(last)), 2)
                    }
                    _ => (letters, 1),
                })
            };
            let Some(((first, vowel, last), count)) = found else {
                syllable = None;
                joined.push(glyphs[i].clone());
                i += 1;
                continue;
            };
            let cluster = glyphs[i].cluster;
            let start = joined.len();
            let block = block(first, vowel, last).filter(|c| has(*c));
            let parts = [Some(first), Some(vowel), last];
            if let Some(block) = block {
                joined.push(Glyph::new(block, cluster));
            } else if is_first(c) || parts.iter().flatten().all(|c| has(*c)) {
                let features = [b"ljmo", b"vjmo", b"tjmo"];
                for (c, tag) in parts.into_iter().zip(features) {
                    if let Some(c) = c {
                        let mut glyph = Glyph::new(c, cluster);
                        glyph.features |= bit(tag);
                        joined.push(glyph);
                    }
                }
            } else {
                joined.extend(glyphs[i..i + count].iter().cloned());
            }
            syllable = Some(start);
            i += count;
        }
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::sample::Sample;

    #[test]
    fn blocks_have_letters() {
        // The syllable "han" is h, a and n.
        let han = ('\u{1112}', '\u{1161}', Some('\u{11ab}'));
        assert_eq!(letters('한'), Some(han));
        assert_eq!(block(han.0, han.1, han.2), Some('한'));
        // The first and the last block.
        assert_eq!(letters('가'), Some(('\u{1100}', '\u{1161}', None)));
        assert_eq!(block('\u{1100}', '\u{1161}', None), Some('가'));
        assert_eq!(block('\u{1112}', '\u{1175}', Some('\u{11c2}')), Some('힣'));
        assert_eq!(letters('\u{d7a4}'), None);
        assert_eq!(letters('a'), None);
        // An old letter.
        assert_eq!(block('\u{1113}', '\u{1161}', None), None);
    }
    #[test]
    fn syllables_are_one_character_if_possible() {
        let letters = "\u{1112}\u{1161}\u{11ab}";
        let whole = Sample::new("한하\u{25cc}\u{302e}");
        assert_eq!(whole.shape(letters), "한");
        assert_eq!(whole.shape("하\u{11ab}"), "한");
        assert_eq!(whole.shape("하"), "하");
        // Fonts for old texts have the letters.
        let parts = Sample::new(letters);
        assert_eq!(parts.shape("한"), letters);
        assert_eq!(parts.shape(letters), letters);
        // The mark for a tone is drawn on the left.
        assert_eq!(whole.shape("한\u{302e}하"), "\u{302e}한하");
        assert_eq!(whole.shape("\u{302e}"), "\u{302e}\u{25cc}");
    }
}
