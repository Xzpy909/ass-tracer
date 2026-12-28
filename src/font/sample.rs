//! Small fonts for tests, and a way to write their tables.

use std::sync::Arc;

use super::Font;
use super::shape::{Options, Placed};
use crate::unicode;

/// Numbers below a limit that seem to have no order, but are always the same.
pub(super) fn random() -> impl FnMut(usize) -> usize {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    move |limit| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % limit as u64) as usize
    }
}

/// Numbers of two bytes each.
pub(super) fn words(values: &[i32]) -> Vec<u8> {
    let bytes = |value: &i32| (*value as u16).to_be_bytes();
    values.iter().flat_map(bytes).collect()
}

/// What a table consists of. Tables in tables come behind the numbers, which
/// have an offset instead.
pub(super) enum Field {
    Words(Vec<u8>),
    Table(Vec<u8>),
    /// The same with an offset of four bytes.
    FarTable(Vec<u8>),
}

impl From<i32> for Field {
    fn from(number: i32) -> Self {
        Self::Words(words(&[number]))
    }
}

impl From<&[i32]> for Field {
    fn from(numbers: &[i32]) -> Self {
        Self::Words(words(numbers))
    }
}

impl From<&[u8; 4]> for Field {
    fn from(tag: &[u8; 4]) -> Self {
        Self::Words(tag.to_vec())
    }
}

impl From<Vec<u8>> for Field {
    fn from(table: Vec<u8>) -> Self {
        Self::Table(table)
    }
}

pub(super) fn far(table: Vec<u8>) -> Field {
    Field::FarTable(table)
}

/// Writes a table with everything that is in it.
macro_rules! table {
    ($($field:expr),* $(,)?) => {
        $crate::font::sample::write(vec![$($field.into()),*])
    };
}
pub(super) use table;

pub(super) fn write(fields: Vec<Field>) -> Vec<u8> {
    let size = |field: &Field| match field {
        Field::Words(words) => words.len(),
        Field::Table(_) => 2,
        Field::FarTable(_) => 4,
    };
    let start: usize = fields.iter().map(size).sum();
    let (mut head, mut rest) = (Vec::new(), Vec::new());
    for field in fields {
        let offset = (start + rest.len()) as u32;
        match field {
            Field::Words(words) => head.extend(words),
            Field::Table(table) => {
                head.extend((offset as u16).to_be_bytes());
                rest.extend(table);
            }
            Field::FarTable(table) => {
                head.extend(offset.to_be_bytes());
                rest.extend(table);
            }
        }
    }
    head.extend(rest);
    head
}

/// A list of glyphs that a rule is about.
pub(super) fn coverage(glyphs: &[i32]) -> Vec<u8> {
    table![1, glyphs.len() as i32, glyphs]
}

/// A table with rules for one script. Its features have the numbers of their
/// lookups, which have a kind, flags and one subtable. Those that are only
/// about some marks use the first set of them.
pub(super) fn rules(
    script: &[u8; 4],
    features: &[(&[u8; 4], &[i32])],
    lookups: Vec<(i32, i32, Vec<u8>)>,
) -> Vec<u8> {
    let count = features.len() as i32;
    let numbers: Vec<i32> = (0..count).collect();
    let language = table![0, -1, count, &numbers[..]];
    let mut list: Vec<Field> = vec![count.into()];
    for (tag, lookups) in features {
        list.push((*tag).into());
        list.push(table![0, lookups.len() as i32, *lookups].into());
    }
    let mut all: Vec<Field> = vec![(lookups.len() as i32).into()];
    for (kind, flags, subtable) in lookups {
        all.push(table![kind, flags, 1, subtable, 0].into());
    }
    table![
        1,
        0,
        table![1, script, table![language, 0]],
        write(list),
        write(all)
    ]
}

/// A rule that puts one glyph in the place of several.
pub(super) fn ligature(parts: &[i32], new: i32) -> (i32, i32, Vec<u8>) {
    let rule = table![new, parts.len() as i32, &parts[1..]];
    (4, 0, table![1, coverage(&parts[..1]), 1, table![1, rule]])
}

/// A table with names. Each has the number of a platform, its own number, and
/// the text.
pub(super) fn names(list: &[(i32, i32, &str)]) -> Vec<u8> {
    let mut table = words(&[0, list.len() as i32, 6 + 12 * list.len() as i32]);
    let mut texts: Vec<u8> = Vec::new();
    for (platform, number, text) in list {
        let start = texts.len() as i32;
        if *platform == 1 {
            texts.extend(text.bytes());
        } else {
            texts.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        }
        let length = texts.len() as i32 - start;
        table.extend(words(&[*platform, 1, 0, *number, length, start]));
    }
    table.extend(texts);
    table
}

/// A font that has glyphs for some characters. The first one of them has the
/// number 1.
#[derive(Clone)]
pub(super) struct Sample {
    chars: Vec<char>,
    /// The left, bottom, right and top edge of each glyph, which is a box, and
    /// how much space it takes.
    boxes: Vec<([i32; 4], i32)>,
    tables: Vec<([u8; 4], Vec<u8>)>,
}

