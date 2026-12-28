//! Thai and Lao: the vowel that is above and after its letter, and the shapes
//! of marks in old fonts.

use super::{Font, Glyph};

/// Splits the vowel am into a ring above the letter and a normal vowel. The
/// ring goes below the marks that are there already.
pub(super) fn split_vowels(glyphs: &mut Vec<Glyph>) {
    // The characters of Lao are in the same order as those of Thai.
    let to_thai = |c: char| char::from_u32(u32::from(c) & !0x80).unwrap_or(c);
    let is_above = |glyph: &&Glyph| {
        matches!(
            to_thai(glyph.c),
            '\u{e31}' | '\u{e34}'..='\u{e37}' | '\u{e3b}' | '\u{e47}'..='\u{e4e}'
        )
    };
    let mut i = 0;
    while i < glyphs.len() {
        let (ring, vowel) = match glyphs[i].c {
            '\u{e33}' => ('\u{e4d}', '\u{e32}'),
            '\u{eb3}' => ('\u{ecd}', '\u{eb2}'),
            _ => {
                i += 1;
                continue;
            }
        };
        let marks = glyphs[..i].iter().rev().take_while(is_above).count();
        // What belongs to the vowel belongs to the letter before it.
        let old = glyphs[i].cluster;
        let cluster = glyphs[i.saturating_sub(1)].cluster;
        glyphs[i] = Glyph::new(vowel, cluster);
        for glyph in glyphs[i + 1..]
            .iter_mut()
            .take_while(|glyph| glyph.cluster == old)
        {
            glyph.cluster = cluster;
        }
        glyphs.insert(i - marks, Glyph::new(ring, cluster));
        i += 2;
    }
}

/// How a mark or letter is changed so that it does not touch others.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Down,
    Left,
    DownLeft,
    /// Without the part below the letter.
    Cut,
}

/// The space above a letter.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Above {
    Free,
    /// The right side of the letter is there.
    Narrow,
    /// There is a mark on its left side.
    NarrowMarked,
    Full,
}

/// The space below a letter.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Below {
    Free,
    /// There is a part of the letter that can be left out.
    Removable,
    Full,
}

impl Font {
    /// Fonts from before there were rules have marks for all places as
    /// separate characters.
    pub(super) fn choose_thai_shapes(&self, glyphs: &mut [Glyph]) {
        let mut letter = 0;
        let (mut above, mut below) = (Above::Full, Below::Full);
        for i in 0..glyphs.len() {
            let mut change = None;
            match glyphs[i].c {
                // Vowels above.
                '\u{e31}' | '\u{e34}'..='\u{e37}' | '\u{e47}' | '\u{e4d}' | '\u{e4e}' => {
                    if above == Above::Narrow {
                        change = Some((i, Change::Left));
                        above = Above::NarrowMarked;
                    } else {
                        above = Above::Full;
                    }
                }
                // Tones, which are higher if there is a vowel.
                '\u{e48}'..='\u{e4c}' => {
                    let how = match above {
                        Above::Free => Some(Change::Down),
                        Above::Narrow => Some(Change::DownLeft),
                        Above::NarrowMarked => Some(Change::Left),
                        Above::Full => None,
                    };
                    change = how.map(|how| (i, how));
                    above = match above {
                        Above::Narrow => Above::NarrowMarked,
                        _ => Above::Full,
                    };
                }
                // Vowels below.
                '\u{e38}'..='\u{e3a}' => {
                    change = match below {
                        Below::Free => None,
                        Below::Removable => Some((letter, Change::Cut)),
                        Below::Full => Some((i, Change::Down)),
                    };
                    below = Below::Full;
                }
                c => {
                    letter = i;
                    (above, below) = match c {
                        '\u{e1b}' | '\u{e1d}' | '\u{e1f}' => (Above::Narrow, Below::Free),
                        '\u{e0d}' | '\u{e10}' => (Above::Free, Below::Removable),
                        '\u{e0e}' | '\u{e0f}' => (Above::Free, Below::Full),
                        '\u{e01}'..='\u{e2e}' => (Above::Free, Below::Free),
                        _ => (Above::Full, Below::Full),
                    };
                }
            }
            let shape = change.and_then(|(i, change)| Some((i, shapes(glyphs[i].c, change)?)));
            if let Some((i, shapes)) = shape
                && let Some(c) = shapes.into_iter().find(|c| self.glyph(*c).is_some())
            {
                glyphs[i].become_character(c);
            }
        }
    }
}

