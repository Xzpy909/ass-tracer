//! Arabic, Syriac and other scripts whose letters connect.

use super::gsub::join;
use super::table::{Buffer, JOINER, Layout, MARKED, bit};
use super::{Engine, Font, Glyph, Hidden, Kind, Options};
use crate::unicode::{self, Joining};

/// The shapes of letters, in the order in which they are applied. The ones
/// with numbers are for the letter alaph of Syriac.
const SHAPES: [&[u8; 4]; 7] = [
    b"isol", b"fina", b"fin2", b"fin3", b"medi", b"med2", b"init",
];

/// The same in the order that [`unicode::arabic_shape`] has.
const OLD_SHAPES: [&[u8; 4]; 4] = [b"isol", b"fina", b"init", b"medi"];

/// What a letter has to know about the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Last {
    /// It is not one that connects.
    Other,
    /// It does not connect to the next one.
    Closed,
    /// It does, but not to the one before it.
    Open,
    /// It does on both sides.
    OpenConnected,
    // Letters of Syriac. The first alaph is connected to the one before it.
    ConnectedAlaph,
    LooseAlaph,
    Dalath,
}

type Shape = &'static [u8; 4];

/// Finds the shape of a letter, and a new one for the letter before it.
fn choose(last: Last, c: char) -> (Option<Shape>, Option<Shape>, Last) {
    let connects_on = match unicode::joining(c) {
        Joining::None | Joining::Transparent => return (None, None, Last::Other),
        Joining::Left => return (None, Some(b"isol"), Last::Open),
        Joining::Right => false,
        Joining::Dual | Joining::Causing => true,
    };
    let is_connected = matches!(last, Last::Open | Last::OpenConnected);
    let new_shape: Option<Shape> = match last {
        Last::Open => Some(b"init"),
        Last::OpenConnected => Some(b"medi"),
        Last::ConnectedAlaph => Some(b"med2"),
        // It is not at the end of the word after all.
        Last::LooseAlaph => Some(b"isol"),
        Last::Other | Last::Closed | Last::Dalath => None,
    };
    let is_alaph = c == '\u{710}';
    let shape: Shape = match last {
        _ if is_connected => b"fina",
        Last::Dalath if is_alaph => b"fin3",
        Last::Other => b"isol",
        _ if is_alaph => b"fin2",
        _ => b"isol",
    };
    let next = match c {
        '\u{710}' if is_connected => Last::ConnectedAlaph,
        '\u{710}' if last != Last::Other => Last::LooseAlaph,
        // Dalath and rish.
        '\u{715}' | '\u{716}' | '\u{72a}' | '\u{72f}' => Last::Dalath,
        _ if !connects_on => Last::Closed,
        _ if is_connected => Last::OpenConnected,
        _ => Last::Open,
    };
    (new_shape, Some(shape), next)
}

/// Marks letters with the feature for the shape that they have between their
/// neighbours.
pub(super) fn connect(glyphs: &mut [Glyph], before: &[char], after: &[char]) {
    let is_seen = |c: &char| unicode::joining(*c) != Joining::Transparent;
    let mut last = Last::Other;
    if let Some(c) = before.iter().copied().rfind(is_seen) {
        last = choose(last, c).2;
    }
    let mut shapes: Vec<Option<Shape>> = vec![None; glyphs.len()];
    let mut letter = None;
    let after = after.iter().copied().find(is_seen);
    let text = glyphs.iter().map(|glyph| glyph.c).enumerate();
    for (i, c) in text.chain(after.map(|c| (glyphs.len(), c))) {
        if !is_seen(&c) {
            continue;
        }
        let (new_shape, shape, next) = choose(last, c);
        if new_shape.is_some()
            && let Some(letter) = letter
        {
            shapes[letter] = new_shape;
        }
        if let Some(place) = shapes.get_mut(i) {
            *place = shape;
        }
        (letter, last) = (Some(i), next);
    }
    for i in 0..glyphs.len() {
        // The variants of Mongolian letters are chosen by characters after
        // them, which need the same feature.
        if i > 0 && matches!(glyphs[i].c, '\u{180b}'..='\u{180d}' | '\u{180f}') {
            shapes[i] = shapes[i - 1];
        }
        if let Some(shape) = shapes[i] {
            glyphs[i].features |= bit(shape);
        }
    }
}

