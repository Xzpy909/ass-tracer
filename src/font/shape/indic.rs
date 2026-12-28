//! The large scripts of India, from Devanagari to Malayalam. All letters of a
//! syllable are arranged around the last one that has its full form, the base:
//! the others lose their vowel and change their shape, and some of them, like
//! some vowels, are drawn on another side than they are read.

use std::ops::Range;

use super::syllables::{
    Pattern, Place, Places, Reader, Roles, State, divide, insert_circles, ranges, repeat,
    reverse_left_vowels, roles,
};
use super::table::{Buffer, JOINER, Layout, MARKED, NON_JOINER, SYLLABLE, bit};
use super::{Engine, Features, Font, Glyph, Hidden, Options};
use crate::unicode::{self, Syllabic, sides};

roles! {
    CONSONANT,
    /// The letter ra, which often turns into a mark.
    RA,
    /// A ra that has become a mark already, as a character of its own.
    REPH,
    /// A letter that can only be below the next one, with the shape of a sign.
    STACKER,
    /// A letter that belongs to the one before it.
    MEDIAL,
    VOWEL,
    VOWEL_SIGN,
    /// A vowel sign that can have a nasal sign in front of it.
    LATE_VOWEL_SIGN,
    /// The dot that makes another letter.
    NUKTA,
    /// The sign that takes the vowel away from a letter.
    VIRAMA,
    SHIFTER,
    /// Signs for nasal sounds and such at the end of a syllable.
    SIGN,
    ACCENT,
    SYMBOL,
    /// A number or something else that signs can be on.
    PLACEHOLDER,
    CIRCLE,
    JOINER_SIGN,
    NON_JOINER_SIGN,
}

/// All that can be the base. Vowels are never next to consonants, so that it
/// is safe to treat them in the same way.
const LETTERS: Roles = CONSONANT | RA | STACKER | MEDIAL | VOWEL | PLACEHOLDER | CIRCLE;
const JOINERS: Roles = JOINER_SIGN | NON_JOINER_SIGN;
const VOWEL_SIGNS: Roles = VOWEL_SIGN | LATE_VOWEL_SIGN;

const PATTERNS: [Pattern; 5] = [
    // A letter.
    (State::Whole, |r, from| {
        let start = r.maybe(from, REPH | STACKER);
        rest(r, letter(r, start))
    }),
    // A vowel.
    (State::Whole, |r, from| {
        let start = changes(r, r.one(ra(r, from) | from, VOWEL));
        r.one(start, JOINER_SIGN) | rest(r, start)
    }),
    // Signs on something that is not a letter.
    (State::Whole, |r, from| {
        let number = r.one(r.maybe(from, REPH | STACKER), PLACEHOLDER);
        let circle = r.one(ra(r, from) | from, CIRCLE);
        rest(r, changes(r, number | circle))
    }),
    (State::Other, |r, from| {
        signs(r, r.maybe(r.one(from, SYMBOL), NUKTA))
    }),
    // Signs on nothing.
    (State::Broken, |r, from| {
        rest(r, changes(r, ra(r, from) | from))
    }),
];

/// A ra that can turn into a mark.
fn ra(r: &Reader, from: Places) -> Places {
    r.one(r.one(from, RA), VIRAMA) | r.one(from, REPH)
}

/// Signs that make another letter of the one before them, or none.
fn changes(r: &Reader, from: Places) -> Places {
    let shifted = from | r.one(r.maybe(from, NON_JOINER_SIGN), SHIFTER);
    r.maybe(r.maybe(shifted, NUKTA), NUKTA)
}

fn letter(r: &Reader, from: Places) -> Places {
    changes(r, r.maybe(r.one(from, CONSONANT | RA), JOINER_SIGN))
}

/// A sign for no vowel. Joiners around it ask for another shape.
fn virama(r: &Reader, from: Places) -> Places {
    let virama = r.one(r.maybe(from, JOINERS), VIRAMA);
    virama | r.maybe(r.one(virama, JOINER_SIGN), NUKTA)
}

/// The signs at the end of a syllable.
fn signs(r: &Reader, from: Places) -> Places {
    let signs = r.maybe(r.one(r.maybe(from, JOINERS), SIGN), SIGN);
    r.any(from | r.maybe(signs, NON_JOINER_SIGN), ACCENT)
}

