//! Khmer. Letters below another one have a sign in front of them, and all that
//! is drawn on the left has to move there.

use std::ops::Range;

use super::syllables::{
    Pattern, Place, Places, Reader, Roles, State, divide, insert_circles, ranges, repeat, roles,
};
use super::table::{Buffer, JOINER, Layout, MARKED, NON_JOINER, SYLLABLE, bit};
use super::{Engine, Features, Font, Options};
use crate::unicode::{self, Syllabic, sides};

roles! {
    CONSONANT,
    /// The letter ro, which is drawn on the left if it is below another one.
    RO,
    VOWEL,
    /// The sign that puts the next letter below the one before it.
    COENG,
    /// Signs that make another letter of the one before them.
    SHIFTER,
    // Vowel signs, by their place.
    LEFT,
    ABOVE,
    BELOW,
    RIGHT,
    /// Signs that can be anywhere.
    SIGN,
    /// Signs at the end of a syllable.
    LAST_SIGN,
    PLACEHOLDER,
    CIRCLE,
    INVISIBLE_JOINER,
}

const LETTERS: Roles = CONSONANT | RO | VOWEL;

const PATTERNS: [Pattern; 2] = [
    (State::Whole, |r, from| {
        rest(r, letter(r, from) | r.one(from, PLACEHOLDER | CIRCLE))
    }),
    (State::Broken, rest),
];

fn letter(r: &Reader, from: Places) -> Places {
    let end = r.one(from, LETTERS);
    end | r.one(r.maybe(end, INVISIBLE_JOINER), SHIFTER)
}

/// Everything after the first letter.
fn rest(r: &Reader, from: Places) -> Places {
    let letters = repeat(r.maybe(from, SHIFTER), |from| letter(r, r.one(from, COENG)));
    let signs = |from| repeat(from, |from| r.one(r.any(from, INVISIBLE_JOINER), SIGN));
    let left = signs(r.maybe(signs(letters), LEFT));
    let below = signs(r.maybe(left, BELOW));
    let above = signs(below | r.one(r.maybe(below, INVISIBLE_JOINER), ABOVE));
    let end = signs(r.maybe(above, RIGHT));
    let end = end | r.one(r.one(end, COENG), LETTERS);
    r.one(letters, COENG) | r.any(end, LAST_SIGN)
}

fn role(c: char) -> Roles {
    match c {
        '\u{179a}' => RO,
        '\u{17c9}' | '\u{17ca}' | '\u{17cc}' => SHIFTER,
        '\u{17c6}' | '\u{17cb}' | '\u{17cd}'..='\u{17d1}' => SIGN,
        '\u{17c7}' | '\u{17c8}' | '\u{17d3}' | '\u{17dd}' => LAST_SIGN,
        '\u{17d9}' | '\u{2015}' | '\u{2022}' | '\u{25fb}'..='\u{25fe}' => PLACEHOLDER,
        '\u{25cc}' => CIRCLE,
        _ => match unicode::syllabic(c) {
            Syllabic::Consonant => CONSONANT,
            Syllabic::VowelIndependent => VOWEL,
            Syllabic::InvisibleStacker => COENG,
            Syllabic::VowelDependent => match unicode::sides(c) {
                side if side & sides::RIGHT != 0 => RIGHT,
                side if side & sides::BOTTOM != 0 => BELOW,
                side if side & sides::TOP != 0 => ABOVE,
                _ => LEFT,
            },
            Syllabic::Number | Syllabic::ConsonantPlaceholder => PLACEHOLDER,
            Syllabic::Joiner | Syllabic::NonJoiner => INVISIBLE_JOINER,
            _ => 0,
        },
    }
}

