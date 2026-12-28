//! Common rules for all other scripts with syllables, such as Sinhala, Tibetan
//! and Javanese. Unicode knows enough about their characters to put them in
//! order.

use std::ops::Range;

use super::syllables::{
    Pattern, Place, Places, Reader, Roles, State, divide, insert_circles, ranges, repeat, roles,
};
use super::table::{Buffer, JOINER, Layout, MARKED, SYLLABLE, bit};
use super::{Engine, Features, Font, Glyph, Options};
use crate::unicode::{self, Joining, Mark, Syllabic, sides};

roles! {
    BASE,
    OTHER,
    PLACEHOLDER,
    NUMBER,
    NUMBER_JOINER,
    /// The sign that takes the vowel away from a letter.
    VIRAMA,
    /// The same, but it can also be one for a vowel.
    VIRAMA_OR_SIGN,
    /// The sign that puts the next letter below the one before it.
    STACKING_SIGN,
    /// The one of Tai Tham, which can come after vowels.
    SAKOT,
    /// A letter that turns into a mark on the next one.
    REPH,
    /// A letter that puts the next one below it.
    STACKER,
    /// A letter below the one before it.
    SUBJOINED,
    GRAPHEME_JOINER,
    NON_JOINER_SIGN,
    // Signs by their place: those that make another letter, letters between
    // the first one and the vowel, vowels, signs on them, letters at the end,
    // signs on those, and signs on symbols.
    CHANGE_ABOVE,
    CHANGE_BELOW,
    MEDIAL_LEFT,
    MEDIAL_ABOVE,
    MEDIAL_BELOW,
    MEDIAL_RIGHT,
    VOWEL_LEFT,
    VOWEL_ABOVE,
    VOWEL_BELOW,
    VOWEL_RIGHT,
    SIGN_LEFT,
    SIGN_ABOVE,
    SIGN_BELOW,
    SIGN_RIGHT,
    FINAL_ABOVE,
    FINAL_BELOW,
    FINAL_RIGHT,
    LAST_SIGN_ABOVE,
    LAST_SIGN_BELOW,
    LAST_SIGN,
    SYMBOL_SIGN_ABOVE,
    SYMBOL_SIGN_BELOW,
    // Hieroglyphs, and the signs that arrange them.
    PICTURE,
    PICTURE_JOINER,
    PICTURE_MIRROR,
    PICTURE_SIGN,
    PICTURES_START,
    PICTURES_END,
}

/// Scripts whose letters connect, not their syllables.
const HAVE_SHAPES: [&[u8; 4]; 11] = [
    b"adlm", b"chrs", b"mand", b"mani", b"mong", b"nkoo", b"ougr", b"phag", b"phlp", b"rohg",
    b"sogd",
];

const ALL_VIRAMAS: Roles = VIRAMA | VIRAMA_OR_SIGN | STACKING_SIGN;

/// All that comes after the letters at the start of a syllable.
const AFTER_BASE: Roles = MEDIAL_LEFT
    | MEDIAL_ABOVE
    | MEDIAL_BELOW
    | MEDIAL_RIGHT
    | VOWEL_LEFT
    | VOWEL_ABOVE
    | VOWEL_BELOW
    | VOWEL_RIGHT
    | SIGN_LEFT
    | SIGN_ABOVE
    | SIGN_BELOW
    | SIGN_RIGHT
    | FINAL_ABOVE
    | FINAL_BELOW
    | FINAL_RIGHT
    | LAST_SIGN_ABOVE
    | LAST_SIGN_BELOW
    | LAST_SIGN;

const PATTERNS: [Pattern; 5] = [
    (State::Whole, |r, from| {
        let letter = r.one(r.maybe(from, REPH | STACKER), BASE | PLACEHOLDER);
        r.maybe(rest(r, letter), NON_JOINER_SIGN)
    }),
    (State::Fixed, |r, from| {
        r.maybe(numbers(r, r.one(from, NUMBER)), NON_JOINER_SIGN)
    }),
    (State::Whole, |r, from| {
        let symbol = r.one(from, OTHER | PLACEHOLDER | PICTURES_START);
        let end = symbol | rest(r, symbol) | symbol_signs(r, symbol);
        r.maybe(end, NON_JOINER_SIGN)
    }),
    (State::Other, |r, from| {
        r.maybe(pictures(r, from), NON_JOINER_SIGN)
    }),
    (State::Broken, |r, from| {
        let start = r.maybe(from, REPH);
        let end = rest(r, start) | symbol_signs(r, start) | numbers(r, start);
        r.maybe(end, NON_JOINER_SIGN)
    }),
];