/// Everything after the first letter.
fn rest(r: &Reader, from: Places) -> Places {
    let letters = repeat(from, |from| letter(r, virama(r, from)));
    let start = r.maybe(letters, MEDIAL);
    let vowel = |from| {
        let start = r.any(from, JOINERS);
        let sign = r.one(start, VOWEL_SIGN) | r.one(r.maybe(start, SIGN), LATE_VOWEL_SIGN);
        r.maybe(r.maybe(sign, NUKTA), VIRAMA)
    };
    let without_vowel = virama(r, start) | r.one(r.one(start, VIRAMA), NON_JOINER_SIGN);
    signs(r, repeat(start, vowel) | without_vowel)
}

fn role(c: char) -> Roles {
    match c {
        '\u{930}' | '\u{9b0}' | '\u{9f0}' | '\u{a30}' | '\u{ab0}' | '\u{b30}' | '\u{bb0}'
        | '\u{c30}' | '\u{cb0}' | '\u{d30}' => RA,
        // Signs that fonts and writers use in other ways than Unicode says.
        '\u{953}' | '\u{954}' | '\u{11301}'..='\u{11303}' => SIGN,
        '\u{a40}' => LATE_VOWEL_SIGN,
        '\u{a51}' => VOWEL_SIGN,
        '\u{afb}' | '\u{b55}' | '\u{1133b}' | '\u{1133c}' => NUKTA,
        '\u{a72}' | '\u{a73}' | '\u{1cf5}' | '\u{1cf6}' => CONSONANT,
        '\u{1ce2}'..='\u{1ce8}' | '\u{1ced}' => ACCENT,
        '\u{1ce9}'..='\u{1cf1}' | '\u{a8f2}'..='\u{a8f7}' => SYMBOL,
        '\u{9fc}' | '\u{c80}' | '\u{d04}' | '\u{2015}' | '\u{2022}' | '\u{25fb}'..='\u{25fe}' => {
            PLACEHOLDER
        }
        '\u{25cc}' => CIRCLE,
        // An asterisk above a letter, which is not for these scripts.
        '\u{20f0}' => 0,
        _ => match unicode::syllabic(c) {
            Syllabic::Consonant
            | Syllabic::ConsonantDead
            | Syllabic::ConsonantHeadLetter
            | Syllabic::ConsonantInitialPostfixed => CONSONANT,
            Syllabic::ConsonantPrecedingRepha => REPH,
            Syllabic::ConsonantWithStacker => STACKER,
            Syllabic::ConsonantFinal
            | Syllabic::ConsonantMedial
            | Syllabic::ConsonantSubjoined
            | Syllabic::ConsonantSucceedingRepha => MEDIAL,
            Syllabic::Vowel | Syllabic::VowelIndependent => VOWEL,
            Syllabic::VowelDependent | Syllabic::PureKiller | Syllabic::ConsonantKiller => {
                VOWEL_SIGN
            }
            Syllabic::Nukta | Syllabic::ToneMark => NUKTA,
            Syllabic::Virama | Syllabic::InvisibleStacker => VIRAMA,
            Syllabic::RegisterShifter => SHIFTER,
            Syllabic::Bindu
            | Syllabic::Visarga
            | Syllabic::GeminationMark
            | Syllabic::SyllableModifier => SIGN,
            Syllabic::CantillationMark => ACCENT,
            Syllabic::Avagraha => SYMBOL,
            Syllabic::ConsonantPlaceholder
            | Syllabic::Number
            | Syllabic::NumberJoiner
            | Syllabic::BrahmiJoiningNumber => PLACEHOLDER,
            Syllabic::Joiner => JOINER_SIGN,
            Syllabic::NonJoiner => NON_JOINER_SIGN,
            Syllabic::Other
            | Syllabic::ConsonantPrefixed
            | Syllabic::ModifyingLetter
            | Syllabic::ToneLetter => 0,
        },
    }
}

fn place(c: char, role: Roles) -> Place {
    if role & LETTERS != 0 {
        return Place::Base;
    }
    match c {
        // Signs that are closer to the letter than others.
        '\u{a51}' => return Place::Below,
        '\u{b01}' => return Place::BeforeBelow,
        _ => {}
    }
    if role & (SIGN | ACCENT | SYMBOL) != 0 {
        return Place::Signs;
    }
    if role & VOWEL_SIGNS == 0 {
        return Place::End;
    }
    // Vowels on several sides count for the last one.
    let sides = unicode::sides(c);
    let side = [sides::RIGHT, sides::BOTTOM, sides::TOP];
    let side = side.into_iter().find(|side| sides & side != 0);
    match (&unicode::script(c), side.unwrap_or(sides::LEFT)) {
        (_, sides::LEFT) => Place::LeftVowel,
        (b"telu", sides::RIGHT) if c > '\u{c42}' => Place::AfterBelow,
        (b"knda", sides::RIGHT) if matches!(c, '\u{cc3}'..='\u{cd6}') => Place::AfterBelow,
        (b"telu" | b"knda", _) => Place::BeforeBelow,
        (b"orya", sides::TOP) => Place::AfterBase,
        (b"guru", _)
        | (b"beng" | b"gujr" | b"mlym" | b"orya" | b"taml", sides::RIGHT)
        | (b"gujr" | b"mlym" | b"taml", sides::BOTTOM) => Place::AfterPost,
        _ => Place::AfterBelow,
    }
}

