//! What happens to characters before they turn into glyphs: some belong
//! together, and some mean the same as others.

use super::table::bit;
use super::{Engine, Font, Glyph, Hidden, arabic};
use crate::unicode;

/// The most marks on one letter that are put in order.
const MAX_MARKS: usize = 32;

/// Glyphs that do not have their numbers yet. The cluster is the index of the
/// first character of those that belong together.
pub(super) fn letters(text: &[char]) -> Vec<Glyph> {
    let mut glyphs: Vec<Glyph> = Vec::with_capacity(text.len());
    let mut start = 0;
    let mut last = None;
    // Whether the last character is the first half of a flag.
    let mut is_half = false;
    for (i, c) in text.iter().copied().enumerate() {
        let is_flag = matches!(c, '\u{1f1e6}'..='\u{1f1ff}');
        let continues = unicode::is_mark(c)
            || (is_flag && is_half)
            || (last == Some('\u{200d}') && unicode::is_picture(c))
            // Joiner, marks for sounds in narrow Katakana, colours of skin,
            // and flags of regions.
            || matches!(
                c,
                '\u{200d}'
                    | '\u{ff9e}'
                    | '\u{ff9f}'
                    | '\u{1f3fb}'..='\u{1f3ff}'
                    | '\u{e0020}'..='\u{e007f}'
            );
        is_half = is_flag && !continues;
        if !continues {
            start = i;
        }
        last = Some(c);
        glyphs.push(Glyph::new(c, start));
    }
    glyphs
}

/// Turns the order of the letters around, but not that of the marks on them.
pub(super) fn reverse(glyphs: &mut [Glyph]) {
    glyphs.reverse();
    for letter in glyphs.chunk_by_mut(|a, b| a.cluster == b.cluster) {
        letter.reverse();
    }
}

/// Marks the digits around fraction slashes for the features that turn them
/// into small ones.
pub(super) fn mark_fractions(glyphs: &mut [Glyph], right_to_left: bool) {
    let is_digit = |glyph: &Glyph| matches!(glyph.c, '0'..='9' | '\u{660}'..='\u{669}' | '\u{6f0}'..='\u{6f9}');
    let mut features = [b"numr", b"dnom"].map(|tag| bit(tag) | bit(b"frac"));
    if right_to_left {
        features.reverse();
    }
    for i in 0..glyphs.len() {
        if glyphs[i].c != '\u{2044}' {
            continue;
        }
        let (before, after) = glyphs.split_at_mut(i);
        let Some((slash, after)) = after.split_first_mut() else {
            continue;
        };
        if before.last().is_some_and(is_digit) && after.first().is_some_and(is_digit) {
            slash.features |= bit(b"frac");
            for glyph in before.iter_mut().rev().take_while(|glyph| is_digit(glyph)) {
                glyph.features |= features[0];
            }
            for glyph in after.iter_mut().take_while(|glyph| is_digit(glyph)) {
                glyph.features |= features[1];
            }
        }
    }
}

/// Puts a dotted circle between vowels that would look like another one.
pub(super) fn separate_vowels(glyphs: &mut Vec<Glyph>) {
    let is_separate = |i: usize| {
        if i == 0 {
            return false;
        }
        // The letter ra without its vowel and the vowel i look like another i.
        let is_after_ra = i > 1 && glyphs[i - 2].c == '\u{930}' && glyphs[i - 1].c == '\u{94d}';
        (is_after_ra && glyphs[i].c == '\u{907}') || looks_like_other(glyphs[i - 1].c, glyphs[i].c)
    };
    let places: Vec<usize> = (0..glyphs.len()).filter(|i| is_separate(*i)).collect();
    if places.is_empty() {
        return;
    }
    let mut places = places.into_iter().peekable();
    let old = std::mem::take(glyphs);
    for (i, glyph) in old.into_iter().enumerate() {
        if places.next_if_eq(&i).is_some() {
            glyphs.push(Glyph::new('\u{25cc}', glyph.cluster));
        }
        glyphs.push(glyph);
    }
}