/// Any number of each kind, in this order.
fn in_order(r: &Reader, from: Places, kinds: &[Roles]) -> Places {
    kinds.iter().fold(from, |from, roles| r.any(from, *roles))
}

/// Everything after the first letter.
fn rest(r: &Reader, from: Places) -> Places {
    let changed = |from| in_order(r, from, &[CHANGE_ABOVE, CHANGE_BELOW]);
    let letters = repeat(changed(from), |from| {
        let letter = r.one(r.one(from, ALL_VIRAMAS | SAKOT), BASE);
        changed(letter | r.one(from, SUBJOINED))
    });
    let medials = [MEDIAL_LEFT, MEDIAL_ABOVE, MEDIAL_BELOW, MEDIAL_RIGHT];
    let medials = medials
        .into_iter()
        .fold(letters, |from, roles| r.maybe(from, roles));
    let vowels = [VOWEL_LEFT, VOWEL_ABOVE, VOWEL_BELOW, VOWEL_RIGHT];
    let vowels = in_order(r, medials, &vowels) | r.one(medials, VIRAMA);
    let signs = [SIGN_LEFT, SIGN_ABOVE, SIGN_BELOW, SIGN_RIGHT];
    let signs = in_order(r, r.maybe(vowels, VIRAMA_OR_SIGN), &signs);
    let middle = repeat(signs, |from| r.one(r.one(from, SAKOT), BASE));
    let finals = in_order(r, middle, &[FINAL_ABOVE, FINAL_BELOW, FINAL_RIGHT]);
    r.one(letters, STACKING_SIGN)
        | r.one(middle, SAKOT)
        | in_order(r, finals, &[LAST_SIGN_ABOVE, LAST_SIGN_BELOW])
        | r.one(finals, LAST_SIGN)
}

fn symbol_signs(r: &Reader, from: Places) -> Places {
    in_order(r, from, &[SYMBOL_SIGN_ABOVE, SYMBOL_SIGN_BELOW])
}

/// More numbers after the first one, with signs in between.
fn numbers(r: &Reader, from: Places) -> Places {
    let numbers = repeat(from, |from| r.one(r.one(from, NUMBER_JOINER), NUMBER));
    r.maybe(numbers, NUMBER_JOINER)
}

fn pictures(r: &Reader, from: Places) -> Places {
    let picture = |from| {
        let signs = r.maybe(r.one(from, PICTURE), PICTURE_MIRROR);
        r.any(r.maybe(signs, PICTURE_SIGN), PICTURES_END)
    };
    let first = picture(r.any(from, PICTURES_START));
    repeat(first, |from| {
        let start = r.any(r.one(from, PICTURE_JOINER), PICTURES_START);
        start | picture(start)
    })
}

/// Which one of four roles a sign has because of its place: above, below, on
/// the right or on the left.
fn by_side(c: char, roles: [Roles; 4]) -> Roles {
    let sides = unicode::sides(c);
    roles[if sides & sides::LEFT != 0 {
        3
    } else if sides & sides::TOP != 0 {
        0
    } else if sides & (sides::BOTTOM | sides::OVERSTRUCK) != 0 {
        1
    } else {
        2
    }]
}