/// How a script writes that a ra turns into a mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reph {
    /// As a ra without a vowel.
    Ra,
    /// The same with a joiner after it.
    RaJoiner,
    /// As its own character.
    Character,
}

/// What is special about a script and the rules of its font.
struct Script {
    name: [u8; 4],
    /// Whether the rules are of the first kind that there was, in which the
    /// sign for no vowel comes after the letters that it changes.
    is_old: bool,
    /// The glyph for the sign for no vowel.
    virama: Option<u16>,
    reph: Reph,
    /// Where that mark goes.
    reph_place: Place,
    has_reph: bool,
    /// Whether the font has letters that move in front of the base.
    has_front: bool,
    // Rules that tell what the font does with letters.
    reph_rules: Vec<u16>,
    front_rules: Vec<u16>,
    below_rules: Vec<u16>,
    post_rules: Vec<u16>,
}

impl Script {
    fn new(font: &Font, name: [u8; 4], rules: &Layout) -> Self {
        // The sign is at the same place in all blocks of characters.
        let (virama, reph_place) = match &name {
            b"beng" => ('\u{9cd}', Place::AfterBelow),
            b"guru" => ('\u{a4d}', Place::BeforeBelow),
            b"gujr" => ('\u{acd}', Place::BeforePost),
            b"orya" => ('\u{b4d}', Place::AfterBase),
            b"taml" => ('\u{bcd}', Place::AfterPost),
            b"telu" => ('\u{c4d}', Place::AfterPost),
            b"knda" => ('\u{ccd}', Place::AfterPost),
            b"mlym" => ('\u{d4d}', Place::AfterBase),
            _ => ('\u{94d}', Place::BeforePost),
        };
        Self {
            name,
            is_old: !matches!(rules.script, Some([.., b'2'])),
            virama: font.glyph(virama),
            reph: match &name {
                b"telu" => Reph::RaJoiner,
                b"mlym" => Reph::Character,
                _ => Reph::Ra,
            },
            reph_place,
            has_reph: rules.has(b"rphf"),
            has_front: rules.has(b"pref"),
            reph_rules: rules.lookups(b"rphf").collect(),
            front_rules: rules.lookups(b"pref").collect(),
            below_rules: rules
                .lookups(b"blwf")
                .chain(rules.lookups(b"vatu"))
                .collect(),
            post_rules: rules
                .lookups(b"pstf")
                .chain(rules.lookups(b"pref"))
                .collect(),
        }
    }

    /// Whether some rules replace exactly these glyphs.
    fn replaces(&self, rules: &mut Layout, lookups: &[u16], glyphs: &[u16]) -> bool {
        let without_context = !self.is_old && self.name != *b"mlym";
        let mut lookups = lookups.iter();
        lookups.any(|lookup| rules.would_replace(*lookup, glyphs, without_context))
    }

    /// Finds the letters that the font writes below or after the base.
    fn find_places(&self, rules: &mut Layout, glyphs: &mut [Glyph]) {
        let Some(virama) = self.virama else {
            return;
        };
        for glyph in glyphs.iter_mut().filter(|glyph| glyph.place == Place::Base) {
            // Some fonts have the pair in the order of old rules.
            let pairs = [[virama, glyph.id], [glyph.id, virama]];
            let mut replaces =
                |lookups| pairs.iter().any(|pair| self.replaces(rules, lookups, pair));
            if replaces(&self.below_rules) {
                glyph.place = Place::Below;
            } else if replaces(&self.post_rules) {
                glyph.place = Place::Post;
            }
        }
    }