/// Whether two characters together look like a vowel that has a character of
/// its own. The scripts are in the order of their characters.
fn looks_like_other(vowel: char, sign: char) -> bool {
    match vowel {
        // Devanagari
        '\u{905}' => matches!(
            sign,
            '\u{93a}' | '\u{93b}' | '\u{93e}' | '\u{945}' | '\u{946}' | '\u{949}'
                ..='\u{94c}' | '\u{94f}' | '\u{956}' | '\u{957}'
        ),
        '\u{906}' => matches!(sign, '\u{93a}' | '\u{945}'..='\u{948}'),
        '\u{909}' => sign == '\u{941}',
        '\u{90f}' => matches!(sign, '\u{945}'..='\u{947}'),
        // Bengali
        '\u{985}' => sign == '\u{9be}',
        '\u{98b}' => sign == '\u{9c3}',
        '\u{98c}' => sign == '\u{9e2}',
        // Gurmukhi
        '\u{a05}' => matches!(sign, '\u{a3e}' | '\u{a48}' | '\u{a4c}'),
        '\u{a72}' => matches!(sign, '\u{a3f}' | '\u{a40}' | '\u{a47}'),
        '\u{a73}' => matches!(sign, '\u{a41}' | '\u{a42}' | '\u{a4b}'),
        // Gujarati
        '\u{a85}' => matches!(
            sign,
            '\u{abe}' | '\u{ac5}' | '\u{ac7}'..='\u{ac9}' | '\u{acb}' | '\u{acc}'
        ),
        '\u{ac5}' => sign == '\u{abe}',
        // Oriya
        '\u{b05}' => sign == '\u{b3e}',
        '\u{b0f}' | '\u{b13}' => sign == '\u{b57}',
        // Tamil
        '\u{b85}' => sign == '\u{bc2}',
        // Telugu
        '\u{c12}' => matches!(sign, '\u{c4c}' | '\u{c55}'),
        '\u{c3f}' | '\u{c46}' | '\u{c4a}' => sign == '\u{c55}',
        // Kannada
        '\u{c89}' | '\u{c8b}' => sign == '\u{cbe}',
        '\u{c92}' => sign == '\u{ccc}',
        // Malayalam
        '\u{d07}' | '\u{d09}' => sign == '\u{d57}',
        '\u{d0e}' => sign == '\u{d46}',
        '\u{d12}' => matches!(sign, '\u{d3e}' | '\u{d57}'),
        // Sinhala
        '\u{d85}' => matches!(sign, '\u{dcf}'..='\u{dd1}'),
        '\u{d8b}' | '\u{d8f}' | '\u{d94}' => sign == '\u{ddf}',
        '\u{d8d}' => sign == '\u{dd8}',
        '\u{d91}' => matches!(
            sign,
            '\u{dca}' | '\u{dd9}' | '\u{dda}' | '\u{ddc}'..='\u{dde}'
        ),
        // Brahmi
        '\u{11005}' => sign == '\u{11038}',
        '\u{1100b}' => sign == '\u{1103e}',
        '\u{1100f}' => sign == '\u{11042}',
        // Khojki
        '\u{11200}' => matches!(sign, '\u{1122c}' | '\u{11231}' | '\u{11233}'),
        '\u{11206}' => sign == '\u{1122c}',
        '\u{1122c}' => matches!(sign, '\u{11230}' | '\u{11231}'),
        '\u{11240}' => sign == '\u{1122e}',
        // Khudawadi
        '\u{112b0}' => matches!(sign, '\u{112e0}' | '\u{112e5}'..='\u{112e8}'),
        // Tirhuta
        '\u{11481}' => sign == '\u{114b0}',
        '\u{1148b}' | '\u{1148d}' => sign == '\u{114ba}',
        '\u{114aa}' => matches!(sign, '\u{114b5}' | '\u{114b6}'),
        // Modi
        '\u{11600}' | '\u{11601}' => matches!(sign, '\u{11639}' | '\u{1163a}'),
        // Takri
        '\u{11680}' => matches!(sign, '\u{116ad}' | '\u{116b4}' | '\u{116b5}'),
        '\u{11686}' => sign == '\u{116b2}',
        _ => false,
    }
}

