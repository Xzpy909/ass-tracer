//! Reading TrueType and OpenType fonts.
//!
//! Fonts come from untrusted files, so every read is checked. What is missing
//! or broken gives `None` or an empty glyph.

mod cff;
mod glyf;
mod reader;
mod set;
mod shape;

use std::cmp::Ordering;
use std::ops::RangeInclusive;
use std::sync::{Arc, OnceLock};

use crate::drawing::Point;
use crate::path::{Bounds, Path};
use cff::Cff;
use reader::{i16_at, slice, u16_at, u32_at};
pub(crate) use set::{FontSet, Wanted};
use shape::Lookups;
pub(crate) use shape::{Options, Placed};

/// Limits for broken or hostile fonts.
const MAX_NAMES: u16 = 4096;
const MAX_NAME_LENGTH: usize = 1024;

/// The height in pixels at which the original renderer loads fonts. It rounds
/// the widths of letters to whole pixels at that size.
const LOADED_HEIGHT: f64 = 256.0;

/// The slope that stands in for a missing italic font.
pub(crate) const SLANT: f64 = 0.2125;

/// How many outlines are kept together.
const CHUNK: usize = 64;

/// The shape of a glyph in font units, with y upwards.
#[derive(Debug, Default)]
pub(crate) struct Outline {
    pub(crate) path: Path,
    pub(crate) bounds: Option<Bounds>,
    /// The same if it is slanted by [`SLANT`].
    pub(crate) slanted: Option<Bounds>,
}

/// Outlines that were read before, by glyph.
type Chunk = [OnceLock<Arc<Outline>>; CHUNK];

/// One typeface of a font file. Measures are in font units, with y upwards.
#[derive(Debug)]
pub(crate) struct Font {
    data: Arc<[u8]>,
    tables: Vec<([u8; 4], usize, usize)>,
    /// Family names, then full names and the PostScript name, in lowercase.
    families: Vec<String>,
    full_names: Vec<String>,
    pub(crate) weight: u16,
    pub(crate) italic: bool,
    pub(crate) units_per_em: f64,
    /// Height above and below the baseline, both normally positive.
    pub(crate) ascent: f64,
    pub(crate) descent: f64,
    /// Middle and thickness of the line, if the font has one.
    pub(crate) underline: Option<(f64, f64)>,
    pub(crate) strike_out: Option<(f64, f64)>,
    glyph_count: u16,
    advance_count: usize,
    long_offsets: bool,
    cmap: Option<(usize, bool)>,
    cff: Option<Cff>,
    outlines: Vec<OnceLock<Box<Chunk>>>,
    /// The rules of `GSUB` and `GPOS`.
    lookups: [Lookups; 2],
}

impl Font {
    /// Reads all typefaces of a file, which can be a collection.
    pub(crate) fn load(data: &[u8]) -> Vec<Self> {
        let data: Arc<[u8]> = data.into();
        if data.starts_with(b"ttcf") {
            let count = u32_at(&data, 8).unwrap_or(0).min(256) as usize;
            (0..count)
                .filter_map(|i| Self::parse(&data, u32_at(&data, 12 + 4 * i)? as usize))
                .collect()
        } else {
            Self::parse(&data, 0).into_iter().collect()
        }
    }

    fn parse(data: &Arc<[u8]>, start: usize) -> Option<Self> {
        let version = u32_at(data, start)?;
        if ![0x0001_0000, 0x4f54_544f, 0x7472_7565].contains(&version) {
            return None;
        }
        let count = u16_at(data, start + 4)?;
        let tables = (0..usize::from(count))
            .map_while(|i| {
                let record = slice(data, start + 12 + 16 * i, 16)?;
                let tag = record[..4].try_into().ok()?;
                let offset = u32_at(record, 8)? as usize;
                Some((tag, offset, u32_at(record, 12)? as usize))
            })
            .collect();
        let mut font = Self {
            data: Arc::clone(data),
            tables,
            families: Vec::new(),
            full_names: Vec::new(),
            weight: 400,
            italic: false,
            units_per_em: 1000.0,
            ascent: 0.0,
            descent: 0.0,
            underline: None,
            strike_out: None,
            glyph_count: 0,
            advance_count: 0,
            long_offsets: false,
            cmap: None,
            cff: None,
            outlines: Vec::new(),
            lookups: Default::default(),
        };
        font.read_measures()?;
        font.read_names();
        font.cmap = font.find_cmap();
        font.cff = font.table(b"CFF ").and_then(Cff::parse);
        let chunks = usize::from(font.glyph_count).div_ceil(CHUNK);
        font.outlines.resize_with(chunks, OnceLock::new);
        Some(font)
    }

    /// The bytes of a table. A table that is cut off is still used.
    fn table(&self, tag: &[u8; 4]) -> Option<&[u8]> {
        let (_, start, len) = self.tables.iter().find(|(name, ..)| name == tag)?;
        let end = start.saturating_add(*len).min(self.data.len());
        self.data.get(*start..end)
    }