    /// Finds the base of a syllable, and whether there is a ra at the start
    /// that turns into a mark.
    fn find_base(&self, rules: &mut Layout, glyphs: &[Glyph]) -> (usize, bool) {
        let end = glyphs.len();
        let ids: Vec<u16> = glyphs.iter().take(3).map(|glyph| glyph.id).collect();
        let mut has_reph = false;
        let mut limit = 0;
        let is_ready = self.has_reph
            && glyphs.get(2).is_some_and(|glyph| match self.reph {
                Reph::Ra => !glyph.is(JOINERS),
                Reph::RaJoiner => glyph.role == JOINER_SIGN,
                Reph::Character => false,
            });
        if is_ready {
            has_reph = self.replaces(rules, &self.reph_rules, &ids[..2])
                || (self.reph == Reph::RaJoiner && self.replaces(rules, &self.reph_rules, &ids));
            limit = 2;
        } else if self.reph == Reph::Character && glyphs[0].role == REPH {
            has_reph = true;
            limit = 1;
        }
        let mut base = end;
        if has_reph {
            let joiners = glyphs[limit..].iter().take_while(|glyph| glyph.is(JOINERS));
            limit += joiners.count();
            base = 0;
        } else {
            limit = 0;
        }
        // The last letter counts, except for those that are written below or
        // after another one. Letters below come before the ones after it.
        let mut has_below = false;
        for i in (limit.min(end - 1)..end).rev() {
            let glyph = &glyphs[i];
            if glyph.is(LETTERS) {
                base = i;
                match glyph.place {
                    Place::Below => has_below = true,
                    Place::Post if !has_below => {}
                    _ => break,
                }
            } else if i > 0 && glyph.role == JOINER_SIGN && glyphs[i - 1].role == VIRAMA {
                // It asks for a letter with half of its shape, which is
                // always in front of the base.
                break;
            }
        }
        // There has to be another letter to put the mark on.
        (base, has_reph && !(base == 0 && limit <= 2))
    }

    /// Puts everything in the order that the rules of the font expect: what is
    /// written on the left comes first, and the signs around the base last.
    fn arrange(&self, rules: &mut Layout, buffer: &mut Buffer, range: Range<usize>) {
        let Range { start, end } = range;
        let glyphs = &mut buffer.glyphs;
        // The joiner can be on both sides of the sign in Kannada.
        if self.name == *b"knda"
            && let [ra, virama, joiner, ..] = &glyphs[start..end]
            && ra.is(RA)
            && virama.is(VIRAMA)
            && joiner.is(JOINER_SIGN)
        {
            buffer.move_glyph(start + 2, start + 1);
        }
        let glyphs = &mut buffer.glyphs[start..end];
        let (base, has_reph) = self.find_base(rules, glyphs);
        self.assign_places(glyphs, base, has_reph);

        let mut order: Vec<usize> = (0..glyphs.len()).collect();
        order.sort_by_key(|i| glyphs[*i].place);
        let sorted: Vec<Glyph> = order.iter().map(|i| glyphs[*i].clone()).collect();
        glyphs.clone_from_slice(&sorted);
        let base = glyphs.iter().position(|glyph| glyph.place == Place::Base);
        let base = base.unwrap_or(glyphs.len());
        reverse_left_vowels(glyphs, VOWEL_SIGNS);
        self.assign_features(rules, glyphs, base);

        // What has moved to another place belongs together with all that it
        // went past. In front of the base, this happens later.
        let base = start + base;
        if self.is_old {
            buffer.merge_clusters(base..end);
            return;
        }
        for (i, old) in order.iter().enumerate() {
            let (i, old) = (start + i, start + old);
            if i >= base && i != old {
                buffer.merge_clusters(i.min(old).max(base)..i.max(old) + 1);
            }
        }
    }