/// Moves marks that are part of a letter, such as hamza, in front of others.
pub(super) fn order_marks(marks: &mut [Glyph]) {
    let is_part = |c: char| {
        matches!(
            c,
            '\u{654}'
                | '\u{655}'
                | '\u{658}'
                | '\u{6dc}'
                | '\u{6e3}'
                | '\u{6e7}'
                | '\u{6e8}'
                | '\u{8ca}'
                | '\u{8cb}'
                | '\u{8cd}'..='\u{8cf}' | '\u{8d3}' | '\u{8f3}'
        )
    };
    let mut start = 0;
    // Those below come first, then those above. Their new numbers are smaller
    // than those of all vowels.
    for (order, new_order) in [(220, 25), (230, 26)] {
        let Some(first) = marks.iter().position(|mark| mark.order >= order) else {
            break;
        };
        let is_wanted = |mark: &&Glyph| mark.order == order && is_part(mark.c);
        let count = marks[first..].iter().take_while(is_wanted).count();
        marks[start..first + count].rotate_right(count);
        for mark in &mut marks[start..start + count] {
            mark.order = new_order;
        }
        start += count;
    }
}

pub(super) fn replace(font: &Font, rules: &mut Layout, buffer: &mut Buffer, options: Options) {
    rules.stage(buffer, &[(JOINER, &[b"ccmp", b"locl"])]);
    for shape in SHAPES {
        rules.stage(buffer, &[(MARKED | JOINER, &[shape])]);
    }
    // In the script of Syriac, required ligatures belong to the last step.
    let is_arabic = options.script == *b"arab";
    let mut last: Vec<&[u8; 4]> = vec![b"rlig"];
    if is_arabic {
        rules.stage(buffer, &[(JOINER, &last)]);
        last.clear();
        if OLD_SHAPES.iter().all(|shape| !rules.has(shape)) {
            use_characters(font, buffer);
        }
    }
    last.push(b"calt");
    if !rules.has(b"rclt") {
        rules.stage(buffer, &[(JOINER, &last)]);
        last.clear();
    }
    last.extend([b"rclt", b"mset"]);
    let features = options.last_features(Engine::Arabic);
    rules.stage(buffer, &[&[(JOINER, &last[..])], &features[..]].concat());
}

/// Old fonts do not have rules, but characters for all shapes and ligatures.
fn use_characters(font: &Font, buffer: &mut Buffer) {
    for i in 0..buffer.glyphs.len() {
        let glyph = &buffer.glyphs[i];
        let shape = OLD_SHAPES
            .iter()
            .position(|shape| glyph.features & bit(shape) != 0)
            .and_then(|shape| unicode::arabic_shape(glyph.c, shape));
        if let Some(c) = shape
            && let Some(id) = font.glyph(c)
        {
            buffer.replace(i, id, Kind::Base);
            buffer.glyphs[i].c = c;
        }
    }
    use_ligatures(font, buffer, 3, false, |parts| match parts {
        // Lam, meem and hah, or jeem at the end, and the last three letters
        // of a common word. The last two are private characters.
        ['\u{fedf}', '\u{fee4}', '\u{fea4}'] => Some('\u{fd88}'),
        ['\u{fedf}', '\u{fee4}', '\u{fea0}'] => Some('\u{f211}'),
        ['\u{fedf}', '\u{fee0}', '\u{feea}'] => Some('\u{f201}'),
        _ => None,
    });
    use_ligatures(font, buffer, 2, false, |parts| match parts {
        [first, second] => unicode::arabic_ligature(*first, *second),
        _ => None,
    });
    // Shadda and the vowels above it.
    use_ligatures(font, buffer, 2, true, |parts| match parts {
        ['\u{651}', '\u{64b}'] => Some('\u{f2ee}'),
        ['\u{651}', '\u{64c}'] => Some('\u{fc5e}'),
        ['\u{651}', '\u{64e}'] => Some('\u{fc60}'),
        ['\u{651}', '\u{64f}'] => Some('\u{fc61}'),
        ['\u{651}', '\u{650}'] => Some('\u{fc62}'),
        _ => None,
    });
}