/// Reads a file without a limit.
pub(super) fn load(data: &[u8]) -> Vec<Font> {
    Font::load(data, &mut { usize::MAX }, &Arc::default())
}

impl Sample {
    pub(super) fn new(chars: &str) -> Self {
        let chars: Vec<char> = chars.chars().collect();
        Self {
            boxes: vec![([100, 0, 900, 700], 1000); chars.len()],
            chars,
            tables: Vec::new(),
        }
    }

    /// The same with another box for one character.
    pub(super) fn with_box(mut self, c: char, edges: [i32; 4], width: i32) -> Self {
        let index = self.id(c) as usize - 1;
        self.boxes[index] = (edges, width);
        self
    }

    /// The same with one more table, or with another one of this kind.
    pub(super) fn with(mut self, tag: &[u8; 4], table: Vec<u8>) -> Self {
        self.tables.insert(0, (*tag, table));
        self
    }

    /// The number of a glyph.
    pub(super) fn id(&self, c: char) -> i32 {
        let index = self.chars.iter().position(|other| *other == c);
        index.map_or(0, |index| index as i32 + 1)
    }

    /// The numbers of several.
    pub(super) fn ids(&self, text: &str) -> Vec<i32> {
        text.chars().map(|c| self.id(c)).collect()
    }

    pub(super) fn font(&self) -> Font {
        load(&self.data()).remove(0)
    }

    /// The whole file.
    pub(super) fn data(&self) -> Vec<u8> {
        let count = self.chars.len() as i32 + 1;
        let mut head = vec![0; 54];
        head[18..20].copy_from_slice(&words(&[1000]));
        head[36..44].copy_from_slice(&words(&[0, -200, 1000, 800]));
        let mut hhea = vec![0; 36];
        hhea[4..8].copy_from_slice(&words(&[800, -200]));
        hhea[34..36].copy_from_slice(&words(&[count]));

        // The first glyph is empty.
        let (mut glyf, mut loca) = (Vec::new(), words(&[0, 0]));
        let mut hmtx = words(&[1000, 0]);
        for ([left, bottom, right, top], width) in &self.boxes {
            glyf.extend(words(&[1, *left, *bottom, *right, *top, 3, 0]));
            glyf.extend([1; 4]);
            let (width_of_box, height) = (right - left, top - bottom);
            glyf.extend(words(&[*left, 0, width_of_box, 0]));
            glyf.extend(words(&[*bottom, height, 0, -height]));
            loca.extend(words(&[glyf.len() as i32 / 2]));
            hmtx.extend(words(&[*width, *left]));
        }

        let mut chars: Vec<char> = self.chars.clone();
        chars.sort_unstable();
        let mut cmap = words(&[0, 1, 3, 10, 0, 12, 12, 0, 0, 0, 0, 0, 0, count - 1]);
        for c in chars {
            let c = u32::from(c).to_be_bytes();
            cmap.extend([c, c].concat());
            cmap.extend(words(&[
                0,
                self.id(char::from_u32(u32::from_be_bytes(c)).unwrap()),
            ]));
        }

        let mut tables = self.tables.clone();
        tables.extend([
            (*b"cmap", cmap),
            (*b"glyf", glyf),
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"hmtx", hmtx),
            (*b"loca", loca),
            (*b"maxp", words(&[0, 0, count])),
        ]);
        let mut file = words(&[1, 0, tables.len() as i32, 0, 0, 0]);
        let mut at = (file.len() + 16 * tables.len()) as u32;
        for (tag, table) in &tables {
            file.extend(tag);
            file.extend([0; 4]);
            file.extend(at.to_be_bytes());
            file.extend((table.len() as u32).to_be_bytes());
            at += table.len() as u32;
        }
        file.extend(tables.into_iter().flat_map(|(_, table)| table));
        file
    }

    /// Chooses and places the glyphs for a text in one script. It is read in
    /// the direction in which that is normally written.
    pub(super) fn place(&self, text: &str) -> Vec<Placed> {
        let chars: Vec<char> = text.chars().collect();
        let mut scripts = chars.iter().map(|c| unicode::script(*c));
        let script = scripts.find(|script| !matches!(script, b"zyyy" | b"zinh"));
        let script = script.unwrap_or(*b"latn");
        let options = Options {
            right_to_left: unicode::is_right_to_left(script) == Some(true),
            script,
            ligatures: true,
            kerning: true,
            vertical: false,
        };
        self.font()
            .shape(&[], &chars, &[], options, &mut { usize::MAX })
    }

    /// The characters of the glyphs that are chosen for a text. Those that the
    /// font does not have are question marks.
    pub(super) fn shape(&self, text: &str) -> String {
        let glyphs = self
            .place(text)
            .into_iter()
            .filter_map(|placed| placed.glyph);
        let char = |glyph: u16| match glyph {
            0 => '?',
            glyph => self.chars[usize::from(glyph) - 1],
        };
        glyphs.map(char).collect()
    }
}