    fn read_measures(&mut self) -> Option<()> {
        let head = self.table(b"head")?;
        let units = f64::from(u16_at(head, 18).filter(|v| *v > 0)?);
        let (y_min, y_max) = (i16_at(head, 38)?, i16_at(head, 42)?);
        let mac_style = u16_at(head, 44)?;
        let long_offsets = u16_at(head, 50) == Some(1);
        let glyph_count = u16_at(self.table(b"maxp")?, 4)?;
        let hhea = self.table(b"hhea")?;
        let mut heights = (i16_at(hhea, 4)?, i16_at(hhea, 6)?.saturating_neg());
        let advance_count = usize::from(u16_at(hhea, 34)?);
        let mut weight = if mac_style & 1 != 0 { 700 } else { 400 };
        let mut italic = mac_style & 2 != 0;
        let mut strike_out = None;
        let sum = |(a, b): (i16, i16)| i32::from(a) + i32::from(b);
        if let Some(os2) = self.table(b"OS/2") {
            if let Some(value) = u16_at(os2, 4).filter(|v| *v > 0) {
                // Some old fonts count from 1 to 9.
                weight = if value < 10 { value * 100 } else { value };
            }
            italic |= u16_at(os2, 62).unwrap_or(0) & 1 != 0;
            strike_out = i16_at(os2, 26)
                .zip(i16_at(os2, 28))
                .filter(|(size, position)| *size > 0 && *position >= 0)
                .map(|(size, position)| (f64::from(position), f64::from(size)));
            // Subtitle sizes are based on the measures that Windows uses.
            let windows = i16_at(os2, 74).zip(i16_at(os2, 76));
            let typographic = i16_at(os2, 68).zip(i16_at(os2, 70));
            if let Some(windows) = windows.filter(|v| sum(*v) != 0) {
                heights = windows;
            } else if sum(heights) == 0
                && let Some((ascent, descent)) = typographic
            {
                heights = (ascent, descent.saturating_neg());
            }
        }
        if sum(heights) <= 0 {
            heights = (y_max, y_min.saturating_neg());
        }
        if sum(heights) <= 0 {
            return None;
        }
        let underline = self.table(b"post").and_then(|post| {
            let (position, size) = (i16_at(post, 8)?, i16_at(post, 10)?);
            (position <= 0 && size > 0).then(|| (f64::from(position), f64::from(size)))
        });
        self.units_per_em = units;
        self.long_offsets = long_offsets;
        self.glyph_count = glyph_count;
        self.advance_count = advance_count;
        self.weight = weight;
        self.italic = italic;
        self.strike_out = strike_out;
        self.underline = underline;
        self.ascent = f64::from(heights.0);
        self.descent = f64::from(heights.1);
        Some(())
    }