    /// Finds the place for all parts of a syllable.
    fn assign_places(&self, glyphs: &mut [Glyph], base: usize, has_reph: bool) {
        let end = glyphs.len();
        for glyph in &mut glyphs[..base] {
            glyph.place = glyph.place.min(Place::BeforeBase);
        }
        if let Some(glyph) = glyphs.get_mut(base) {
            glyph.place = Place::Base;
        }
        if has_reph {
            glyphs[0].place = Place::Reph;
        }
        // In the old order, the first sign for no vowel after the base goes
        // behind the last letter.
        let is_sign = |glyph: &Glyph| glyph.role == VIRAMA;
        if self.is_old
            && let Some(i) = (base + 1..end).find(|i| is_sign(&glyphs[*i]))
        {
            let is_double = |glyph: &Glyph| self.name == *b"knda" && is_sign(glyph);
            let mut others = (i + 1..end).rev();
            let last = others.find(|i| glyphs[*i].is(LETTERS) || is_double(&glyphs[*i]));
            if let Some(last) = last
                && !is_sign(&glyphs[last])
            {
                glyphs[i..=last].rotate_left(1);
            }
        }
        // Signs go where the glyph before them goes.
        let mut last = Place::Start;
        for i in 0..end {
            if glyphs[i].role & (JOINERS | NUKTA | SHIFTER | MEDIAL | VIRAMA) != 0 {
                glyphs[i].place = last;
                // Except for this one, which does not follow a vowel to the
                // left.
                if is_sign(&glyphs[i]) && last == Place::LeftVowel {
                    let mut others = glyphs[..i].iter().rev().map(|glyph| glyph.place);
                    let other = others.find(|place| *place != Place::LeftVowel);
                    glyphs[i].place = other.unwrap_or(last);
                }
            } else if glyphs[i].place != Place::Signs {
                if i > 0 && glyphs[i].role == LATE_VOWEL_SIGN && glyphs[i - 1].role == SIGN {
                    glyphs[i - 1].place = glyphs[i].place;
                }
                last = glyphs[i].place;
            }
        }
        // Letters after the base take along what is in front of them.
        let mut last = base;
        for i in base + 1..end {
            if glyphs[i].is(LETTERS) {
                let place = glyphs[i].place;
                for glyph in &mut glyphs[last + 1..i] {
                    if glyph.place < Place::Signs {
                        glyph.place = place;
                    }
                }
                last = i;
            } else if glyphs[i].role & VOWEL_SIGNS != 0 {
                last = i;
            }
        }
    }

    /// Chooses the features for all parts of a syllable that is in order.
    fn assign_features(&self, rules: &mut Layout, glyphs: &mut [Glyph], base: usize) {
        let end = glyphs.len();
        for glyph in glyphs
            .iter_mut()
            .take_while(|glyph| glyph.place == Place::Reph)
        {
            glyph.features |= bit(b"rphf");
        }
        let has_below = !self.is_old && !matches!(&self.name, b"telu" | b"knda");
        let before = bit(b"half") | if has_below { bit(b"blwf") } else { 0 };
        for glyph in &mut glyphs[..base] {
            glyph.features |= before;
        }
        for glyph in glyphs.iter_mut().skip(base + 1) {
            glyph.features |= bit(b"blwf") | bit(b"abvf") | bit(b"pstf");
        }
        // The old rules of Devanagari have a ra below other letters too.
        if self.is_old && self.name == *b"deva" {
            for i in 0..base.saturating_sub(1) {
                let is_ra = glyphs[i].role == RA && glyphs[i + 1].role == VIRAMA;
                if is_ra && (i + 2 == base || glyphs[i + 2].role != JOINER_SIGN) {
                    glyphs[i].features |= bit(b"blwf");
                    glyphs[i + 1].features |= bit(b"blwf");
                }
            }
        }
        if self.has_front && base + 2 < end {
            let found = (base + 1..end - 1).find(|i| {
                let pair = [glyphs[*i].id, glyphs[i + 1].id];
                self.replaces(rules, &self.front_rules, &pair)
            });
            if let Some(i) = found {
                glyphs[i].features |= bit(b"pref");
                glyphs[i + 1].features |= bit(b"pref");
            }
        }
        // The non-joiner asks for a letter with its full shape.
        for i in 1..end {
            if !glyphs[i].is(NON_JOINER_SIGN) {
                continue;
            }
            for glyph in glyphs[..i].iter_mut().rev() {
                glyph.features &= !bit(b"half");
                if glyph.is(LETTERS) {
                    break;
                }
            }
        }
    }

    /// Moves vowels and letters again, now that it is known which letters the
    /// font has joined.
    fn finish(&self, buffer: &mut Buffer, range: Range<usize>) {
        let Range { start, end } = range;
        for glyph in &mut buffer.glyphs[start..end] {
            if Some(glyph.id) == self.virama && glyph.is_ligated && glyph.is_multiplied {
                glyph.role = VIRAMA;
                (glyph.is_ligated, glyph.is_multiplied) = (false, false);
            }
        }
        let (mut base, has_front) = self.find_base_again(&mut buffer.glyphs, start..end);
        if start + 1 < end && start < base {
            self.move_left_vowels(buffer, start..end, &mut base);
        }
        let first = &buffer.glyphs[start];
        // The mark only moves if there is one now, and the character for it
        // only if the font did not already join it with something.
        let is_reph = (first.role == REPH) != first.is_joined();
        if start + 1 < end && first.place == Place::Reph && is_reph {
            let to = self.find_reph_place(&buffer.glyphs, start..end, base);
            buffer.move_glyph(start, to);
            if (start + 1..=to).contains(&base) {
                base -= 1;
            }
        }
        if has_front {
            let is_front = |glyph: &Glyph| glyph.features & bit(b"pref") != 0;
            let mut after = base + 1..end;
            let from = after.find(|i| is_front(&buffer.glyphs[*i]));
            if let Some(from) = from.filter(|i| buffer.glyphs[*i].is_joined()) {
                let to = self.find_front_place(&buffer.glyphs, start..end, base);
                buffer.move_glyph(from, to);
            }
        }
        // Vowels on the left can have another shape at the start of a word.
        if buffer.glyphs[start].place == Place::LeftVowel {
            let is_letter = |glyph: &Glyph| {
                glyph.c.is_alphabetic() || unicode::is_mark(glyph.c) || glyph.hidden != Hidden::No
            };
            if start == 0 || !is_letter(&buffer.glyphs[start - 1]) {
                buffer.glyphs[start].features |= bit(b"init");
            }
        }
    }