/// Moves what is drawn on the left to the start, and chooses the features.
fn arrange(buffer: &mut Buffer, range: Range<usize>) {
    let Range { start, end } = range;
    for glyph in &mut buffer.glyphs[start + 1..end] {
        glyph.features |= bit(b"blwf") | bit(b"abvf") | bit(b"pstf");
    }
    let mut count = 0;
    for i in start + 1..end {
        let role = buffer.glyphs[i].role;
        if role == COENG && count <= 2 && i + 1 < end {
            count += 1;
            if buffer.glyphs[i + 1].role != RO {
                continue;
            }
            count = 2;
            buffer.merge_clusters(start..i + 2);
            let glyphs = &mut buffer.glyphs[start..end];
            glyphs[..i + 2 - start].rotate_right(2);
            for glyph in &mut glyphs[..2] {
                glyph.features |= bit(b"pref");
            }
            // Fonts can choose other shapes for what comes after it.
            for glyph in &mut glyphs[i + 2 - start..] {
                glyph.features |= bit(b"cfar");
            }
        } else if role == LEFT {
            buffer.move_glyph(i, start);
        }
    }
}

pub(super) fn replace(font: &Font, rules: &mut Layout, buffer: &mut Buffer, options: Options) {
    const CAREFUL: u8 = JOINER | NON_JOINER;
    for glyph in &mut buffer.glyphs {
        glyph.role = role(glyph.c);
    }
    divide(&mut buffer.glyphs, &PATTERNS, |_, _| true);
    insert_circles(font, buffer, CIRCLE, Place::End, 0);
    for range in ranges(&buffer.glyphs) {
        if buffer.glyphs[range.start].syllable.state != State::Other {
            arrange(buffer, range);
        }
    }
    rules.stage(
        buffer,
        &[
            (SYLLABLE, &[b"locl", b"ccmp"]),
            (
                SYLLABLE | CAREFUL | MARKED,
                &[b"pref", b"blwf", b"abvf", b"pstf", b"cfar"],
            ),
        ],
    );
    let presentation: [Features; 2] = [
        (CAREFUL, &[b"pres", b"abvs", b"blws", b"psts"]),
        (0, &[b"rlig", b"calt", b"rclt"]),
    ];
    let last = options.last_features(Engine::Khmer);
    rules.stage(buffer, &[&presentation[..], &last].concat());
}

#[cfg(test)]
mod tests {
    use crate::font::sample::{Sample, ligature, rules};

    #[test]
    fn some_parts_are_on_the_left() {
        // The letters ka and ro, the sign that puts a letter below another
        // one, the vowels e and oo, and a circle. The font has "r" for a ro
        // below a letter, and "k" for a ka.
        let font = Sample::new("\u{1780}\u{179a}\u{17d2}\u{17c1}\u{17c4}\u{17b6}\u{25cc}rk");
        let below = [("\u{17d2}\u{179a}", 'r'), ("\u{17d2}\u{1780}", 'k')];
        let below = below.map(|(parts, new)| ligature(&font.ids(parts), font.id(new)));
        let features: [(&[u8; 4], &[i32]); 2] = [(b"pref", &[0]), (b"blwf", &[1])];
        let table = rules(b"khmr", &features, below.to_vec());
        let font = font.with(b"GSUB", table);
        assert_eq!(font.shape("\u{1780}\u{17c1}"), "\u{17c1}\u{1780}");
        // This vowel is on both sides.
        let shaped = font.shape("\u{1780}\u{17c4}");
        assert_eq!(shaped, "\u{17c1}\u{1780}\u{17c4}");
        // The ro moves, but no other letter.
        assert_eq!(font.shape("\u{1780}\u{17d2}\u{179a}"), "r\u{1780}");
        assert_eq!(font.shape("\u{179a}\u{17d2}\u{1780}"), "\u{179a}k");
        let shaped = font.shape("\u{1780}\u{17d2}\u{179a}\u{17c1}");
        assert_eq!(shaped, "\u{17c1}r\u{1780}");
        assert_eq!(font.shape("\u{17c1}"), "\u{17c1}\u{25cc}");
    }
}