fn role(c: char) -> Roles {
    let vowel = [VOWEL_ABOVE, VOWEL_BELOW, VOWEL_RIGHT, VOWEL_LEFT];
    let sign = [SIGN_ABOVE, SIGN_BELOW, SIGN_RIGHT, SIGN_LEFT];
    match c {
        // What Unicode does not say, or what is different in fonts.
        '\u{dca}' => return VIRAMA_OR_SIGN,
        '\u{f18}' | '\u{f19}' | '\u{f3e}' | '\u{f3f}' => return by_side(c, vowel),
        '\u{f71}' | '\u{18a9}' | '\u{1bf2}' | '\u{1bf3}' | '\u{10a38}' | '\u{16f4f}' => {
            return CHANGE_BELOW;
        }
        '\u{1885}' | '\u{1886}' | '\u{10d27}' | '\u{11134}' => return CHANGE_ABOVE,
        '\u{f74}' | '\u{1a18}' | '\u{1112a}' | '\u{1112b}' | '\u{11131}' | '\u{11132}' => {
            return VOWEL_ABOVE;
        }
        '\u{f72}'
        | '\u{f7a}'..='\u{f7d}'
        | '\u{f80}'
        | '\u{11127}'..='\u{11129}'
        | '\u{1112d}'
        | '\u{11130}'
        | '\u{16f51}'..='\u{16f87}' => return VOWEL_BELOW,
        '\u{10a0c}' => return VOWEL_RIGHT,
        '\u{17cf}' | '\u{193a}' | '\u{1a7b}' | '\u{1a7c}' | '\u{1cf8}' | '\u{1cf9}'
        | '\u{aa29}' | '\u{11302}' | '\u{11303}' | '\u{114c1}' => return SIGN_ABOVE,
        '\u{1a7f}' | '\u{10a0d}' => return SIGN_BELOW,
        '\u{1ce2}'..='\u{1ce8}' | '\u{1ced}' => return by_side(c, sign),
        '\u{a9bf}' => return MEDIAL_BELOW,
        '\u{a9be}' | '\u{11942}' => return MEDIAL_RIGHT,
        '\u{aa35}' => return MEDIAL_ABOVE,
        '\u{1a60}' => return SAKOT,
        '\u{2d7f}' => return VIRAMA,
        '\u{1b6c}' => return SYMBOL_SIGN_BELOW,
        '\u{1b6b}'..='\u{1b73}' => return SYMBOL_SIGN_ABOVE,
        '\u{f00}'
        | '\u{f01}'
        | '\u{f04}'..='\u{f06}'
        | '\u{1800}'
        | '\u{25cc}'
        | '\u{2d30}'..='\u{2d6f}'
        | '\u{111da}'
        | '\u{16fe4}' => return BASE,
        '\u{f7f}'
        | '\u{f85}'
        | '\u{1cf2}'
        | '\u{1cf3}'
        | '\u{2015}'
        | '\u{2022}'
        | '\u{25fb}'..='\u{25fe}' => return OTHER,
        '\u{13430}'..='\u{13436}' | '\u{13439}'..='\u{1343b}' => return PICTURE_JOINER,
        '[' | '{' | '\u{27e6}' | '\u{27e8}' | '\u{2e22}' | '\u{2e24}' | '\u{13437}' => {
            return PICTURES_START;
        }
        ']' | '}' | '\u{27e7}' | '\u{27e9}' | '\u{2e23}' | '\u{2e25}' | '\u{13438}' => {
            return PICTURES_END;
        }
        '\u{13440}' => return PICTURE_MIRROR,
        '\u{13447}'..='\u{13455}' => return PICTURE_SIGN,
        '\u{13000}'..='\u{1343f}' | '\u{13441}'..='\u{13446}' => return PICTURE,
        _ => {}
    }
    match unicode::joining(c) {
        Joining::None | Joining::Transparent => {}
        _ if c == '\u{200d}' => {}
        _ => return BASE,
    }
    let is_mark = unicode::is_mark(c);
    match unicode::syllabic(c) {
        Syllabic::Consonant
        | Syllabic::ConsonantDead
        | Syllabic::ConsonantHeadLetter
        | Syllabic::Number
        | Syllabic::ToneLetter
        | Syllabic::VowelIndependent => BASE,
        // Many signs are letters of their own in some scripts.
        Syllabic::Avagraha
        | Syllabic::Bindu
        | Syllabic::ConsonantFinal
        | Syllabic::ConsonantMedial
        | Syllabic::ConsonantSubjoined
        | Syllabic::Vowel
        | Syllabic::VowelDependent
            if !is_mark =>
        {
            BASE
        }
        Syllabic::BrahmiJoiningNumber => NUMBER,
        Syllabic::NumberJoiner => NUMBER_JOINER,
        Syllabic::ConsonantPlaceholder => PLACEHOLDER,
        Syllabic::Joiner => GRAPHEME_JOINER,
        Syllabic::NonJoiner => NON_JOINER_SIGN,
        Syllabic::ConsonantFinal | Syllabic::ConsonantSucceedingRepha => {
            by_side(c, [FINAL_ABOVE, FINAL_BELOW, FINAL_RIGHT, 0])
        }
        Syllabic::SyllableModifier => by_side(c, [LAST_SIGN_ABOVE, LAST_SIGN_BELOW, LAST_SIGN, 0]),
        Syllabic::ConsonantMedial | Syllabic::ConsonantInitialPostfixed => {
            by_side(c, [MEDIAL_ABOVE, MEDIAL_BELOW, MEDIAL_RIGHT, MEDIAL_LEFT])
        }
        Syllabic::Nukta | Syllabic::GeminationMark | Syllabic::ConsonantKiller => {
            by_side(c, [CHANGE_ABOVE, CHANGE_BELOW, 0, 0])
        }
        Syllabic::ConsonantSubjoined => SUBJOINED,
        Syllabic::ConsonantWithStacker => STACKER,
        Syllabic::ConsonantPrecedingRepha | Syllabic::ConsonantPrefixed => REPH,
        Syllabic::Virama => VIRAMA,
        Syllabic::InvisibleStacker => STACKING_SIGN,
        Syllabic::PureKiller | Syllabic::Vowel | Syllabic::VowelDependent => by_side(c, vowel),
        Syllabic::ToneMark
        | Syllabic::CantillationMark
        | Syllabic::RegisterShifter
        | Syllabic::Visarga
        | Syllabic::Bindu => by_side(c, sign),
        _ if unicode::is_invisible(c) => {
            if is_mark {
                GRAPHEME_JOINER
            } else {
                0
            }
        }
        // Marks of scripts for which there is nothing to say.
        _ if unicode::mark(c) == Mark::NonSpacing && !is_common(c) => SIGN_ABOVE,
        _ => OTHER,
    }
}