    /// Finds the base of a syllable after rules have been applied. Also says
    /// whether there can be a letter that moves in front of it.
    fn find_base_again(&self, glyphs: &mut [Glyph], range: Range<usize>) -> (usize, bool) {
        let Range { start, end } = range;
        let mut has_front = self.has_front;
        let mut base = (start..end)
            .find(|i| glyphs[*i].place >= Place::Base)
            .unwrap_or(end);
        if has_front {
            let is_front = |i: &usize| glyphs[*i].features & bit(b"pref") != 0;
            let front = (base + 1..end).find(is_front);
            // It is a normal letter if the font did not change it.
            if let Some(front) = front.filter(|i| !glyphs[*i].is_joined()) {
                let letter = (front..end).find(|i| !glyphs[*i].is(VIRAMA));
                base = letter.unwrap_or(end);
                if let Some(letter) = letter {
                    glyphs[letter].place = Place::Base;
                }
                has_front = false;
            }
        }
        // The same goes for letters below the base in Malayalam.
        if self.name == *b"mlym" {
            let skip_joiners = |glyphs: &[Glyph], from: usize| {
                let next = (from..end).find(|i| !glyphs[*i].is(JOINERS));
                next.unwrap_or(end)
            };
            let mut i = base + 1;
            loop {
                i = skip_joiners(glyphs, i);
                if i >= end || !glyphs[i].is(VIRAMA) {
                    break;
                }
                i = skip_joiners(glyphs, i + 1);
                if i < end && glyphs[i].is(LETTERS) && glyphs[i].place == Place::Below {
                    base = i;
                    glyphs[i].place = Place::Base;
                }
                i += 1;
            }
        }
        if base < end {
            if start < base && glyphs[base].place > Place::Base {
                base -= 1;
            }
        } else if start < base && glyphs[base - 1].is(JOINER_SIGN) {
            base -= 1;
        }
        if base < end {
            while start < base && glyphs[base].is(NUKTA | VIRAMA) {
                base -= 1;
            }
        }
        (base, has_front)
    }

    /// Whether letters without a vowel have a glyph of their own, so that the
    /// sign for it does not separate anything.
    fn has_own_shapes(&self) -> bool {
        matches!(&self.name, b"mlym" | b"taml")
    }

    /// Moves vowels on the left closer to the base, behind the last letter
    /// that keeps its sign for no vowel.
    fn move_left_vowels(&self, buffer: &mut Buffer, range: Range<usize>, base: &mut usize) {
        let Range { start, end } = range;
        let glyphs = &buffer.glyphs;
        let is_left = |glyph: &Glyph| glyph.place == Place::LeftVowel;
        let mut to = if *base == end { end - 2 } else { *base - 1 };
        if !self.has_own_shapes() {
            let stops = (start..=to).rev();
            let mut stops = stops.filter(|i| glyphs[*i].is(VOWEL_SIGNS | VIRAMA));
            let is_joined = |i: usize| {
                glyphs[i].is(VIRAMA)
                    && !is_left(&glyphs[i])
                    && i > start
                    && i + 1 < end
                    && glyphs[i + 1].role == JOINER_SIGN
            };
            let stop = stops.find(|i| !is_joined(*i));
            let is_sign = |i: &usize| glyphs[*i].is(VIRAMA) && !is_left(&glyphs[*i]);
            to = stop.filter(is_sign).unwrap_or(start);
        }
        let together = end.min(*base + 1);
        if start < to && !is_left(&glyphs[to]) {
            for i in (start..to).rev() {
                if is_left(&buffer.glyphs[i]) {
                    buffer.glyphs[i..=to].rotate_left(1);
                    buffer.merge_clusters(to..together);
                    to -= 1;
                }
            }
        } else if let Some(i) = (start..*base).find(|i| is_left(&glyphs[*i])) {
            buffer.merge_clusters(i..together);
        }
    }