impl Font {
    /// Brings the marks of letters into the order that fonts expect, and uses
    /// the characters that the font has for letters with marks.
    pub(super) fn normalize(
        &self,
        glyphs: Vec<Glyph>,
        engine: Engine,
        places_marks: bool,
    ) -> Vec<Glyph> {
        let has_marks = glyphs.iter().skip(1).any(|glyph| unicode::is_mark(glyph.c));
        let mut glyphs = self.take_apart(glyphs, engine);
        if !has_marks {
            return glyphs;
        }
        for marks in glyphs.chunk_by_mut(|a, b| a.order != 0 && b.order != 0) {
            if marks.len() > MAX_MARKS {
                continue;
            }
            marks.sort_by_key(|glyph| glyph.order);
            match engine {
                Engine::Arabic => arabic::order_marks(marks),
                Engine::Hebrew => order_hebrew(marks),
                _ => {}
            }
        }
        // The grapheme joiner separates marks that would change places. If
        // there are none, nothing should notice it.
        for i in 1..glyphs.len().saturating_sub(1) {
            let (before, after) = (glyphs[i - 1].order, glyphs[i + 1].order);
            if glyphs[i].c == '\u{34f}' && (after == 0 || before <= after) {
                glyphs[i].hidden = Hidden::Yes;
            }
        }
        if engine == Engine::Hangul {
            return glyphs;
        }
        let composed = |a: char, b: char| {
            let whole = engine.composed(a, b).or_else(|| match (a, b) {
                _ if engine != Engine::Hebrew || places_marks => None,
                // The letter shin with its dot, and one more in the middle.
                ('\u{fb2a}', '\u{5bc}') => Some('\u{fb2c}'),
                ('\u{fb2b}', '\u{5bc}') => Some('\u{fb2d}'),
                _ => unicode::presentation_form(a, b),
            });
            whole.filter(|c| self.glyph(*c).is_some())
        };
        let mut whole: Vec<Glyph> = Vec::with_capacity(glyphs.len());
        let mut letter = 0;
        for glyph in glyphs {
            // A mark cannot go past another one of its kind.
            let is_free = letter + 1 == whole.len()
                || whole.last().is_some_and(|last| last.order < glyph.order);
            if is_free
                && unicode::is_mark(glyph.c)
                && let Some(letter) = whole.get_mut(letter)
                && let Some(c) = composed(letter.c, glyph.c)
            {
                letter.become_character(c);
                continue;
            }
            if glyph.order == 0 {
                letter = whole.len();
            }
            whole.push(glyph);
        }
        whole
    }

    /// Splits characters into letters and marks: all that have marks, and
    /// those that the font does not have.
    fn take_apart(&self, glyphs: Vec<Glyph>, engine: Engine) -> Vec<Glyph> {
        let is_eager = matches!(
            engine,
            Engine::Indic | Engine::Khmer | Engine::Myanmar | Engine::Universal
        );
        let is_selector =
            |c: char| matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}');
        let mut parts = Vec::with_capacity(glyphs.len());
        for letter in glyphs.chunk_by(|_, next| unicode::is_mark(next.c)) {
            let has_variant = letter.iter().any(|glyph| is_selector(glyph.c));
            let stays = engine == Engine::Hangul || has_variant;
            let is_lazy = letter.len() == 1 && !is_eager;
            let mut next = letter.iter();
            while let Some(glyph) = next.next() {
                let selector = next.as_slice().first().filter(|next| is_selector(next.c));
                if let Some(id) = selector.and_then(|next| self.variant(glyph.c, next.c)) {
                    parts.push(Glyph {
                        id,
                        ..glyph.clone()
                    });
                    next.next();
                    continue;
                }
                let start = parts.len();
                if !stays && !(is_lazy && self.glyph(glyph.c).is_some()) {
                    self.split(glyph, engine, is_lazy, &mut parts);
                }
                if start == parts.len() {
                    parts.push(glyph.clone());
                }
            }
        }
        parts
    }

    /// Splits a character if the font has all the parts. As few as possible
    /// can be enough.
    fn split(&self, glyph: &Glyph, engine: Engine, is_lazy: bool, parts: &mut Vec<Glyph>) {
        let (letter, mark) = match engine.decomposed(glyph.c) {
            Some((letter, mark)) => (letter, Some(mark)),
            None => match unicode::same(glyph.c) {
                Some(c) => (c, None),
                None => return,
            },
        };
        if mark.is_some_and(|mark| self.glyph(mark).is_none()) {
            return;
        }
        let part = |c: char| {
            let mut part = glyph.clone();
            part.become_character(c);
            part
        };
        let start = parts.len();
        let has_letter = self.glyph(letter).is_some();
        if !(is_lazy && has_letter) {
            self.split(&part(letter), engine, is_lazy, parts);
        }
        if parts.len() == start {
            if !has_letter {
                return;
            }
            parts.push(part(letter));
        }
        parts.extend(mark.map(part));
    }
}