/// Puts single characters in the place of several. Marks between letters are
/// skipped if they are not what is looked for.
fn use_ligatures(
    font: &Font,
    buffer: &mut Buffer,
    count: usize,
    are_marks: bool,
    find: impl Fn(&[char]) -> Option<char>,
) {
    let mut i = 0;
    while i < buffer.glyphs.len() {
        let is_seen =
            |glyph: &Glyph| glyph.hidden == Hidden::No && (are_marks || glyph.kind != Kind::Mark);
        let places = (i..buffer.glyphs.len()).filter(|i| is_seen(&buffer.glyphs[*i]));
        let places: Vec<usize> = places.take(count).collect();
        let parts: Vec<char> = places.iter().map(|i| buffer.glyphs[*i].c).collect();
        if places.first() == Some(&i)
            && let Some(c) = find(&parts)
            && let Some(id) = font.glyph(c)
        {
            join(buffer, i, &places[1..], id);
            // Marks have to stay marks to find their places.
            if !are_marks {
                buffer.glyphs[i].c = c;
            }
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::sample::{Sample, coverage, ligature, rules, table};

    fn shapes(before: &str, text: &str, after: &str) -> Vec<&'static str> {
        let chars = |s: &str| s.chars().collect::<Vec<char>>();
        let mut glyphs: Vec<Glyph> = text.chars().map(|c| Glyph::new(c, 0)).collect();
        connect(&mut glyphs, &chars(before), &chars(after));
        let name = |glyph: &Glyph| {
            let shape = SHAPES.iter().find(|shape| glyph.features & bit(shape) != 0);
            shape.map_or("", |shape| std::str::from_utf8(*shape).unwrap())
        };
        glyphs.iter().map(name).collect()
    }

    #[test]
    fn letters_connect() {
        // Beh connects on both sides, alef only to what is before it.
        assert_eq!(shapes("", "\u{628}", ""), ["isol"]);
        assert_eq!(
            shapes("", "\u{628}\u{628}\u{627}\u{628}", ""),
            ["init", "medi", "fina", "isol"]
        );
        // Marks do not get in the way.
        assert_eq!(
            shapes("", "\u{628}\u{64e}\u{628} a", ""),
            ["init", "", "fina", "", ""]
        );
        assert_eq!(shapes("\u{628}", "\u{628}", "\u{628}"), ["medi"]);
        // Characters that connect, or prevent it.
        assert_eq!(shapes("", "\u{628}\u{200d}", ""), ["init", "fina"]);
        assert_eq!(
            shapes("", "\u{628}\u{200c}\u{628}", ""),
            ["isol", "", "isol"]
        );
    }

    #[test]
    fn alaph_has_more_shapes() {
        // After beth it is connected.
        assert_eq!(shapes("", "\u{712}\u{710}", ""), ["init", "fina"]);
        assert_eq!(
            shapes("", "\u{712}\u{710}\u{712}", ""),
            ["init", "med2", "isol"]
        );
        // After zain and dalath it is not. The shape is for the end of words.
        assert_eq!(shapes("", "\u{719}\u{710}", ""), ["isol", "fin2"]);
        assert_eq!(shapes("", "\u{715}\u{710}", ""), ["isol", "fin3"]);
        assert_eq!(
            shapes("", "\u{715}\u{710}\u{712}", ""),
            ["isol", "isol", "isol"]
        );
        assert_eq!(shapes("", "\u{710}", ""), ["isol"]);
    }

    #[test]
    fn some_marks_come_first() {
        let order = |marks: &str| {
            let mut marks: Vec<Glyph> = marks.chars().map(|c| Glyph::new(c, 0)).collect();
            marks.sort_by_key(|mark| mark.order);
            order_marks(&mut marks);
            marks.iter().map(|mark| mark.c).collect::<String>()
        };
        // Fatha and hamza above.
        assert_eq!(order("\u{64e}\u{654}"), "\u{654}\u{64e}");
        // Shadda, kasra, hamza below and maddah.
        assert_eq!(
            order("\u{651}\u{650}\u{655}\u{653}"),
            "\u{655}\u{651}\u{650}\u{653}"
        );
    }
    #[test]
    fn fonts_have_rules_for_shapes() {
        // The letter beh, and its shapes with the names of the features.
        let font = Sample::new("\u{628}sbme\u{64e}L");
        let shape = |new: char| (1, 0, table![2, coverage(&[1]), 1, font.id(new)]);
        let mut lookups = ['s', 'b', 'm', 'e'].map(shape).to_vec();
        let (kind, _, both) = ligature(&font.ids("be"), font.id('L'));
        lookups.push((kind, 8, both));
        let features: [(&[u8; 4], &[i32]); 5] = [
            (b"isol", &[0]),
            (b"init", &[1]),
            (b"medi", &[2]),
            (b"fina", &[3]),
            (b"rlig", &[4]),
        ];
        let table = rules(b"arab", &features, lookups);
        let font = font.clone().with(b"GSUB", table);
        assert_eq!(font.shape("\u{628}"), "s");
        assert_eq!(font.shape("\u{628}\u{628}\u{628}"), "bme");
        // Two of them are one glyph, whatever is in between.
        assert_eq!(font.shape("\u{628}\u{64e}\u{628}"), "L\u{64e}");
    }

    #[test]
    fn old_fonts_have_characters_for_shapes() {
        // Beh, lam and alef, and what Unicode has for their shapes.
        let chars =
            "\u{628}\u{644}\u{627}\u{fe91}\u{fe92}\u{fe90}\u{fedf}\u{fee0}\u{fe8e}\u{fefb}\u{fefc}";
        let font = Sample::new(chars);
        let beh = "\u{628}";
        assert_eq!(font.shape(beh), beh);
        assert_eq!(font.shape(&beh.repeat(3)), "\u{fe91}\u{fe92}\u{fe90}");
        // Lam and alef are always written together.
        assert_eq!(font.shape("\u{644}\u{627}"), "\u{fefb}");
        assert_eq!(font.shape("\u{628}\u{644}\u{627}"), "\u{fe91}\u{fefc}");
    }
}
