//! Scripts whose letters form syllables: what a syllable can consist of, and
//! where its parts go.

use std::ops::Range;

use super::table::Buffer;
use super::{Font, Glyph, Kind};

/// What a character does in a syllable, as a single bit. Sets of several are
/// used to compare it with.
pub(super) type Roles = u64;

/// Gives each role a bit.
macro_rules! roles {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        #[expect(non_camel_case_types, clippy::upper_case_acronyms)]
        enum Index { $($name),* }
        $($(#[$doc])* const $name: super::syllables::Roles = 1 << Index::$name as u32;)*
    };
}
pub(super) use roles;

/// The places in a syllable, in the order in which rules expect them. The base
/// is its main letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Place {
    Start,
    /// For a letter ra at the start that turns into a mark.
    Reph,
    LeftVowel,
    BeforeBase,
    Base,
    AfterBase,
    BeforeBelow,
    /// For letters that are written below the base.
    Below,
    AfterBelow,
    BeforePost,
    /// For letters that are written after it.
    Post,
    AfterPost,
    Signs,
    End,
}

/// The syllable that a glyph is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Syllable {
    number: u32,
    pub(super) state: State,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum State {
    /// It is not a syllable.
    #[default]
    Other,
    /// It is one in which nothing has to move.
    Fixed,
    Whole,
    /// It has no main letter.
    Broken,
}

/// The longest syllable. Longer ones are split.
const MAX_LENGTH: usize = 127;

/// Places between characters, as one bit for each. The first one is before
/// the first character.
pub(super) type Places = u128;

/// Compares the characters from some place on with patterns. All functions
/// take the places where a part of the pattern can start, and return those
/// where it can end.
pub(super) struct Reader<'a> {
    roles: &'a [Roles],
}

impl Reader<'_> {
    /// One character.
    pub(super) fn one(&self, mut from: Places, roles: Roles) -> Places {
        let mut to = 0;
        while from != 0 {
            let i = from.trailing_zeros();
            from &= from - 1;
            if self
                .roles
                .get(i as usize)
                .is_some_and(|role| role & roles != 0)
            {
                to |= 2 << i;
            }
        }
        to
    }

    /// One character or none.
    pub(super) fn maybe(&self, from: Places, roles: Roles) -> Places {
        from | self.one(from, roles)
    }

    /// Any number of characters.
    pub(super) fn any(&self, from: Places, roles: Roles) -> Places {
        repeat(from, |from| self.one(from, roles))
    }
}

/// A part of a pattern, any number of times.
pub(super) fn repeat(from: Places, part: impl Fn(Places) -> Places) -> Places {
    let mut all = from;
    let mut new = from;
    while new != 0 {
        new = part(new) & !all;
        all |= new;
    }
    all
}

/// What syllables look like.
pub(super) type Pattern = (State, fn(&Reader, Places) -> Places);

/// Divides text into syllables. The pattern that fits the most characters
/// counts, and the first one of those. Some characters can be left out.
pub(super) fn divide(
    glyphs: &mut [Glyph],
    patterns: &[Pattern],
    is_seen: impl Fn(&[Glyph], usize) -> bool,
) {
    let seen: Vec<usize> = (0..glyphs.len()).filter(|i| is_seen(glyphs, *i)).collect();
    let roles: Vec<Roles> = seen.iter().map(|i| glyphs[*i].role).collect();
    let mut start = 0;
    let mut number = 0;
    while start < roles.len() {
        let end = roles.len().min(start + MAX_LENGTH);
        let reader = Reader {
            roles: &roles[start..end],
        };
        let (mut length, mut state) = (0, State::Other);
        for (pattern_state, pattern) in patterns {
            let last = pattern(&reader, 1).checked_ilog2().unwrap_or(0) as usize;
            if last > length {
                (length, state) = (last, *pattern_state);
            }
        }
        number += 1;
        let next = start + length.max(1);
        let end = seen.get(next).copied().unwrap_or(glyphs.len());
        for glyph in &mut glyphs[seen[start]..end] {
            glyph.syllable = Syllable { number, state };
        }
        start = next;
    }
}

/// The glyphs of each syllable.
pub(super) fn ranges(glyphs: &[Glyph]) -> Vec<Range<usize>> {
    let mut start = 0;
    let syllables = glyphs.chunk_by(|a, b| a.syllable == b.syllable);
    let range = |glyphs: &[Glyph]| {
        let range = start..start + glyphs.len();
        start = range.end;
        range
    };
    syllables.map(range).collect()
}

