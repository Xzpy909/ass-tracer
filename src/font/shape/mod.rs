//! Turning characters into glyphs with the rules that a font contains:
//! ligatures, connected letters, syllables, kerning and marks in their
//! places.

mod arabic;
mod characters;
mod gpos;
mod gsub;
mod hangul;
mod indic;
mod kern;
mod khmer;
mod lookup;
mod marks;
mod myanmar;
mod syllables;
mod table;
mod thai;
mod universal;

use super::{Font, Store};
use crate::unicode::{self, Mark};
use gpos::Position;
pub(super) use lookup::Lookups;
use syllables::{Place, Roles, Syllable};
use table::{ALWAYS, Buffer, Gdef, JOINER, Layout, MARKED, NON_JOINER, RANDOM};

/// About how many nanoseconds a piece of text takes, and each character,
/// without the rules of the font.
const TEXT: usize = 2000;
const CHARACTER: usize = 1000;

/// How to shape a piece of text.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Options {
    /// Whether the text is read from right to left.
    pub(crate) right_to_left: bool,
    /// The four letter code of the script in lowercase.
    pub(crate) script: [u8; 4],
    /// Whether to form ligatures that are only there for their looks.
    pub(crate) ligatures: bool,
    pub(crate) kerning: bool,
    /// Whether this is vertical text, in which most letters lie on their side.
    pub(crate) vertical: bool,
}

/// Whether a character lies on its side in vertical text. Those that are
/// common in Europe do not.
pub(crate) fn lies_down(c: char) -> bool {
    c >= '\u{2f1}'
}

/// A glyph and where it goes. Measures are in font units, with y upwards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placed {
    /// Empty space has no glyph.
    pub(crate) glyph: Option<u16>,
    /// The index of the character that it belongs to.
    pub(crate) cluster: usize,
    pub(crate) advance: f64,
    /// How far it is drawn from where it would normally be.
    pub(crate) x: f64,
    pub(crate) y: f64,
}

/// A character, and later the glyph for it, while rules are being applied.
#[derive(Clone, Debug)]
struct Glyph {
    c: char,
    id: u16,
    cluster: usize,
    /// The width of a space that the font does not have.
    space: Option<f64>,
    hidden: Hidden,
    /// The features that are applied to it, as bits.
    features: u32,
    kind: Kind,
    mark_class: u16,
    /// Where it belongs among other marks, see [`unicode::mark_order`].
    order: u8,
    /// Which ligature it is, or which one it sits on, and at which part. Zero
    /// is none.
    ligature: u32,
    component: usize,
    /// How many letters a ligature consists of.
    parts: usize,
    is_replaced: bool,
    is_ligated: bool,
    is_multiplied: bool,
    // For scripts with syllables: which one it is in, what it does there, and
    // where it goes.
    syllable: Syllable,
    role: Roles,
    place: Place,
}

/// Characters that cannot be seen, and what they do to the rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hidden {
    /// It can be seen.
    No,
    /// Rules skip it.
    Yes,
    // Only some rules skip the zero width joiner and non-joiner.
    Joiner,
    NonJoiner,
    /// No rule skips it.
    Kept,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Other,
    Base,
    Ligature,
    Mark,
}

impl Glyph {
    fn new(c: char, cluster: usize) -> Self {
        let hidden = match c {
            '\u{200c}' => Hidden::NonJoiner,
            '\u{200d}' => Hidden::Joiner,
            '\u{34f}' | '\u{180b}'..='\u{180d}' | '\u{180f}' | '\u{e0020}'..='\u{e007f}' => {
                Hidden::Kept
            }
            c if unicode::is_invisible(c) => Hidden::Yes,
            _ => Hidden::No,
        };
        let is_mark = unicode::mark(c) == Mark::NonSpacing && hidden == Hidden::No;
        Self {
            c,
            id: 0,
            cluster,
            space: None,
            hidden,
            features: ALWAYS,
            kind: if is_mark { Kind::Mark } else { Kind::Base },
            mark_class: 0,
            order: unicode::mark_order(c),
            ligature: 0,
            component: 0,
            parts: 1,
            is_replaced: false,
            is_ligated: false,
            is_multiplied: false,
            syllable: Syllable::default(),
            role: 0,
            place: Place::End,
        }
    }

    /// Turns it into another character that takes its place.
    fn become_character(&mut self, c: char) {
        let features = self.features;
        *self = Self::new(c, self.cluster);
        self.features = features;
    }
}

/// Scripts that have the same rules about when to do what.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Engine {
    Plain,
    Arabic,
    Hangul,
    Hebrew,
    Thai,
    Indic,
    Khmer,
    Myanmar,
    /// For all other scripts with syllables.
    Universal,
}

