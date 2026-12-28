//! Myanmar. The first letter is the base, and the parts around it come in an
//! order that hardly depends on the font.

use std::ops::Range;

use super::syllables::{
    Pattern, Place, Places, Reader, Roles, State, divide, insert_circles, ranges, repeat,
    reverse_left_vowels, roles,
};
use super::table::{Buffer, JOINER, Layout, SYLLABLE};
use super::{Engine, Features, Font, Options};
use crate::unicode::{self, Syllabic, sides};

roles! {
    CONSONANT,
    /// Letters that can turn into a mark above the next one.
    RA,
    /// Letters that do so without other signs.
    STACKER,
    VOWEL,
    PLACEHOLDER,
    CIRCLE,
    /// The sign that puts the next letter below the one before it.
    VIRAMA,
    /// The sign that takes the vowel away.
    ASAT,
    DOT_BELOW,
    ANUSVARA,
    // Vowel signs, by their place.
    LEFT,
    ABOVE,
    BELOW,
    RIGHT,
    // Letters that are signs on the one before them.
    MEDIAL_YA,
    MEDIAL_RA,
    MEDIAL_WA,
    MEDIAL_HA,
    MEDIAL_LA,
    /// Tones that come after everything else, and those with other signs.
    LAST_TONE,
    TONE,
    SELECTOR,
    INVISIBLE_JOINER,
}

/// All that can be the base.
const LETTERS: Roles = CONSONANT | RA | STACKER | VOWEL | PLACEHOLDER | CIRCLE;

const PATTERNS: [Pattern; 3] = [
    (State::Whole, |r, from| {
        let start = from | kinzi(r, from) | r.one(from, STACKER);
        let letter = r.one(start, LETTERS & !STACKER);
        rest(r, r.maybe(letter, SELECTOR))
    }),
    (State::Other, |r, from| r.one(from, INVISIBLE_JOINER)),
    (State::Broken, |r, from| {
        rest(r, r.maybe(from | kinzi(r, from), SELECTOR))
    }),
];

/// A letter that turns into a mark above the next one.
fn kinzi(r: &Reader, from: Places) -> Places {
    r.one(r.one(r.one(from, RA), ASAT), VIRAMA)
}

/// The dot below a letter, which can take a sign with it.
fn dot(r: &Reader, from: Places) -> Places {
    from | r.maybe(r.one(from, DOT_BELOW), ASAT)
}

/// Everything after the first letter.
fn rest(r: &Reader, from: Places) -> Places {
    let letters = repeat(from, |from| {
        r.maybe(r.one(r.one(from, VIRAMA), CONSONANT | RA | VOWEL), SELECTOR)
    });
    let start = r.maybe(r.maybe(r.any(letters, ASAT), MEDIAL_YA), ASAT);
    let start = r.maybe(start, MEDIAL_RA);
    let wa = r.one(start, MEDIAL_WA);
    let ha = r.one(start | wa, MEDIAL_HA);
    let la = r.one(start | wa | ha, MEDIAL_LA);
    let start = start | r.maybe(wa | ha | la, ASAT);
    let left = repeat(start, |from| r.maybe(r.one(from, LEFT), SELECTOR));
    let vowels = r.any(r.any(r.any(left, ABOVE), BELOW), ANUSVARA);
    let vowels = repeat(dot(r, vowels), |from| {
        let right = r.maybe(r.maybe(r.one(from, RIGHT), MEDIAL_HA), MEDIAL_LA);
        dot(r, r.any(r.any(r.any(right, ASAT), ABOVE), ANUSVARA))
    });
    let tones = repeat(vowels, |from| {
        let tone = r.any(r.one(from, TONE), ANUSVARA);
        r.maybe(r.maybe(tone, DOT_BELOW), ASAT)
    });
    let end = r.maybe(r.any(tones, LAST_TONE), INVISIBLE_JOINER);
    r.one(letters, VIRAMA) | end
}

fn role(c: char) -> Roles {
    match c {
        '\u{1004}' | '\u{101b}' | '\u{105a}' => RA,
        '\u{104e}' => CONSONANT,
        '\u{104a}' | '\u{2015}' | '\u{2022}' | '\u{25fb}'..='\u{25fe}' => PLACEHOLDER,
        '\u{25cc}' => CIRCLE,
        '\u{103a}' => ASAT,
        '\u{1032}' | '\u{1036}' => ANUSVARA,
        '\u{103b}' | '\u{105e}' | '\u{105f}' => MEDIAL_YA,
        '\u{103c}' => MEDIAL_RA,
        '\u{103d}' | '\u{1082}' => MEDIAL_WA,
        '\u{103e}' => MEDIAL_HA,
        '\u{1060}' => MEDIAL_LA,
        '\u{1038}' | '\u{1087}'..='\u{108d}' | '\u{108f}' | '\u{109a}'..='\u{109c}' => LAST_TONE,
        '\u{1063}' | '\u{1064}' | '\u{1069}'..='\u{106d}' | '\u{aa7b}' => TONE,
        '\u{fe00}'..='\u{fe0f}' => SELECTOR,
        _ => match unicode::syllabic(c) {
            Syllabic::Consonant => CONSONANT,
            Syllabic::ConsonantWithStacker => STACKER,
            Syllabic::VowelIndependent => VOWEL,
            Syllabic::InvisibleStacker | Syllabic::Virama => VIRAMA,
            Syllabic::VowelDependent => match unicode::sides(c) {
                side if side & sides::RIGHT != 0 => RIGHT,
                side if side & sides::BOTTOM != 0 => BELOW,
                side if side & sides::TOP != 0 => ABOVE,
                _ => LEFT,
            },
            Syllabic::Nukta | Syllabic::ToneMark => DOT_BELOW,
            Syllabic::Bindu | Syllabic::Visarga | Syllabic::SyllableModifier => LAST_TONE,
            Syllabic::Number | Syllabic::ConsonantPlaceholder => PLACEHOLDER,
            Syllabic::Joiner | Syllabic::NonJoiner => INVISIBLE_JOINER,
            _ => 0,
        },
    }
}