/// Fonts expect what is below the letter before some of the vowels.
fn order_hebrew(marks: &mut [Glyph]) {
    // The numbers are those of `mark_order`.
    let fits =
        |a: u8, b: u8, c: u8| matches!(a, 20 | 21) && matches!(b, 22 | 23) && matches!(c, 25 | 220);
    let found = marks
        .windows(3)
        .position(|marks| fits(marks[0].order, marks[1].order, marks[2].order));
    if let Some(i) = found {
        marks.swap(i + 1, i + 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::sample::{Sample, coverage, far, rules, table, words};

    fn clusters(text: &str) -> Vec<usize> {
        let chars: Vec<char> = text.chars().collect();
        letters(&chars).iter().map(|glyph| glyph.cluster).collect()
    }

    #[test]
    fn what_belongs_together() {
        assert_eq!(clusters("ae\u{301}\u{323}b"), [0, 1, 1, 1, 4]);
        // Two flags, a picture with a colour, and two that are joined.
        assert_eq!(
            clusters("\u{1f1ed}\u{1f1fa}\u{1f1e9}\u{1f1ea}"),
            [0, 0, 2, 2]
        );
        assert_eq!(clusters("\u{1f44b}\u{1f3fd}a"), [0, 0, 2]);
        assert_eq!(
            clusters("\u{1f469}\u{200d}\u{1f680}\u{1f680}"),
            [0, 0, 0, 3]
        );
        assert_eq!(clusters("a\u{200d}b"), [0, 0, 2]);
    }

    #[test]
    fn marks_stay_behind_their_letters() {
        let mut glyphs = letters(&['a', '\u{301}', '\u{323}', 'b']);
        reverse(&mut glyphs);
        let chars: String = glyphs.iter().map(|glyph| glyph.c).collect();
        assert_eq!(chars, "ba\u{301}\u{323}");
    }

    #[test]
    fn fractions() {
        // Digits become the letter after them in front of the slash, and
        // another one behind it.
        let digits = || coverage(&[1, 2, 3]);
        let lookups = [3, 6].map(|by| (1, 0, table![1, digits(), by]));
        let table = rules(
            b"latn",
            &[(b"numr", &[0]), (b"dnom", &[1])],
            lookups.to_vec(),
        );
        let font = Sample::new("123abcxyz\u{2044}/ ").with(b"GSUB", table);
        assert_eq!(font.shape("12\u{2044}3 1"), "ab\u{2044}z 1");
        assert_eq!(font.shape("12/3"), "12/3");
        assert_eq!(font.shape("\u{2044}3"), "\u{2044}3");
    }

    #[test]
    fn vowels_that_look_like_others() {
        let separated = |text: &str| -> String {
            let mut glyphs = letters(&text.chars().collect::<Vec<_>>());
            separate_vowels(&mut glyphs);
            glyphs.iter().map(|glyph| glyph.c).collect()
        };
        assert_eq!(separated("\u{905}\u{93e}"), "\u{905}\u{25cc}\u{93e}");
        assert_eq!(separated("\u{905}\u{93f}"), "\u{905}\u{93f}");
        let ra = "\u{930}\u{94d}";
        assert_eq!(
            separated(&format!("{ra}\u{907}")),
            format!("{ra}\u{25cc}\u{907}")
        );
        assert_eq!(separated("\u{94d}\u{907}"), "\u{94d}\u{907}");
    }

    #[test]
    fn letters_with_marks() {
        // The font decides whether they are one character or two.
        let whole = Sample::new("e\u{e9}\u{1eb9}\u{1ec7}");
        assert_eq!(whole.shape("e\u{301}\u{e9}"), "\u{e9}\u{e9}");
        assert_eq!(whole.shape("e\u{323}\u{302}"), "\u{1ec7}");
        let parts = Sample::new("e\u{301}\u{302}\u{323}");
        assert_eq!(parts.shape("\u{e9}"), "e\u{301}");
        assert_eq!(parts.shape("\u{1ec7}"), "e\u{323}\u{302}");
        // What is below comes first, but marks on the same side stay as they
        // are.
        assert_eq!(parts.shape("e\u{301}\u{323}"), "e\u{323}\u{301}");
        assert_eq!(parts.shape("e\u{302}\u{301}"), "e\u{302}\u{301}");
        // Another character with the same meaning.
        assert_eq!(Sample::new("\u{3a9}").shape("\u{2126}"), "\u{3a9}");
        assert_eq!(Sample::new("a").shape("\u{e9}"), "?");
    }

    #[test]
    fn variants_of_characters() {
        // The font has another glyph for "a" with a sign after it.
        let mut variants = words(&[14, 0, 0, 0, 1]);
        variants.extend([0, 0xfe, 0, 0, 0, 0, 0, 0, 0, 0, 21]);
        variants.extend([0, 0, 0, 1, 0, 0, b'a', 0, 2]);
        let letters = words(&[6, 0, 0, 97, 2, 1, 3]);
        let cmap = table![0, 2, 0, 5, far(variants), 3, 10, far(letters)];
        let font = Sample::new("axb").with(b"cmap", cmap);
        assert_eq!(font.shape("aa\u{fe00}b"), "axb");
        // Signs that mean nothing to the font are not seen.
        assert_eq!(font.shape("b\u{fe00}a\u{fe01}"), "ba");
    }

    #[test]
    fn marks_of_hebrew() {
        // Fonts without rules have characters for letters with a dot.
        let font = Sample::new("\u{5e9}\u{5c1}\u{5bc}\u{fb2a}\u{fb2c}");
        assert_eq!(font.shape("\u{5e9}\u{5c1}"), "\u{fb2a}");
        assert_eq!(font.shape("\u{5e9}\u{5bc}\u{5c1}"), "\u{fb2c}");
    }
}