/// The scripts for the last of them.
const UNIVERSAL: [&[u8; 4]; 84] = [
    b"adlm", b"ahom", b"bali", b"batk", b"bhks", b"brah", b"bugi", b"buhd", b"cakm", b"cham",
    b"chrs", b"cpmn", b"diak", b"dogr", b"dupl", b"egyp", b"elym", b"gara", b"gong", b"gonm",
    b"gran", b"gukh", b"hano", b"hmng", b"hmnp", b"java", b"kali", b"kawi", b"khar", b"khoj",
    b"kits", b"krai", b"kthi", b"lana", b"lepc", b"limb", b"mahj", b"maka", b"mand", b"mani",
    b"marc", b"medf", b"modi", b"mong", b"mtei", b"mult", b"nagm", b"nand", b"newa", b"nkoo",
    b"onao", b"ougr", b"phag", b"phlp", b"plrd", b"rjng", b"rohg", b"saur", b"shrd", b"sidd",
    b"sind", b"sinh", b"sogd", b"sogo", b"soyo", b"sund", b"sunu", b"sylo", b"tagb", b"takr",
    b"tale", b"tavt", b"tfng", b"tglg", b"tibt", b"tirh", b"tnsa", b"todr", b"toto", b"tutg",
    b"vith", b"wcho", b"yezi", b"zanb",
];

impl Engine {
    /// The rules of the font are for a script that can be another one than
    /// that of the text.
    fn new(script: [u8; 4], rules: Option<[u8; 4]>) -> Self {
        // Fonts that do not know about a script expect nothing special.
        let is_general = rules == Some(*b"DFLT");
        let is_known = !is_general && rules != Some(*b"latn");
        match &script {
            b"arab" => Self::Arabic,
            b"syrc" if !is_general => Self::Arabic,
            b"hang" => Self::Hangul,
            b"hebr" => Self::Hebrew,
            b"thai" | b"laoo" => Self::Thai,
            b"khmr" => Self::Khmer,
            b"mymr" if is_known && rules != Some(*b"mymr") => Self::Myanmar,
            b"syrc" | b"mymr" => Self::Plain,
            _ if !is_known => Self::Plain,
            b"beng" | b"deva" | b"gujr" | b"guru" | b"knda" | b"mlym" | b"orya" | b"taml"
            | b"telu" => match rules {
                Some([.., b'3']) => Self::Universal,
                _ => Self::Indic,
            },
            script if UNIVERSAL.contains(&script) => Self::Universal,
            _ => Self::Plain,
        }
    }

    /// The parts of a character that fonts expect for this script.
    fn decomposed(self, c: char) -> Option<(char, char)> {
        match (self, c) {
            // These have glyphs of their own.
            (Self::Indic, '\u{931}' | '\u{9dc}' | '\u{9dd}' | '\u{b94}') => None,
            // The left part looks like another vowel. The right one has no
            // character, so the whole one is used.
            (Self::Khmer, '\u{17be}'..='\u{17c0}' | '\u{17c4}' | '\u{17c5}') => {
                Some(('\u{17c1}', c))
            }
            _ => unicode::decomposed(c),
        }
    }

    /// The single character that means the same as two.
    fn composed(self, a: char, b: char) -> Option<char> {
        let has_syllables = matches!(self, Self::Indic | Self::Khmer | Self::Universal);
        match (a, b) {
            // Vowels on two sides of a letter are needed in parts.
            _ if has_syllables && unicode::is_mark(a) => None,
            ('\u{9af}', '\u{9bc}') if self == Self::Indic => Some('\u{9df}'),
            _ => unicode::composed(a, b),
        }
    }
}