/// Whether a character belongs to no script in particular.
fn is_common(c: char) -> bool {
    matches!(&unicode::script(c), b"zyyy" | b"zinh")
}

/// Moves what is drawn on the left, and marks that were letters at the start.
fn arrange(buffer: &mut Buffer, range: Range<usize>) {
    let Range { start, end } = range;
    if buffer.glyphs[start].role == REPH && end > start + 1 {
        let stops = |glyph: &Glyph| glyph.role & AFTER_BASE != 0 || glyph.is(ALL_VIRAMAS);
        let stop = (start + 1..end).find(|i| stops(&buffer.glyphs[*i]));
        buffer.move_glyph(start, stop.map_or(end - 1, |stop| stop - 1));
    }
    let mut to = start;
    for i in start..end {
        let glyph = &buffer.glyphs[i];
        if glyph.is(ALL_VIRAMAS) {
            to = i + 1;
        } else if glyph.role & (VOWEL_LEFT | SIGN_LEFT) != 0 && glyph.component == 0 && to < i {
            // Only the first of several parts moves.
            buffer.move_glyph(i, to);
        }
    }
}

/// Marks syllables with the feature for the shape that they have between their
/// neighbours.
fn connect(glyphs: &mut [Glyph]) {
    let mut last: Option<(Range<usize>, &[u8; 4])> = None;
    for range in ranges(glyphs) {
        if glyphs[range.start].syllable.state == State::Other {
            last = None;
            continue;
        }
        let mut shape = b"isol";
        if let Some((range, last_shape)) = last {
            shape = b"fina";
            let new: &[u8; 4] = if last_shape == b"fina" {
                b"medi"
            } else {
                b"init"
            };
            for glyph in &mut glyphs[range] {
                glyph.features = glyph.features & !bit(last_shape) | bit(new);
            }
        }
        for glyph in &mut glyphs[range.clone()] {
            glyph.features |= bit(shape);
        }
        last = Some((range, shape));
    }
}