    fn read_names(&mut self) {
        let Some(table) = self.table(b"name") else {
            return;
        };
        let count = usize::from(u16_at(table, 2).unwrap_or(0).min(MAX_NAMES));
        let storage = usize::from(u16_at(table, 4).unwrap_or(0));
        let (mut families, mut full_names) = (Vec::new(), Vec::new());
        for i in 0..count {
            let Some(record) = slice(table, 6 + 12 * i, 12) else {
                break;
            };
            let field = |i: usize| usize::from(u16_at(record, 2 * i).unwrap_or(0));
            let names = match field(3) {
                1 | 16 => &mut families,
                4 | 6 => &mut full_names,
                _ => continue,
            };
            let length = field(4).min(MAX_NAME_LENGTH);
            let Some(bytes) = slice(table, storage + field(5), length) else {
                continue;
            };
            let name = if field(0) == 1 {
                // Old Macintosh text, of which only ASCII is certain.
                String::from_utf8(bytes.to_vec())
                    .ok()
                    .filter(|s| s.is_ascii())
            } else {
                let units = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| u16::from_be_bytes([b[0], b[1]]));
                char::decode_utf16(units).collect::<Result<_, _>>().ok()
            };
            if let Some(name) = name {
                let name = name.to_lowercase();
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        self.families = families;
        self.full_names = full_names;
    }

    /// Chooses the best table that maps characters to glyphs. The flag says
    /// that it is for symbols, which sit in a private range.
    fn find_cmap(&self) -> Option<(usize, bool)> {
        let table = self.table(b"cmap")?;
        let count = usize::from(u16_at(table, 2)?);
        let mut best: Option<(u8, usize, bool)> = None;
        for i in 0..count {
            let Some(record) = slice(table, 4 + 8 * i, 8) else {
                break;
            };
            let platform = (u16_at(record, 0)?, u16_at(record, 2)?);
            let offset = u32_at(record, 4)? as usize;
            let format = u16_at(table, offset);
            let score = match (platform, format) {
                ((3, 10) | (0, _), Some(12)) => 5,
                ((3, 1), Some(4)) => 4,
                ((0, _), Some(4 | 6)) => 3,
                ((3, 0), Some(4)) => 2,
                ((1, 0), Some(0 | 6)) => 1,
                _ => continue,
            };
            if best.is_none_or(|(other, ..)| score > other) {
                best = Some((score, offset, platform == (3, 0)));
            }
        }
        best.map(|(_, offset, symbol)| (offset, symbol))
    }

    /// The glyph for a character, or `None` if the font does not have it.
    pub(crate) fn glyph(&self, c: char) -> Option<u16> {
        let (offset, symbol) = self.cmap?;
        let table = self.table(b"cmap")?.get(offset..)?;
        let code = u32::from(c);
        let glyph = lookup(table, code).filter(|glyph| *glyph != 0);
        if symbol && glyph.is_none() && code < 0x100 {
            return lookup(table, 0xf000 + code).filter(|glyph| *glyph != 0);
        }
        glyph
    }

    /// How wide a glyph is.
    pub(crate) fn width(&self, glyph: u16) -> f64 {
        let index = usize::from(glyph).min(self.advance_count.saturating_sub(1));
        let table = self.table(b"hmtx");
        // Some old fonts have marks with a width below zero.
        let width = table.and_then(|table| i16_at(table, 4 * index));
        f64::from(width.unwrap_or(0))
    }

    /// How far the next glyph is from this one.
    pub(crate) fn advance(&self, glyph: u16) -> f64 {
        let pixels = LOADED_HEIGHT / (self.ascent + self.descent);
        (self.width(glyph) * pixels).round() / pixels
    }

    /// The shape of a glyph, which is only read once.
    pub(crate) fn outline(&self, glyph: u16) -> Arc<Outline> {
        let index = usize::from(glyph);
        let Some(chunk) = self.outlines.get(index / CHUNK) else {
            return Arc::default();
        };
        let chunk = chunk.get_or_init(|| Box::new([const { OnceLock::new() }; CHUNK]));
        let outline = chunk[index % CHUNK].get_or_init(|| {
            let path = self.path(glyph);
            let slant = |p: Point| Point {
                x: p.x + p.y * SLANT,
                y: p.y,
            };
            let slanted = Path {
                segments: path.segments.iter().map(|s| s.map(slant)).collect(),
            };
            Arc::new(Outline {
                bounds: path.bounds(),
                slanted: slanted.bounds(),
                path,
            })
        });
        Arc::clone(outline)
    }

    fn path(&self, glyph: u16) -> Path {
        if glyph >= self.glyph_count {
            return Path::default();
        }
        match &self.cff {
            Some(cff) => self
                .table(b"CFF ")
                .and_then(|table| cff.outline(table, glyph)),
            None => self.glyf_outline(glyph),
        }
        .unwrap_or_default()
    }
}

fn lookup(table: &[u8], code: u32) -> Option<u16> {
    let small = u16::try_from(code).ok();
    match u16_at(table, 0)? {
        0 => slice(table, 6 + code as usize, 1)
            .filter(|_| code < 256)
            .map(|b| u16::from(b[0])),
        4 => {
            let code = small?;
            let segments = usize::from(u16_at(table, 6)? / 2);
            let ends = 14;
            let starts = ends + 2 * segments + 2;
            let deltas = starts + 2 * segments;
            let offsets = deltas + 2 * segments;
            let i = search(segments, |i| {
                let range = u16_at(table, starts + 2 * i)?..=u16_at(table, ends + 2 * i)?;
                Some(compare_range(&range, &code))
            })?;
            let from_start = code - u16_at(table, starts + 2 * i)?;
            let delta = u16_at(table, deltas + 2 * i)?;
            let position = offsets + 2 * i;
            let offset = u16_at(table, position)?;
            if offset == 0 {
                return Some(code.wrapping_add(delta));
            }
            let glyph = u16_at(
                table,
                position + usize::from(offset) + 2 * usize::from(from_start),
            )?;
            (glyph != 0).then(|| glyph.wrapping_add(delta))
        }
        6 => {
            let index = small?.checked_sub(u16_at(table, 6)?)?;
            (index < u16_at(table, 8)?)
                .then(|| u16_at(table, 10 + 2 * usize::from(index)))
                .flatten()
        }
        12 => {
            let groups = u32_at(table, 12)? as usize;
            let group = |i: usize| slice(table, 16 + 12 * i, 12);
            let i = search(groups, |i| {
                let range = u32_at(group(i)?, 0)?..=u32_at(group(i)?, 4)?;
                Some(compare_range(&range, &code))
            })?;
            let index = code - u32_at(group(i)?, 0)?;
            u16::try_from(u32_at(group(i)?, 8)?.checked_add(index)?).ok()
        }
        _ => None,
    }
}

/// Finds an entry of a table that is in order. The function says how an entry
/// compares to what is wanted. Some fonts have tables that are not in order:
/// what is found then depends on where this looks, so it does that in the same
/// places as other programs.
fn search(count: usize, compare: impl Fn(usize) -> Option<Ordering>) -> Option<usize> {
    let mut range = 0..count;
    while !range.is_empty() {
        let middle = (range.start + range.end - 1) / 2;
        match compare(middle)? {
            Ordering::Less => range.start = middle + 1,
            Ordering::Equal => return Some(middle),
            Ordering::Greater => range.end = middle,
        }
    }
    None
}

/// How a range compares to a number that can be inside of it.
fn compare_range<T: Ord>(range: &RangeInclusive<T>, number: &T) -> Ordering {
    if range.end() < number {
        Ordering::Less
    } else if range.start() > number {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}