/// Names of features, and how to apply them.
type Features<'a> = (u8, &'a [&'a [u8; 4]]);

/// The same for a single one.
type Feature = (u8, [u8; 4]);

impl Options {
    /// The features that come before all others.
    fn first_features(self) -> [Features<'static>; 3] {
        let general: &[&[u8; 4]] = if self.right_to_left {
            &[b"rtla"]
        } else {
            &[b"ltra", b"ltrm"]
        };
        [
            (0, general),
            (MARKED, &[b"rtlm", b"frac", b"numr", b"dnom"]),
            (RANDOM, &[b"rand"]),
        ]
    }

    /// The features that come after all others. Fonts not only place glyphs
    /// with those that are meant for that, but some also choose them.
    fn last_features(self, engine: Engine) -> [Features<'static>; 4] {
        let ligatures: &[&[u8; 4]] = match engine {
            // In this script, all of these are required.
            Engine::Khmer => &[b"clig"],
            _ if !self.ligatures => &[],
            Engine::Indic => &[b"clig"],
            _ => &[b"liga", b"clig"],
        };
        let places: &[&[u8; 4]] = if self.kerning {
            &[b"abvm", b"blwm", b"curs", b"dist", b"kern"]
        } else {
            &[b"abvm", b"blwm", b"curs", b"dist"]
        };
        let flags = if engine == Engine::Arabic { JOINER } else { 0 };
        let vertical: &[&[u8; 4]] = if self.vertical {
            &[b"vert", b"vkna"]
        } else {
            &[]
        };
        [
            (flags, ligatures),
            (0, places),
            (0, vertical),
            (JOINER | NON_JOINER, &[b"mark", b"mkmk"]),
        ]
    }
}

impl Font {
    /// Chooses and places the glyphs for characters, in the order in which
    /// they are read. The text around them only matters for letters that
    /// connect.
    ///
    /// `left` is about how many nanoseconds it may take. It gets lower. If it
    /// is not enough, rules are left out, and in the end everything.
    pub(crate) fn shape(
        &self,
        before: &[char],
        text: &[char],
        after: &[char],
        options: Options,
        left: &mut usize,
    ) -> Vec<Placed> {
        let effort = TEXT + CHARACTER * text.len();
        if *left < effort {
            *left = 0;
            return Vec::new();
        }
        *left -= effort;
        let table = |tag| self.table(tag).unwrap_or_default();
        let [gsub, gpos] = &self.lookups;
        let (script, place) = (options.script, &self.place);
        let count = text.len();
        let mut rules = Layout::new(table(b"GSUB"), gsub, false, script, place, count, *left);
        let changes = self.changes(Store::Places).filter(|_| !place.is_empty());
        let mut places = Layout::new(table(b"GPOS"), gpos, true, script, place, count, *left)
            .with_changes(changes);
        let engine = Engine::new(options.script, rules.script);
        let first = options.first_features();
        // The rules are for the direction in which a script is normally
        // written, so other text is turned around. Numbers have only one.
        let is_mirrored = options.right_to_left;
        let is_letter = |c: &char| c.is_alphabetic() && !unicode::is_mark(*c);
        let is_number = !options.right_to_left
            && text.iter().any(|c| c.is_numeric())
            && !text.iter().any(is_letter);
        let turns = !is_number
            && unicode::is_right_to_left(options.script)
                .is_some_and(|right_to_left| right_to_left != options.right_to_left);
        let options = Options {
            right_to_left: options.right_to_left != turns,
            ..options
        };
        let mut glyphs = characters::letters(text);
        if turns {
            characters::reverse(&mut glyphs);
        }
        let glyphs = self.glyphs(glyphs, engine, options, is_mirrored, [&rules, &places]);
        let mut buffer = Buffer::new(glyphs, Gdef::new(table(b"GDEF")));
        // Some fonts have other glyphs for some forms of a variable font.
        rules.stage(&mut buffer, &[(0, &[b"rvrn"])]);
        let last = options.last_features(engine);
        match engine {
            Engine::Plain | Engine::Hebrew | Engine::Thai => {
                let general = (0, &[b"ccmp", b"locl", b"rlig", b"calt", b"rclt"][..]);
                rules.stage(&mut buffer, &[&first[..], &[general], &last].concat());
            }
            Engine::Hangul => {
                let jamo = (MARKED, &[b"ljmo", b"vjmo", b"tjmo"][..]);
                let general = (0, &[b"ccmp", b"locl", b"rlig", b"rclt"][..]);
                rules.stage(&mut buffer, &[&first[..], &[jamo, general], &last].concat());
            }
            _ => {
                rules.stage(&mut buffer, &first);
                match engine {
                    Engine::Arabic => {
                        arabic::connect(&mut buffer.glyphs, before, after);
                        arabic::replace(self, &mut rules, &mut buffer, options);
                    }
                    Engine::Indic => indic::replace(self, &mut rules, &mut buffer, options),
                    Engine::Khmer => khmer::replace(self, &mut rules, &mut buffer, options),
                    Engine::Myanmar => myanmar::replace(self, &mut rules, &mut buffer, options),
                    _ => {
                        arabic::connect(&mut buffer.glyphs, before, after);
                        universal::replace(self, &mut rules, &mut buffer, options);
                    }
                }
            }
        }
        // The marks of Hebrew only fit if the font knows about the script.
        let has_places = self.table(b"GPOS").is_some()
            && (engine != Engine::Hebrew || places.script == Some(*b"hebr"));
        let with_places = has_places.then_some((&mut places, &rules.used[..]));
        self.place(&mut buffer, engine, options, with_places);
        *left = left.saturating_sub(rules.effort() + places.effort());
        let glyphs = buffer.glyphs.iter().zip(&buffer.positions);
        let mut placed: Vec<Placed> = glyphs
            .map(|(glyph, position)| Placed {
                glyph: (glyph.space.is_none() && glyph.hidden == Hidden::No).then_some(glyph.id),
                cluster: glyph.cluster,
                advance: position.advance,
                x: position.x,
                y: position.y,
            })
            .collect();
        if turns {
            placed.reverse();
        }
        placed
    }

    /// The glyphs before any rules are applied.
    fn glyphs(
        &self,
        mut glyphs: Vec<Glyph>,
        engine: Engine,
        options: Options,
        is_mirrored: bool,
        [rules, places]: [&Layout; 2],
    ) -> Vec<Glyph> {
        match engine {
            Engine::Indic | Engine::Universal => characters::separate_vowels(&mut glyphs),
            Engine::Thai => {
                thai::split_vowels(&mut glyphs);
                if rules.script != Some(*b"thai") {
                    self.choose_thai_shapes(&mut glyphs);
                }
            }
            Engine::Hangul => glyphs = self.join_hangul(glyphs),
            _ => {}
        }
        characters::mark_fractions(&mut glyphs, options.right_to_left);
        if is_mirrored {
            for glyph in &mut glyphs {
                let mirrored = unicode::mirrored(glyph.c);
                match mirrored.filter(|c| self.glyph(*c).is_some()) {
                    Some(c) => glyph.become_character(c),
                    None => glyph.features |= table::bit(b"rtlm"),
                }
            }
        }
        let mut glyphs = self.normalize(glyphs, engine, places.has(b"mark"));
        // Variants of characters have their glyphs already.
        for glyph in glyphs.iter_mut().filter(|glyph| glyph.id == 0) {
            let id = self.glyph(glyph.c).or_else(|| {
                glyph.space = self.space_width(glyph.c);
                match glyph.c {
                    _ if glyph.space.is_some() => self.glyph(' '),
                    // The one that does not allow a line to break.
                    '\u{2011}' => self.glyph('\u{2010}'),
                    _ => None,
                }
            });
            glyph.id = id.unwrap_or(0);
        }
        glyphs
    }

    /// Finds out where the glyphs go. The font can have rules for that, which
    /// belong to the features that were used.
    fn place(
        &self,
        buffer: &mut Buffer,
        engine: Engine,
        options: Options,
        rules: Option<(&mut Layout, &[Feature])>,
    ) {
        for glyph in &buffer.glyphs {
            let lies_down = options.vertical && lies_down(glyph.c) && !glyph.is_replaced;
            let advance = match glyph.space {
                Some(space) => space,
                None if lies_down => self.rounded(self.height(glyph.id)),
                None => self.advance(glyph.id),
            };
            buffer.positions.push(Position::new(advance));
        }
        // Without rules, marks hang over the letter before them.
        let shifts = rules.is_none() && !options.right_to_left;
        if matches!(engine, Engine::Myanmar | Engine::Universal) {
            marks::remove_widths(buffer, shifts);
        }
        let is_placed = rules.is_some();
        let mut is_kerned = false;
        if let Some((rules, features)) = rules {
            rules.position(buffer, options, features);
            is_kerned = rules.has(b"kern");
        }
        if options.kerning
            && !is_kerned
            && let Some(table) = self.table(b"kern")
        {
            kern::apply(table, buffer, options.right_to_left);
        }
        if matches!(
            engine,
            Engine::Plain | Engine::Arabic | Engine::Hebrew | Engine::Thai
        ) {
            marks::remove_widths(buffer, shifts);
        }
        for (glyph, position) in buffer.glyphs.iter().zip(&mut buffer.positions) {
            if glyph.hidden != Hidden::No {
                *position = Position::default();
            }
        }
        gpos::follow(&mut buffer.positions, options.right_to_left);
        if !is_placed && matches!(engine, Engine::Plain | Engine::Arabic | Engine::Hebrew) {
            self.place_marks(buffer, options.right_to_left);
        }
    }

    /// How wide a special space is that the font does not have.
    fn space_width(&self, c: char) -> Option<f64> {
        let size = self.units_per_em;
        let width_of = |c| self.glyph(c).map(|id| self.advance(id));
        let space = width_of(' ').unwrap_or(size / 4.0);
        Some(match c {
            ' ' | '\u{a0}' => width_of(' ')?,
            '\u{2001}' | '\u{2003}' | '\u{3000}' => size,
            '\u{2000}' | '\u{2002}' => size / 2.0,
            '\u{2004}' => size / 3.0,
            '\u{2005}' => size / 4.0,
            '\u{2009}' => size / 5.0,
            '\u{2006}' => size / 6.0,
            '\u{200a}' => size / 16.0,
            '\u{205f}' => size * 4.0 / 18.0,
            // As wide as a digit, and as a full stop.
            '\u{2007}' => ('0'..='9').find_map(width_of).unwrap_or(space),
            '\u{2008}' => width_of('.').or_else(|| width_of(',')).unwrap_or(space),
            '\u{202f}' => space / 2.0,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::sample::{Sample, coverage, rules, table, words};

    const LATIN: Options = Options {
        right_to_left: false,
        script: *b"latn",
        ligatures: true,
        kerning: true,
        vertical: false,
    };

    fn shape(font: &Sample, text: &str, options: Options) -> Vec<Placed> {
        let text: Vec<char> = text.chars().collect();
        font.font()
            .shape(&[], &text, &[], options, &mut { usize::MAX })
    }

    #[test]
    fn spaces_and_invisible_characters() {
        let font = Sample::new("a 1.\u{2010}")
            .with_box(' ', [0, 0, 0, 0], 250)
            .with_box('1', [0, 0, 500, 700], 500);
        let place = |text: &str| -> Vec<(Option<u16>, f64)> {
            let placed = shape(&font, text, LATIN).into_iter();
            placed
                .map(|placed| (placed.glyph, placed.advance))
                .collect()
        };
        // An em space, one as wide as a digit, and one that does not break.
        assert_eq!(place("\u{2003}\u{2007}"), [(None, 1000.0), (None, 500.0)]);
        assert_eq!(place(" \u{a0}"), [(Some(2), 250.0), (None, 250.0)]);
        // A hyphen that does not break either.
        assert_eq!(place("\u{2011}"), [(Some(5), 1000.0)]);
        assert_eq!(place("a\u{200b}a")[1], (None, 0.0));
        // Nothing is known about this one.
        assert_eq!(place("b"), [(Some(0), 1000.0)]);
    }

    #[test]
    fn brackets_are_mirrored() {
        let font = Sample::new("()\u{5d0}ab12");
        assert_eq!(font.shape("(\u{5d0})"), ")\u{5d0}(");
        let options = Options {
            right_to_left: true,
            ..LATIN
        };
        // The order in which they are read stays the same.
        let ids = |text: &str| -> Vec<u16> {
            let placed = shape(&font, text, options).into_iter();
            placed.filter_map(|placed| placed.glyph).collect()
        };
        assert_eq!(ids("(ab)"), [2, 4, 5, 1]);
    }

    #[test]
    fn some_rules_are_for_one_direction() {
        // From right to left, "a" has another glyph.
        let other = (1, 0, table![1, coverage(&[1]), 1]);
        let table = rules(b"latn", &[(b"rtla", &[0])], vec![other]);
        let font = Sample::new("abc").with(b"GSUB", table);
        let first = |right_to_left: bool| {
            let options = Options {
                right_to_left,
                ..LATIN
            };
            shape(&font, "a1", options)[0].glyph
        };
        assert_eq!([false, true].map(first), [Some(1), Some(2)]);
    }

    #[test]
    fn vertical_text() {
        // The font says how high its letters are, and has another glyph for
        // the long vowel sign.
        let mut vhea = vec![0; 34];
        vhea.extend(words(&[1]));
        let other = (1, 0, table![1, coverage(&[3]), 1]);
        let font = Sample::new("a\u{3042}\u{30fc}|")
            .with(b"vhea", vhea)
            .with(b"vmtx", words(&[1250, 0]))
            .with(b"GSUB", rules(b"kana", &[(b"vert", &[0])], vec![other]));
        let place = |text: &str, vertical: bool| -> Vec<(Option<u16>, f64)> {
            let options = Options {
                script: *b"kana",
                vertical,
                ..LATIN
            };
            let placed = shape(&font, text, options).into_iter();
            placed
                .map(|placed| (placed.glyph, placed.advance))
                .collect()
        };
        let text = "a\u{3042}\u{30fc}";
        let widths = [1, 2, 3].map(|id| (Some(id), 1000.0));
        assert_eq!(place(text, false), widths);
        let heights = [(Some(1), 1000.0), (Some(2), 1250.0), (Some(4), 1000.0)];
        assert_eq!(place(text, true), heights);
        assert!(!lies_down('a') && lies_down('\u{3042}'));
    }
}