pub(super) fn replace(font: &Font, rules: &mut Layout, buffer: &mut Buffer, options: Options) {
    for glyph in &mut buffer.glyphs {
        glyph.role = role(glyph.c);
    }
    divide(&mut buffer.glyphs, &PATTERNS, |glyphs, i| {
        match glyphs[i].role {
            GRAPHEME_JOINER => false,
            // It does not end a syllable if there is a mark after it.
            NON_JOINER_SIGN => {
                let mut next = glyphs[i + 1..].iter();
                let next = next.find(|glyph| glyph.role != GRAPHEME_JOINER);
                next.is_none_or(|glyph| !unicode::is_mark(glyph.c))
            }
            _ => true,
        }
    });
    for range in ranges(&buffer.glyphs) {
        let is_mark = buffer.glyphs[range.start].role == REPH;
        let count = range.len().min(if is_mark { 1 } else { 3 });
        for glyph in &mut buffer.glyphs[range.start..][..count] {
            glyph.features |= bit(b"rphf");
        }
    }
    if !HAVE_SHAPES.contains(&&options.script) {
        connect(&mut buffer.glyphs);
    }

    rules.stage(
        buffer,
        &[
            (SYLLABLE, &[b"locl", b"ccmp", b"nukt"]),
            (SYLLABLE | JOINER, &[b"akhn"]),
        ],
    );
    // The font decides which letters turn into marks or go to the left.
    let find_replaced = |glyphs: &mut [Glyph], features: u32, role: Roles| {
        for range in ranges(glyphs) {
            let mut glyphs = glyphs[range].iter_mut();
            let mut glyphs = glyphs
                .by_ref()
                .take_while(|glyph| glyph.features & features != 0);
            if let Some(glyph) = glyphs.find(|glyph| glyph.is_replaced) {
                glyph.role = role;
            }
        }
    };
    let forget_replaced = |glyphs: &mut [Glyph]| {
        for glyph in glyphs {
            glyph.is_replaced = false;
        }
    };
    forget_replaced(&mut buffer.glyphs);
    rules.stage(buffer, &[(SYLLABLE | JOINER | MARKED, &[b"rphf"])]);
    if rules.has(b"rphf") {
        find_replaced(&mut buffer.glyphs, bit(b"rphf"), REPH);
    }
    forget_replaced(&mut buffer.glyphs);
    rules.stage(buffer, &[(SYLLABLE | JOINER, &[b"pref"])]);
    find_replaced(&mut buffer.glyphs, u32::MAX, VOWEL_LEFT);
    rules.stage(
        buffer,
        &[(
            SYLLABLE | JOINER,
            &[
                b"rkrf", b"abvf", b"blwf", b"half", b"pstf", b"vatu", b"cjct",
            ],
        )],
    );

    insert_circles(font, buffer, BASE, Place::End, REPH);
    for range in ranges(&buffer.glyphs) {
        let state = buffer.glyphs[range.start].syllable.state;
        if matches!(state, State::Whole | State::Broken) {
            arrange(buffer, range);
        }
    }
    rules.stage(buffer, &[(MARKED, &[b"isol", b"init", b"medi", b"fina"])]);
    let presentation: [Features; 2] = [
        (JOINER, &[b"abvs", b"blws", b"haln", b"pres", b"psts"]),
        (0, &[b"rlig", b"calt", b"rclt"]),
    ];
    let last = options.last_features(Engine::Universal);
    rules.stage(buffer, &[&presentation[..], &last].concat());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::sample::{Sample, coverage, ligature, rules, table};

    #[test]
    fn letters_and_vowels_change_places() {
        // Javanese: the letters ka and ra, the sign that puts a letter below
        // another one, and two vowels, the second of which is on the left.
        let font = Sample::new("\u{a98f}\u{a9ab}\u{a9c0}\u{a9b6}\u{a9ba}\u{25cc}r");
        let below = ligature(&font.ids("\u{a9c0}\u{a9ab}"), font.id('r'));
        let table = rules(b"java", &[(b"blwf", &[0])], vec![below]);
        let font = font.with(b"GSUB", table);
        assert_eq!(font.shape("\u{a98f}\u{a9ba}"), "\u{a9ba}\u{a98f}");
        assert_eq!(font.shape("\u{a98f}\u{a9b6}"), "\u{a98f}\u{a9b6}");
        // It goes past the letter below, but not past a sign that is left.
        let shaped = font.shape("\u{a98f}\u{a9c0}\u{a9ab}\u{a9ba}");
        assert_eq!(shaped, "\u{a9ba}\u{a98f}r");
        let shaped = font.shape("\u{a98f}\u{a9c0}\u{a98f}\u{a9ba}");
        assert_eq!(shaped, "\u{a98f}\u{a9c0}\u{a9ba}\u{a98f}");
        assert_eq!(font.shape("\u{a9b6}"), "\u{25cc}\u{a9b6}");
    }

    #[test]
    fn letters_at_the_start_turn_into_marks() {
        // Balinese: ra without a vowel becomes a mark on the next letter,
        // which comes after the letters below that one.
        let font = Sample::new("\u{1b13}\u{1b2d}\u{1b44}\u{1b36}\u{25cc}rk");
        let mark = ligature(&font.ids("\u{1b2d}\u{1b44}"), font.id('r'));
        let below = ligature(&font.ids("\u{1b44}\u{1b13}"), font.id('k'));
        let features: [(&[u8; 4], &[i32]); 2] = [(b"rphf", &[0]), (b"blwf", &[1])];
        let font = font.with(b"GSUB", rules(b"bali", &features, vec![mark, below]));
        let shaped = font.shape("\u{1b2d}\u{1b44}\u{1b13}\u{1b36}");
        assert_eq!(shaped, "\u{1b13}r\u{1b36}");
        let shaped = font.shape("\u{1b2d}\u{1b44}\u{1b13}\u{1b44}\u{1b13}\u{1b36}");
        assert_eq!(shaped, "\u{1b13}kr\u{1b36}");
        // Alone it is a letter.
        assert_eq!(font.shape("\u{1b2d}\u{1b36}"), "\u{1b2d}\u{1b36}");
    }

    #[test]
    fn letters_connect() {
        // N'Ko: the letter "i" and its shapes, which have the names of the
        // features here, and are read from right to left.
        let font = Sample::new("\u{7cc}sbme");
        let shape = |new: char| (1, 0, table![2, coverage(&[1]), 1, font.id(new)]);
        let features: [(&[u8; 4], &[i32]); 4] = [
            (b"isol", &[0]),
            (b"init", &[1]),
            (b"medi", &[2]),
            (b"fina", &[3]),
        ];
        let lookups = ['s', 'b', 'm', 'e'].map(shape).to_vec();
        let font = font
            .clone()
            .with(b"GSUB", rules(b"nko ", &features, lookups));
        assert_eq!(font.shape("\u{7cc}"), "s");
        assert_eq!(font.shape("\u{7cc}\u{7cc}\u{7cc}\u{7cc}"), "bmme");
        assert_eq!(font.shape("\u{7cc}\u{200c}\u{7cc}"), "ss");
    }

    #[test]
    fn syllables_have_shapes_too() {
        let roles = [BASE, VOWEL_RIGHT, BASE, BASE, 0, BASE];
        let glyph = |(i, role)| Glyph {
            role,
            ..Glyph::new('a', i)
        };
        let mut glyphs: Vec<Glyph> = roles.into_iter().enumerate().map(glyph).collect();
        divide(&mut glyphs, &PATTERNS, |_, _| true);
        connect(&mut glyphs);
        let shapes = [b"isol", b"init", b"medi", b"fina"];
        let shape = |glyph: &Glyph| {
            let shape = shapes.iter().find(|tag| glyph.features & bit(tag) != 0);
            shape.map_or("", |tag| std::str::from_utf8(*tag).unwrap())
        };
        let found: Vec<&str> = glyphs.iter().map(shape).collect();
        assert_eq!(found, ["init", "init", "medi", "fina", "", "isol"]);
    }
}
