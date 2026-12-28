//! What has to be known about characters to put them next to each other.

mod bidi;
mod tables;

pub(crate) use bidi::{levels, order};

/// The part a character plays in text with mixed directions, with the names
/// from the Unicode Bidirectional Algorithm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::upper_case_acronyms)]
pub(crate) enum BidiClass {
    /// Left to right.
    L,
    /// Right to left.
    R,
    /// Arabic letter.
    AL,
    /// European number, its separator and its terminator.
    EN,
    ES,
    ET,
    /// Arabic number.
    AN,
    /// Common separator of numbers.
    CS,
    /// Mark that belongs to the character before it.
    NSM,
    /// Invisible.
    BN,
    /// Separators of paragraphs and segments.
    B,
    S,
    /// Space.
    WS,
    /// Everything else.
    ON,
    // Characters that control the order.
    LRE,
    LRO,
    RLE,
    RLO,
    PDF,
    LRI,
    RLI,
    FSI,
    PDI,
}

/// How a character connects to its neighbours in scripts such as Arabic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Joining {
    None,
    /// Only to the letter before it, which is on its right.
    Right,
    /// Only to the letter after it.
    Left,
    Dual,
    /// Makes others connect without changing itself.
    Causing,
    /// Skipped when looking for neighbours.
    Transparent,
}

/// Whether a character is a mark on the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    No,
    /// It is above, below or inside of its letter.
    NonSpacing,
    /// It is around the letter.
    Enclosing,
    /// It has a place of its own.
    Spacing,
}

/// What a character does in a syllable, with the names from Unicode
/// (`Indic_Syllabic_Category`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Syllabic {
    Other,
    Avagraha,
    Bindu,
    BrahmiJoiningNumber,
    CantillationMark,
    Consonant,
    ConsonantDead,
    ConsonantFinal,
    ConsonantHeadLetter,
    ConsonantInitialPostfixed,
    ConsonantKiller,
    ConsonantMedial,
    ConsonantPlaceholder,
    ConsonantPrecedingRepha,
    ConsonantPrefixed,
    ConsonantSubjoined,
    ConsonantSucceedingRepha,
    ConsonantWithStacker,
    GeminationMark,
    InvisibleStacker,
    Joiner,
    ModifyingLetter,
    NonJoiner,
    Nukta,
    Number,
    NumberJoiner,
    PureKiller,
    RegisterShifter,
    SyllableModifier,
    ToneLetter,
    ToneMark,
    Virama,
    Visarga,
    Vowel,
    VowelDependent,
    VowelIndependent,
}

/// The sides of a letter on which a mark is, as bits.
pub(crate) mod sides {
    pub(crate) const LEFT: u8 = 1;
    pub(crate) const TOP: u8 = 2;
    pub(crate) const BOTTOM: u8 = 4;
    pub(crate) const RIGHT: u8 = 8;
    /// Across the letter.
    pub(crate) const OVERSTRUCK: u8 = 16;
}

/// The value for a character in a table of ranges.
fn in_ranges<T: Copy>(table: &[(u32, T)], c: char) -> T {
    let c = u32::from(c);
    // All tables start with character zero. For many of them, common letters
    // are in the first range.
    if table[1].0 > c {
        return table[0].1;
    }
    let i = table.partition_point(|(start, _)| *start <= c);
    table[i - 1].1
}

pub(crate) fn bidi_class(c: char) -> BidiClass {
    in_ranges(&tables::BIDI_CLASSES, c)
}

pub(crate) fn joining(c: char) -> Joining {
    in_ranges(&tables::JOINING, c)
}

/// The script as its four letter code. Characters that many scripts use are
/// `zyyy`, and marks that take the script of their letter `zinh`.
pub(crate) fn script(c: char) -> [u8; 4] {
    in_ranges(&tables::SCRIPTS, c)
}

/// Whether a script is written from right to left. There is no answer for some
/// old ones that were written in both directions.
pub(crate) fn is_right_to_left(script: [u8; 4]) -> Option<bool> {
    let is_letter = |c: char| matches!(bidi_class(c), BidiClass::R | BidiClass::AL);
    match &script {
        // Most text, and characters that many scripts use.
        b"latn" | b"zyyy" | b"zinh" => Some(false),
        b"hung" | b"ital" | b"runr" | b"tfng" => None,
        _ => {
            let mut ranges = tables::SCRIPTS.iter().filter(|(_, other)| *other == script);
            Some(ranges.any(|(start, _)| char::from_u32(*start).is_some_and(is_letter)))
        }
    }
}