    /// Finds the place for the mark that was a ra.
    fn find_reph_place(&self, glyphs: &[Glyph], range: Range<usize>, base: usize) -> usize {
        let Range { start, end } = range;
        // Behind the first letter that keeps its sign for no vowel, and
        // behind a joiner after it.
        if let Some(sign) = (start + 1..base).find(|i| glyphs[*i].is(VIRAMA)) {
            let has_joiner = sign + 1 < base && glyphs[sign + 1].is(JOINERS);
            return sign + usize::from(has_joiner);
        }
        let is_before = |glyph: &Glyph| match self.reph_place {
            Place::AfterBase => glyph.place <= Place::AfterBase,
            _ => !matches!(glyph.place, Place::Post | Place::AfterPost | Place::Signs),
        };
        if base < end && matches!(self.reph_place, Place::AfterBase | Place::AfterBelow) {
            let rest = glyphs[base + 1..end].iter();
            return base + rest.take_while(|glyph| is_before(glyph)).count();
        }
        let is_sign = |glyph: &&Glyph| glyph.place == Place::Signs;
        let signs = glyphs[start + 1..end].iter().rev().take_while(is_sign);
        let to = end - 1 - signs.count();
        // A vowel sign and a sign for no vowel should not be together.
        let has_vowel = (base + 1..to).any(|i| glyphs[i].role & VOWEL_SIGNS != 0);
        to - usize::from(glyphs[to].is(VIRAMA) && has_vowel)
    }

    /// Finds the place for a letter that moves in front of the base.
    fn find_front_place(&self, glyphs: &[Glyph], range: Range<usize>, base: usize) -> usize {
        let Range { start, end } = range;
        let mut to = base;
        if !self.has_own_shapes() {
            let stop = |i: &usize| glyphs[*i].is(VOWEL_SIGNS | VIRAMA);
            to = (start..base).rev().find(stop).map_or(start, |i| i + 1);
        }
        let is_after_sign = to > start && glyphs[to - 1].is(VIRAMA);
        to + usize::from(is_after_sign && to < end && glyphs[to].is(JOINERS))
    }
}

pub(super) fn replace(font: &Font, rules: &mut Layout, buffer: &mut Buffer, options: Options) {
    const CAREFUL: u8 = SYLLABLE | JOINER | NON_JOINER;
    for glyph in &mut buffer.glyphs {
        glyph.role = role(glyph.c);
        glyph.place = place(glyph.c, glyph.role);
    }
    divide(&mut buffer.glyphs, &PATTERNS, |_, _| true);
    rules.stage(buffer, &[(SYLLABLE, &[b"locl", b"ccmp"])]);

    let script = Script::new(font, options.script, rules);
    script.find_places(rules, &mut buffer.glyphs);
    insert_circles(font, buffer, CIRCLE, Place::Base, REPH);
    for range in ranges(&buffer.glyphs) {
        if buffer.glyphs[range.start].syllable.state != State::Other {
            script.arrange(rules, buffer, range);
        }
    }
    let steps: [(u8, &[u8; 4]); 11] = [
        (0, b"nukt"),
        (0, b"akhn"),
        (MARKED, b"rphf"),
        (0, b"rkrf"),
        (MARKED, b"pref"),
        (MARKED, b"blwf"),
        (MARKED, b"abvf"),
        (MARKED, b"half"),
        (MARKED, b"pstf"),
        (0, b"vatu"),
        (0, b"cjct"),
    ];
    for (flags, feature) in steps {
        rules.stage(buffer, &[(CAREFUL | flags, &[feature])]);
    }
    for range in ranges(&buffer.glyphs) {
        script.finish(buffer, range);
    }
    let presentation: [Features; 3] = [
        (CAREFUL | MARKED, &[b"init"]),
        (CAREFUL, &[b"pres", b"abvs", b"blws", b"psts", b"haln"]),
        (0, &[b"rlig", b"calt", b"rclt"]),
    ];
    let last = options.last_features(Engine::Indic);
    rules.stage(buffer, &[&presentation[..], &last].concat());
}

#[cfg(test)]
mod tests {
    use crate::font::sample::{Sample, coverage, ligature, rules, table};