/// Puts the parts of a syllable in order.
fn arrange(buffer: &mut Buffer, range: Range<usize>) {
    let Range { start, end } = range;
    let glyphs = &mut buffer.glyphs[start..end];
    let roles = |glyphs: &[super::Glyph], i: usize| glyphs.get(i).map_or(0, |glyph| glyph.role);
    let has_kinzi =
        roles(glyphs, 0) == RA && roles(glyphs, 1) == ASAT && roles(glyphs, 2) == VIRAMA;
    let limit = if has_kinzi { 3 } else { 0 };
    let letter = (limit..glyphs.len()).find(|i| glyphs[*i].is(LETTERS));
    let base = letter.unwrap_or(if has_kinzi { 0 } else { limit });
    // Where the next sign goes, if it does not have a place of its own.
    let mut place = Place::AfterBase;
    for i in 0..glyphs.len() {
        glyphs[i].place = match glyphs[i].role {
            _ if i < limit => Place::AfterBase,
            _ if i < base => Place::BeforeBase,
            _ if i == base.max(limit) => Place::Base,
            MEDIAL_RA => Place::BeforeBase,
            LEFT => Place::LeftVowel,
            SELECTOR => glyphs[i - 1].place,
            ANUSVARA if place == Place::Below => Place::BeforeBelow,
            role => {
                place = match (place, role) {
                    (Place::AfterBase | Place::Below, BELOW) => Place::Below,
                    (Place::Below, _) => Place::AfterBelow,
                    _ => place,
                };
                place
            }
        };
    }
    for i in start + 1..end {
        let place = buffer.glyphs[i].place;
        let before = buffer.glyphs[start..i].iter().rev();
        let count = before.take_while(|glyph| glyph.place > place).count();
        if count > 0 {
            buffer.move_glyph(i, i - count);
        }
    }
    reverse_left_vowels(&mut buffer.glyphs[start..end], LEFT);
}

pub(super) fn replace(font: &Font, rules: &mut Layout, buffer: &mut Buffer, options: Options) {
    for glyph in &mut buffer.glyphs {
        glyph.role = role(glyph.c);
    }
    divide(&mut buffer.glyphs, &PATTERNS, |_, _| true);
    rules.stage(buffer, &[(SYLLABLE, &[b"locl", b"ccmp"])]);
    insert_circles(font, buffer, CIRCLE, Place::End, 0);
    for range in ranges(&buffer.glyphs) {
        if buffer.glyphs[range.start].syllable.state != State::Other {
            arrange(buffer, range);
        }
    }
    for feature in [b"rphf", b"pref", b"blwf", b"pstf"] {
        rules.stage(buffer, &[(SYLLABLE | JOINER, &[feature])]);
    }
    let presentation: [Features; 2] = [
        (JOINER, &[b"pres", b"abvs", b"blws", b"psts"]),
        (0, &[b"rlig", b"calt", b"rclt"]),
    ];
    let last = options.last_features(Engine::Myanmar);
    rules.stage(buffer, &[&presentation[..], &last].concat());
}

#[cfg(test)]
mod tests {
    use crate::font::sample::{Sample, ligature, rules};

    /// Shapes a text with a font that can turn the letter nga into the mark
    /// "n".
    fn shape(script: &[u8; 4], text: &str) -> String {
        let chars =
            "\u{1000}\u{1004}\u{102c}\u{102f}\u{1031}\u{1036}\u{1039}\u{103a}\u{103c}\u{25cc}n";
        let font = Sample::new(chars);
        let mark = ligature(&font.ids("\u{1004}\u{103a}\u{1039}"), font.id('n'));
        let table = rules(script, &[(b"rphf", &[0])], vec![mark]);
        font.with(b"GSUB", table).shape(text)
    }

    #[test]
    fn parts_of_syllables_are_in_order() {
        let shape = |text: &str| shape(b"mym2", text);
        // The vowel e and the letter ra are on the left.
        assert_eq!(shape("\u{1000}\u{1031}"), "\u{1031}\u{1000}");
        assert_eq!(shape("\u{1000}\u{103c}"), "\u{103c}\u{1000}");
        let shaped = shape("\u{1000}\u{103c}\u{1031}\u{102c}");
        assert_eq!(shaped, "\u{1031}\u{103c}\u{1000}\u{102c}");
        // The nga is a mark on the letter after it.
        let shaped = shape("\u{1004}\u{103a}\u{1039}\u{1000}\u{1031}");
        assert_eq!(shaped, "\u{1031}\u{1000}n");
        // The dot above comes before a vowel below.
        let shaped = shape("\u{1000}\u{102f}\u{1036}");
        assert_eq!(shaped, "\u{1000}\u{1036}\u{102f}");
        assert_eq!(shape("\u{1031}"), "\u{1031}\u{25cc}");
    }

    #[test]
    fn old_fonts_have_other_rules() {
        // Their authors put everything in order themselves.
        let text = "\u{1000}\u{1031}";
        assert_eq!(shape(b"mymr", text), text);
        assert_eq!(shape(b"latn", text), text);
    }
}