pub(crate) fn mark(c: char) -> Mark {
    in_ranges(&tables::MARKS, c)
}

pub(crate) fn is_mark(c: char) -> bool {
    mark(c) != Mark::No
}

pub(crate) fn syllabic(c: char) -> Syllabic {
    in_ranges(&tables::SYLLABIC, c)
}

/// The [`sides()`] of its letter on which a mark is.
pub(crate) fn sides(c: char) -> u8 {
    in_ranges(&tables::SIDES, c)
}

/// Whether a character is a picture, such as an emoji.
pub(crate) fn is_picture(c: char) -> bool {
    in_ranges(&tables::PICTURES, c)
}

/// Where a mark belongs among others on the same letter: lower numbers come
/// first. Characters that are not moved have zero.
///
/// For Hebrew and Arabic these are not the numbers of Unicode, because fonts
/// expect another order: the dots that are part of a letter come first.
pub(crate) fn mark_order(c: char) -> u8 {
    match c {
        // The sign that stacks letters in Tai Tham comes after the tones, and
        // the lotus of Tibetan after the vowels.
        '\u{1a60}' | '\u{fc6}' => return 254,
        // This one is part of a letter of Tibetan.
        '\u{f39}' => return 127,
        _ => {}
    }
    match in_ranges(&tables::MARK_ORDER, c) {
        // Hebrew: the dots of shin and sin, dagesh, rafe, holam, then the
        // other vowels.
        24 => 10,
        25 => 11,
        21 => 12,
        23 => 13,
        19 => 14,
        class @ 11..=13 => class + 4,
        class @ 15..=18 => class + 3,
        10 => 22,
        14 => 23,
        20 => 24,
        22 => 25,
        // Arabic: shadda, then the vowels.
        33 => 27,
        class @ 27..=32 => class + 1,
        // Telugu: the marks for length belong to the vowel before them.
        84 => 4,
        91 => 5,
        // Thai: vowels below the letter, then the sign for no vowel.
        103 => 3,
        // Tibetan.
        130 => 132,
        132 => 131,
        class => class,
    }
}

/// The character that looks like the mirror image, for brackets and such.
pub(crate) fn mirrored(c: char) -> Option<char> {
    let table = &tables::MIRRORED;
    let i = table.binary_search_by_key(&c, |(c, _)| *c).ok()?;
    Some(table[i].1)
}

/// The single character that means the same as a letter with a mark.
pub(crate) fn composed(letter: char, mark: char) -> Option<char> {
    let table = &tables::COMPOSED;
    let i = table.binary_search_by_key(&(letter, mark), |(a, b, _)| (*a, *b));
    Some(table[i.ok()?].2)
}

/// The letter and the mark that mean the same as a single character.
pub(crate) fn decomposed(c: char) -> Option<(char, char)> {
    let mut table = tables::COMPOSED.iter().chain(&tables::SPLIT);
    let (letter, mark, _) = table.find(|(.., whole)| *whole == c)?;
    Some((*letter, *mark))
}

/// The better one of two characters that mean the same.
pub(crate) fn same(c: char) -> Option<char> {
    let table = &tables::SAME;
    let i = table.binary_search_by_key(&c, |(c, _)| *c).ok()?;
    Some(table[i].1)
}

/// The same as [`composed`] for pairs that are normally kept apart.
pub(crate) fn presentation_form(letter: char, mark: char) -> Option<char> {
    let mut table = tables::SPLIT.iter();
    let (.., whole) = table.find(|(a, b, _)| (*a, *b) == (letter, mark))?;
    Some(*whole)
}

/// The character for one shape of an Arabic letter: alone, at the end, at the
/// start and in the middle of a word.
pub(crate) fn arabic_shape(letter: char, shape: usize) -> Option<char> {
    let table = &tables::ARABIC_SHAPES;
    let i = table.binary_search_by_key(&letter, |(c, _)| *c).ok()?;
    table[i].1.get(shape).copied().filter(|c| *c != '\0')
}

/// The character for two such shapes together.
pub(crate) fn arabic_ligature(first: char, second: char) -> Option<char> {
    let table = &tables::ARABIC_LIGATURES;
    let i = table.binary_search_by_key(&(first, second), |(a, b, _)| (*a, *b));
    Some(table[i.ok()?].2)
}