/// The characters for a changed letter or mark in fonts for Windows and for
/// the Mac.
fn shapes(c: char, change: Change) -> Option<[char; 2]> {
    // The tones are next to each other.
    let tone = |first: u32| {
        let index = u32::from(c).checked_sub(0xe48).filter(|index| *index < 5)?;
        char::from_u32(first + index)
    };
    let mac_tone = |first: u32| {
        let index = u32::from(c).checked_sub(0xe48)?;
        char::from_u32(first + 3 * index)
    };
    Some(match (change, c) {
        (Change::Down, '\u{e38}') => ['\u{f718}', '\u{f89b}'],
        (Change::Down, '\u{e39}') => ['\u{f719}', '\u{f89c}'],
        (Change::Down, '\u{e3a}') => ['\u{f71a}', '\u{f89d}'],
        (Change::Down, _) => [tone(0xf70a)?, mac_tone(0xf88b)?],
        (Change::DownLeft, _) => [tone(0xf705)?, mac_tone(0xf88c)?],
        (Change::Left, '\u{e31}') => ['\u{f710}', '\u{f884}'],
        (Change::Left, '\u{e34}') => ['\u{f701}', '\u{f885}'],
        (Change::Left, '\u{e35}') => ['\u{f702}', '\u{f886}'],
        (Change::Left, '\u{e36}') => ['\u{f703}', '\u{f887}'],
        (Change::Left, '\u{e37}') => ['\u{f704}', '\u{f888}'],
        (Change::Left, '\u{e47}') => ['\u{f712}', '\u{f889}'],
        (Change::Left, '\u{e4d}') => ['\u{f711}', '\u{f899}'],
        (Change::Left, _) => [tone(0xf713)?, mac_tone(0xf88a)?],
        (Change::Cut, '\u{e0d}') => ['\u{f70f}', '\u{f89a}'],
        (Change::Cut, '\u{e10}') => ['\u{f700}', '\u{f89e}'],
        (Change::Cut, _) => return None,
    })
}

#[cfg(test)]
mod tests {
    use crate::font::sample::Sample;

    #[test]
    fn the_vowel_am_has_two_parts() {
        let font = Sample::new("\u{e01}\u{e32}\u{e49}\u{e4d}\u{eb2}\u{e81}\u{ecd}\u{ec9}");
        assert_eq!(font.shape("\u{e01}\u{e33}"), "\u{e01}\u{e4d}\u{e32}");
        // The ring is below the tone.
        let shaped = font.shape("\u{e01}\u{e49}\u{e33}");
        assert_eq!(shaped, "\u{e01}\u{e4d}\u{e49}\u{e32}");
        let shaped = font.shape("\u{e81}\u{ec9}\u{eb3}");
        assert_eq!(shaped, "\u{e81}\u{ecd}\u{ec9}\u{eb2}");
        let clusters: Vec<usize> = font.place("\u{e01}\u{e49}\u{e33}\u{e01}")[..]
            .iter()
            .map(|placed| placed.cluster)
            .collect();
        assert_eq!(clusters, [0, 0, 0, 0, 3]);
    }

    #[test]
    fn old_fonts_have_marks_for_all_places() {
        let shapes = "\u{f70b}\u{f706}\u{f701}\u{f714}\u{f718}\u{f70f}";
        let letters = "\u{e01}\u{e1b}\u{e0d}\u{e0e}\u{e34}\u{e38}\u{e49}";
        let font = Sample::new(&[letters, shapes].concat());
        // A tone is lower without a vowel, and further to the left on a tall
        // letter.
        assert_eq!(font.shape("\u{e01}\u{e49}"), "\u{e01}\u{f70b}");
        assert_eq!(font.shape("\u{e01}\u{e34}\u{e49}"), "\u{e01}\u{e34}\u{e49}");
        assert_eq!(font.shape("\u{e1b}\u{e49}"), "\u{e1b}\u{f706}");
        let shaped = font.shape("\u{e1b}\u{e34}\u{e49}");
        assert_eq!(shaped, "\u{e1b}\u{f701}\u{f714}");
        // What is below the letter goes away, or the vowel is lower.
        assert_eq!(font.shape("\u{e0d}\u{e38}"), "\u{f70f}\u{e38}");
        assert_eq!(font.shape("\u{e0e}\u{e38}"), "\u{e0e}\u{f718}");
        assert_eq!(font.shape("\u{e01}\u{e38}"), "\u{e01}\u{e38}");
    }
}