/// Puts a dotted circle into syllables without a main letter. Some roles stay
/// in front of it.
pub(super) fn insert_circles(
    font: &Font,
    buffer: &mut Buffer,
    role: Roles,
    place: Place,
    stay: Roles,
) {
    let Some(id) = font.glyph('\u{25cc}') else {
        return;
    };
    for range in ranges(&buffer.glyphs).into_iter().rev() {
        let glyphs = &buffer.glyphs[range.clone()];
        let first = &glyphs[0];
        if first.syllable.state != State::Broken {
            continue;
        }
        let count = glyphs.iter().take_while(|glyph| glyph.role & stay != 0);
        let circle = Glyph {
            id,
            features: first.features,
            kind: Kind::Other,
            syllable: first.syllable,
            role,
            place,
            ..Glyph::new('\u{25cc}', first.cluster)
        };
        let i = range.start + count.count();
        buffer.glyphs.insert(i, circle);
    }
}

/// Brings several vowels on the left into the order in which they are drawn: the
/// last one is the first. Signs on them stay behind them.
pub(super) fn reverse_left_vowels(glyphs: &mut [Glyph], vowels: Roles) {
    let is_left = |glyph: &Glyph| glyph.place == Place::LeftVowel;
    let start = glyphs.partition_point(|glyph| glyph.place < Place::LeftVowel);
    let count = glyphs[start..]
        .iter()
        .take_while(|glyph| is_left(glyph))
        .count();
    let glyphs = &mut glyphs[start..start + count];
    glyphs.reverse();
    for vowel in glyphs.split_inclusive_mut(|glyph| glyph.role & vowels != 0) {
        vowel.reverse();
    }
}

impl Glyph {
    /// Whether it has one of the roles. A ligature has none.
    pub(super) fn is(&self, roles: Roles) -> bool {
        !self.is_ligated && self.role & roles != 0
    }

    /// Whether rules made one glyph of several, and did not split it again.
    pub(super) fn is_joined(&self) -> bool {
        self.is_ligated && !self.is_multiplied
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LETTER: Roles = 1;
    const SIGN: Roles = 2;

    /// Glyphs whose letters stand for their roles.
    fn glyphs(text: &str) -> Vec<Glyph> {
        let glyph = |(i, c)| Glyph {
            role: match c {
                'a' => LETTER,
                'b' => SIGN,
                _ => 0,
            },
            ..Glyph::new(c, i)
        };
        text.chars().enumerate().map(glyph).collect()
    }

    /// Letters with any number of signs, or only signs.
    const PATTERNS: [Pattern; 2] = [
        (State::Whole, |r, from| r.any(r.one(from, LETTER), SIGN)),
        (State::Broken, |r, from| r.any(from, SIGN)),
    ];

    #[test]
    fn patterns() {
        let roles = [LETTER, SIGN, SIGN, LETTER];
        let reader = Reader { roles: &roles };
        assert_eq!(reader.one(1, LETTER), 0b10);
        assert_eq!(reader.one(0b1111, SIGN), 0b1100);
        assert_eq!(reader.maybe(1, SIGN), 1);
        assert_eq!(reader.any(0b10, SIGN), 0b1110);
        let pairs = repeat(1, |from| reader.one(reader.one(from, LETTER), SIGN));
        assert_eq!(pairs, 0b101);
    }

    #[test]
    fn text_is_divided() {
        let mut text = glyphs("abbacbba");
        divide(&mut text, &PATTERNS, |_, _| true);
        let states = [
            (0..3, State::Whole),
            (3..4, State::Whole),
            (4..5, State::Other),
            (5..7, State::Broken),
            (7..8, State::Whole),
        ];
        let state = |range: Range<usize>| (range.clone(), text[range.start].syllable.state);
        let found: Vec<_> = ranges(&text).into_iter().map(state).collect();
        assert_eq!(found, states);
        // What is not seen belongs to what is in front of it.
        let mut text = glyphs("acba");
        divide(&mut text, &PATTERNS, |glyphs, i| glyphs[i].c != 'c');
        assert_eq!(ranges(&text), [0..3, 3..4]);
        // Very long syllables are split.
        let mut text = glyphs(&format!("a{}", "b".repeat(200)));
        divide(&mut text, &PATTERNS, |_, _| true);
        assert_eq!(ranges(&text), [0..127, 127..201]);
    }

    #[test]
    fn vowels_on_the_left_are_drawn_backwards() {
        let mut text = glyphs("cdefg");
        let places = [
            Place::Start,
            Place::LeftVowel,
            Place::LeftVowel,
            Place::LeftVowel,
        ];
        for (glyph, place) in text.iter_mut().zip(places) {
            glyph.place = place;
        }
        // The second vowel has a sign.
        (text[1].role, text[2].role) = (LETTER, LETTER);
        reverse_left_vowels(&mut text, LETTER);
        let chars: String = text.iter().map(|glyph| glyph.c).collect();
        assert_eq!(chars, "cefdg");
    }
}