/// Whether nothing should ever be seen of the character.
pub(crate) fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{fff0}'..='\u{fff8}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_in_order() {
        assert!(tables::BIDI_CLASSES.is_sorted_by_key(|v| v.0));
        assert!(tables::JOINING.is_sorted_by_key(|v| v.0));
        assert!(tables::SCRIPTS.is_sorted_by_key(|v| v.0));
        assert!(tables::MARK_ORDER.is_sorted_by_key(|v| v.0));
        assert!(tables::MIRRORED.is_sorted_by_key(|v| v.0));
        assert!(tables::COMPOSED.is_sorted_by_key(|v| (v.0, v.1)));
        assert!(tables::MARKS.is_sorted_by_key(|v| v.0));
        assert!(tables::SYLLABIC.is_sorted_by_key(|v| v.0));
        assert!(tables::SIDES.is_sorted_by_key(|v| v.0));
        assert!(tables::PICTURES.is_sorted_by_key(|v| v.0));
        assert!(tables::SAME.is_sorted_by_key(|v| v.0));
        assert!(tables::ARABIC_SHAPES.is_sorted_by_key(|v| v.0));
        assert!(tables::ARABIC_LIGATURES.is_sorted_by_key(|v| (v.0, v.1)));
    }

    #[test]
    fn properties() {
        assert_eq!(bidi_class('a'), BidiClass::L);
        assert_eq!(bidi_class('\u{5d0}'), BidiClass::R);
        assert_eq!(bidi_class('\u{628}'), BidiClass::AL);
        assert_eq!(joining('\u{628}'), Joining::Dual);
        assert_eq!(joining('\u{627}'), Joining::Right);
        assert_eq!(script('z'), *b"latn");
        assert_eq!(script(' '), *b"zyyy");
        assert_eq!(script('\u{10ffff}'), *b"zzzz");
        assert_eq!(is_right_to_left(*b"arab"), Some(true));
        assert_eq!(is_right_to_left(*b"cyrl"), Some(false));
        assert_eq!(is_right_to_left(*b"zyyy"), Some(false));
        assert_eq!(is_right_to_left(*b"runr"), None);
        assert_eq!(mirrored('('), Some(')'));
        assert_eq!(mirrored('a'), None);
        assert_eq!(composed('e', '\u{301}'), Some('é'));
        assert_eq!(composed('e', 'e'), None);
        assert_eq!(decomposed('é'), Some(('e', '\u{301}')));
        assert_eq!(decomposed('e'), None);
        assert!(is_mark('\u{301}') && !is_mark('e'));
        // The letter ka of Devanagari, and two vowels on it.
        assert_eq!(mark('\u{915}'), Mark::No);
        assert_eq!(mark('\u{93f}'), Mark::Spacing);
        assert_eq!(mark('\u{947}'), Mark::NonSpacing);
        assert_eq!(mark('\u{20dd}'), Mark::Enclosing);
        assert_eq!(syllabic('\u{915}'), Syllabic::Consonant);
        assert_eq!(syllabic('\u{93f}'), Syllabic::VowelDependent);
        assert_eq!(syllabic('a'), Syllabic::Other);
        assert_eq!(sides('\u{93f}'), sides::LEFT);
        assert_eq!(sides('\u{947}'), sides::TOP);
        // A vowel of Tamil on both sides of its letter.
        assert_eq!(sides('\u{bca}'), sides::LEFT | sides::RIGHT);
        assert!(is_picture('\u{1f600}') && !is_picture('a'));
        // The sign for ohm, which is just an omega, and a Chinese character.
        assert_eq!(same('\u{2126}'), Some('\u{3a9}'));
        assert_eq!(same('\u{f900}'), Some('\u{8c48}'));
        assert_eq!(same('\u{3a9}'), None);
        // A letter that Unicode wants to be written as two characters.
        assert_eq!(decomposed('\u{958}'), Some(('\u{915}', '\u{93c}')));
        assert_eq!(composed('\u{915}', '\u{93c}'), None);
        assert_eq!(presentation_form('\u{915}', '\u{93c}'), Some('\u{958}'));
        // Alef does not connect to the next letter. Lam and alef become one.
        assert_eq!(arabic_shape('\u{627}', 1), Some('\u{fe8e}'));
        assert_eq!(arabic_shape('\u{627}', 2), None);
        assert_eq!(arabic_shape('\u{644}', 2), Some('\u{fedf}'));
        assert_eq!(arabic_ligature('\u{fedf}', '\u{fe8e}'), Some('\u{fefb}'));
    }
}