    /// The letters ka, ra and ssa, the signs for no vowel, i, aa and a nasal
    /// sound, joiners, and a dotted circle. What the font can make of them are
    /// "k" for half a ka, "r" for a ra on another letter, "b" for one below,
    /// and "K" for ka and ssa together.
    const CHARS: &str =
        "\u{915}\u{930}\u{937}\u{94d}\u{93f}\u{93e}\u{902}\u{200c}\u{200d}\u{25cc}krbK";
    const KA: char = '\u{915}';
    const RA: char = '\u{930}';
    const SSA: char = '\u{937}';

    /// Shapes a text that is made of the letters and of short names for signs:
    /// a dot for no vowel, "i", "A", "n", and "-" and "+" for the joiners.
    fn shape(features: &[&[u8; 4]], text: &str) -> String {
        let font = Sample::new(CHARS);
        let ids = |text: &str| font.ids(text);
        let rule = |tag: &[u8; 4]| match tag {
            b"half" => ligature(&ids("\u{915}\u{94d}"), ids("k")[0]),
            b"rphf" => ligature(&ids("\u{930}\u{94d}"), ids("r")[0]),
            b"blwf" => ligature(&ids("\u{94d}\u{930}"), ids("b")[0]),
            b"akhn" => ligature(&ids("\u{915}\u{94d}\u{937}"), ids("K")[0]),
            _ => (1, 0, table![1, coverage(&[]), 0]),
        };
        let lookups = features.iter().map(|tag| rule(tag)).collect();
        let numbers: Vec<i32> = (0..features.len() as i32).collect();
        let list: Vec<_> = features.iter().copied().zip(numbers.chunks(1)).collect();
        let font = font.clone().with(b"GSUB", rules(b"dev2", &list, lookups));
        let signs = [
            ('.', '\u{94d}'),
            ('i', '\u{93f}'),
            ('A', '\u{93e}'),
            ('n', '\u{902}'),
            ('-', '\u{200c}'),
            ('+', '\u{200d}'),
        ];
        let translate = |c: char, forth: bool| {
            let pair = signs
                .iter()
                .find(|pair| if forth { pair.0 == c } else { pair.1 == c });
            pair.map_or(c, |pair| if forth { pair.1 } else { pair.0 })
        };
        let text: String = text.chars().map(|c| translate(c, true)).collect();
        font.shape(&text)
            .chars()
            .map(|c| translate(c, false))
            .collect()
    }

    #[test]
    fn the_vowel_i_is_on_the_left() {
        let none = &[b"none"];
        assert_eq!(shape(none, &format!("{KA}i")), format!("i{KA}"));
        assert_eq!(shape(none, &format!("{KA}A")), format!("{KA}A"));
        assert_eq!(shape(none, &format!("{KA}in{RA}i")), format!("i{KA}ni{RA}"));
        // It stays behind a letter that keeps its sign for no vowel.
        let text = format!("{KA}.{SSA}i");
        assert_eq!(shape(none, &text), format!("{KA}.i{SSA}"));
        assert_eq!(shape(&[b"half"], &text), format!("ik{SSA}"));
        assert_eq!(shape(&[b"akhn"], &text), "iK");
        // The non-joiner asks for the sign to be seen.
        let text = format!("{KA}.-{SSA}i");
        assert_eq!(shape(&[b"half"], &text), format!("{KA}.i{SSA}"));
    }

    #[test]
    fn a_ra_turns_into_a_mark() {
        let text = format!("{RA}.{KA}iA");
        assert_eq!(shape(&[b"rphf"], &text), format!("i{KA}Ar"));
        assert_eq!(shape(&[b"none"], &text), format!("{RA}.i{KA}A"));
        // The signs at the end stay behind it.
        let text = format!("{RA}.{KA}n");
        assert_eq!(shape(&[b"rphf"], &text), format!("{KA}rn"));
        // Alone it is a letter.
        assert_eq!(shape(&[b"rphf"], &format!("{RA}.")), format!("{RA}."));
        // Behind another letter it is a mark below it.
        let text = format!("{KA}.{RA}i");
        assert_eq!(shape(&[b"blwf"], &text), format!("i{KA}b"));
    }

    #[test]
    fn signs_without_a_letter_get_a_circle() {
        assert_eq!(shape(&[b"none"], "A"), "\u{25cc}A");
        assert_eq!(shape(&[b"none"], "i"), "i\u{25cc}");
        assert_eq!(shape(&[b"none"], &format!("{KA}A.")), format!("{KA}A."));
        assert_eq!(
            shape(&[b"none"], &format!("{KA}ni")),
            format!("{KA}ni\u{25cc}")
        );
    }
}
