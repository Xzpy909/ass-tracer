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

/// The value for a character in a table of ranges.
fn in_ranges<T: Copy>(table: &[(u32, T)], c: char) -> T {
    let i = table.partition_point(|(start, _)| *start <= u32::from(c));
    // All tables start with character zero.
    table[i.saturating_sub(1)].1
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

/// Whether the character is a mark on the one before it.
pub(crate) fn is_mark(c: char) -> bool {
    bidi_class(c) == BidiClass::NSM
}

/// Where a mark belongs among others on the same letter: lower numbers come
/// first. Characters that are not moved have zero.
///
/// For Hebrew and Arabic these are not the numbers of Unicode, because fonts
/// expect another order: the dots that are part of a letter come first.
pub(crate) fn mark_order(c: char) -> u8 {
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
    let table = tables::COMPOSED.iter();
    let mut found = table.filter(|(.., whole)| *whole == c);
    found.next().map(|(letter, mark, _)| (*letter, *mark))
}

/// Whether nothing should ever be seen of the character.
pub(crate) fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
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
        assert_eq!(mirrored('('), Some(')'));
        assert_eq!(mirrored('a'), None);
        assert_eq!(composed('e', '\u{301}'), Some('é'));
        assert_eq!(composed('e', 'e'), None);
        assert_eq!(decomposed('é'), Some(('e', '\u{301}')));
        assert_eq!(decomposed('e'), None);
        assert!(is_mark('\u{301}') && !is_mark('e'));
    }
}
