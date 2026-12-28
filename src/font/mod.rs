//! Reading TrueType and OpenType fonts.
//!
//! Fonts come from untrusted files, so every read is checked. What is missing
//! or broken gives `None` or an empty glyph.

mod cff;
mod cmap;
mod glyf;
mod names;
mod reader;
#[cfg(test)]
mod sample;
mod set;
mod shape;
mod variations;

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use crate::drawing::Point;
use crate::path::{Bounds, Path};
use cff::Cff;
use cmap::Cmap;
use names::Names;
use reader::{i16_at, slice, u16_at, u32_at};
pub(crate) use set::{FontSet, Wanted};
use shape::Lookups;
pub(crate) use shape::{Options, Placed, lies_down};
use variations::{Changes, Form, Measures};

/// The height in pixels at which the original renderer loads fonts. It rounds
/// the widths of letters to whole pixels at that size.
const LOADED_HEIGHT: f64 = 256.0;

/// The slope that stands in for a missing italic font, for the two kinds of
/// outlines.
const SLANT: f64 = 0x5700 as f64 / 65536.0;
const POSTSCRIPT_SLANT: f64 = 0x2d24 as f64 / 65536.0;

/// How much a font has to be lighter than wanted to be made bolder.
const WEIGHT_TOLERANCE: u16 = 150;

/// How many outlines are kept together.
const CHUNK: usize = 64;

/// About how many typefaces a file can have, with all forms of variable fonts.
const MAX_FONTS: usize = 1024;

/// How many tables a font can have. Those of real fonts are not even half of
/// it.
const MAX_TABLES: usize = 256;

/// How many parts of outlines are kept, for all fonts together.
const MAX_PARTS: usize = 1 << 21;

/// The shape of a glyph in font units, with y upwards.
#[derive(Debug, Default)]
pub(crate) struct Outline {
    pub(crate) path: Path,
    /// About how long all lines are together, horizontally and vertically.
    pub(crate) length: Point,
    /// The rectangle around it, and the same if it is slanted.
    bounds: [Option<Bounds>; 2],
    /// How much wider this makes the glyph.
    wider: f64,
    /// Whether lines go around it like the hands of a clock, seen with y
    /// downwards. This is only known if they all go the same way, and somebody
    /// else has to find it out.
    pub(crate) clockwise: OnceLock<Option<bool>>,
}

impl Outline {
    /// The rectangle around it, if there is anything to see. It can be slanted
    /// to stand in for an italic font.
    pub(crate) fn bounds(&self, is_slanted: bool) -> Option<Bounds> {
        self.bounds[usize::from(is_slanted)]
    }
}

/// Outlines that were read before, by glyph.
type Chunk = [OnceLock<Arc<Outline>>; CHUNK];

/// Limits for the outlines of all fonts together. A small font can have a lot
/// of large ones, because glyphs can share what they are made of.
#[derive(Debug)]
pub(crate) struct Reading {
    /// How many points can still be read.
    left: AtomicUsize,
    /// How many parts of outlines are kept.
    kept: AtomicUsize,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            left: AtomicUsize::new(usize::MAX),
            kept: AtomicUsize::new(0),
        }
    }
}

impl Reading {
    /// Starts with the next picture, for which this many points can be read.
    /// Returns whether so much is kept that it should be forgotten.
    pub(crate) fn start(&self, points: usize) -> bool {
        self.left.store(points, Relaxed);
        self.kept.load(Relaxed) > MAX_PARTS
    }

    pub(crate) fn forget(&self, fonts: &[Arc<Font>]) {
        fonts.iter().for_each(|font| font.forget_outlines());
        self.kept.store(0, Relaxed);
    }

    fn has_time(&self) -> bool {
        self.left.load(Relaxed) > 0
    }

    /// Notes that an outline was read.
    fn add(&self, points: usize, parts: usize) {
        // Several threads at once can make it a little less exact.
        let left = self.left.load(Relaxed);
        self.left.store(left.saturating_sub(points), Relaxed);
        self.kept.fetch_add(parts, Relaxed);
    }
}

/// Reads the typefaces of a file.
struct Loader<'a> {
    data: Arc<[u8]>,
    /// About how many bytes may still be looked at or stored.
    room: &'a mut usize,
    reading: &'a Arc<Reading>,
    /// How much of the rules for glyphs may be read.
    effort: Arc<AtomicUsize>,
    /// Typefaces often have the same rules. These are known by where they are.
    lookups: HashMap<(bool, usize, usize), Arc<Lookups>>,
}

impl Loader<'_> {
    /// Uses up some room, if there is enough.
    fn take(&mut self, bytes: usize) -> Option<()> {
        let rest = self.room.checked_sub(bytes);
        *self.room = rest.unwrap_or(0);
        rest.map(|_| ())
    }
}

/// One typeface of a font file. Measures are in font units, with y upwards.
#[derive(Debug)]
pub(crate) struct Font {
    data: Arc<[u8]>,
    tables: Vec<([u8; 4], usize, usize)>,
    /// Which form of a variable font it is. Other fonts have nothing here.
    place: Vec<f64>,
    /// How much the changes of numbers count there, for each [`Store`].
    shares: [OnceLock<Vec<f64>>; 4],
    names: Names,
    weight: u16,
    is_bold: bool,
    is_italic: bool,
    pub(crate) units_per_em: f64,
    /// Height above and below the baseline, both normally positive.
    pub(crate) ascent: f64,
    pub(crate) descent: f64,
    /// The usual height of a glyph in vertical text, and where its lowest
    /// point is.
    vertical: (f64, f64),
    /// Middle and thickness of the line, if the font has one.
    pub(crate) underline: Option<(f64, f64)>,
    pub(crate) strike_out: Option<(f64, f64)>,
    glyph_count: u16,
    advance_count: usize,
    long_offsets: bool,
    cmap: Option<Cmap>,
    cff: Option<Cff>,
    outlines: RwLock<Vec<OnceLock<Box<Chunk>>>>,
    reading: Arc<Reading>,
    /// The rules of `GSUB` and `GPOS`.
    lookups: [Arc<Lookups>; 2],
}

impl Font {
    /// Reads all typefaces of a file, which can be a collection. Variable fonts
    /// have several forms.
    ///
    /// The number is how many bytes may be looked at or stored. It gets lower.
    pub(crate) fn load(data: &[u8], room: &mut usize, reading: &Arc<Reading>) -> Vec<Self> {
        let mut loader = Loader {
            effort: Arc::new(AtomicUsize::new(Lookups::effort(data.len()))),
            data: data.into(),
            room,
            reading,
            lookups: HashMap::new(),
        };
        let mut starts = vec![0];
        if data.starts_with(b"ttcf") {
            let count = u32_at(data, 8).unwrap_or(0).min(256) as usize;
            let offsets = (0..count).filter_map(|i| u32_at(data, 12 + 4 * i));
            starts = offsets.map(|offset| offset as usize).collect();
        }
        let mut fonts = Vec::new();
        for start in starts {
            let Some(mut font) = Self::parse(&mut loader, start) else {
                continue;
            };
            let table = font.table(b"name").unwrap_or_default();
            let names = Names::read(table);
            let size = names.size(table);
            if loader.take(size).is_none() {
                break;
            }
            let Some(fvar) = font.table(b"fvar") else {
                font.names = names;
                fonts.push(font);
                continue;
            };
            let forms = variations::forms(fvar, font.table(b"avar").unwrap_or_default());
            let forms = forms.iter().filter_map(|form| {
                let font = Self::parse(&mut loader, start)?;
                loader.take(size)?;
                let font = font.into_form(form, names.clone(), &mut loader)?;
                loader.take(font.names.size(&[]))?;
                Some(font)
            });
            fonts.extend(forms);
            if fonts.len() >= MAX_FONTS {
                break;
            }
        }
        fonts
    }

    fn parse(loader: &mut Loader, start: usize) -> Option<Self> {
        let data = &Arc::clone(&loader.data);
        let version = u32_at(data, start)?;
        if ![0x0001_0000, 0x4f54_544f, 0x7472_7565].contains(&version) {
            return None;
        }
        let count = usize::from(u16_at(data, start + 4)?).min(MAX_TABLES);
        let tables: Vec<([u8; 4], usize, usize)> = (0..count)
            .map_while(|i| {
                let record = slice(data, start + 12 + 16 * i, 16)?;
                let tag = record[..4].try_into().ok()?;
                let offset = u32_at(record, 8)? as usize;
                Some((tag, offset, u32_at(record, 12)? as usize))
            })
            .collect();
        loader.take(size_of::<Self>() + 32 * tables.len())?;
        let mut lookups = |is_gpos: bool| {
            let name = if is_gpos { b"GPOS" } else { b"GSUB" };
            let table = tables.iter().find(|(tag, ..)| tag == name);
            let (start, len) = table.map_or((0, 0), |(_, start, len)| (*start, *len));
            let new = || Arc::new(Lookups::new(Arc::clone(&loader.effort)));
            let known = loader.lookups.entry((is_gpos, start, len));
            Arc::clone(known.or_insert_with(new))
        };
        let lookups = [false, true].map(&mut lookups);
        let mut font = Self {
            data: Arc::clone(data),
            tables,
            place: Vec::new(),
            shares: Default::default(),
            names: Names::default(),
            weight: 400,
            is_bold: false,
            is_italic: false,
            units_per_em: 1000.0,
            ascent: 0.0,
            descent: 0.0,
            vertical: (0.0, 0.0),
            underline: None,
            strike_out: None,
            glyph_count: 0,
            advance_count: 0,
            long_offsets: false,
            cmap: None,
            cff: None,
            outlines: RwLock::default(),
            reading: Arc::clone(loader.reading),
            lookups,
        };
        font.read_measures(loader)?;
        let charset = font.table(b"OS/2").and_then(|os2| slice(os2, 62, 1));
        let charset = charset.map_or(0, |bytes| bytes[0]);
        font.cmap = font
            .table(b"cmap")
            .and_then(|table| Cmap::find(table, charset));
        let cff = font.table(b"CFF2").and_then(Cff::parse_second);
        font.cff = cff.or_else(|| font.table(b"CFF ").and_then(Cff::parse));
        loader.take(font.cff.as_ref().map_or(0, Cff::effort))?;
        loader.take(font.chunks() * size_of::<OnceLock<Box<Chunk>>>())?;
        font.forget_outlines();
        Some(font)
    }

    fn chunks(&self) -> usize {
        usize::from(self.glyph_count).div_ceil(CHUNK)
    }

    /// Makes room for others. They are read again when they are needed.
    fn forget_outlines(&self) {
        let mut outlines = self
            .outlines
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        outlines.clear();
        outlines.resize_with(self.chunks(), OnceLock::new);
    }

    /// Turns a variable font with these names into one of its forms.
    fn into_form(mut self, form: &Form, mut names: Names, loader: &mut Loader) -> Option<Self> {
        let is_usual = form.place.iter().all(|place| *place == 0.0);
        if !is_usual {
            self.place.clone_from(&form.place);
            self.read_measures(loader)?;
            if let Some(weight) = form.weight {
                self.weight = weight;
                self.is_bold = weight >= 700;
            }
            self.is_italic = form.is_italic.unwrap_or(self.is_italic);
        }
        if let Some(table) = self.table(b"name") {
            names.add_form(table, form.style, form.postscript, is_usual);
        }
        self.names = names;
        Some(self)
    }

    /// The bytes of a table. A table that is cut off is still used.
    fn table(&self, tag: &[u8; 4]) -> Option<&[u8]> {
        let (_, start, len) = self.tables.iter().find(|(name, ..)| name == tag)?;
        let end = start.saturating_add(*len).min(self.data.len());
        self.data.get(*start..end)
    }

    /// The names of its family.
    fn families(&self) -> Vec<String> {
        let table = self.table(b"name").unwrap_or_default();
        self.names.families(table)
    }

    fn read_measures(&mut self, loader: &mut Loader) -> Option<()> {
        let head = self.table(b"head")?;
        let units = f64::from(u16_at(head, 18).filter(|v| *v > 0)?);
        let (y_min, y_max) = (i16_at(head, 38)?, i16_at(head, 42)?);
        let mac_style = u16_at(head, 44)?;
        let long_offsets = u16_at(head, 50) == Some(1);
        let glyph_count = u16_at(self.table(b"maxp")?, 4)?;
        // In variable fonts, this can change like everything else.
        let mvar = self.table(b"MVAR").filter(|_| !self.place.is_empty());
        let measures = mvar.and_then(|mvar| Measures::new(mvar, &self.place));
        if let Some(measures) = &measures {
            loader.take(measures.effort())?;
        }
        let measure = |table: &[u8], offset: usize, tag: &[u8; 4]| {
            let change = measures.as_ref().and_then(|measures| {
                let change = measures.change(*tag)?;
                Some(change.round() as i16)
            });
            Some(i16_at(table, offset)?.saturating_add(change.unwrap_or(0)))
        };
        let both = |a: Option<i16>, b: Option<i16>| Some((a?, b?.saturating_neg()));
        let hhea = self.table(b"hhea")?;
        let mut heights = both(measure(hhea, 4, b"hasc"), measure(hhea, 6, b"hdsc"))?;
        let advance_count = usize::from(u16_at(hhea, 34)?);
        let (mut is_bold, mut is_italic) = (mac_style & 1 != 0, mac_style & 2 != 0);
        let mut weight = 0;
        let mut strike_out = None;
        let sum = |(a, b): (i16, i16)| i32::from(a) + i32::from(b);
        let mut vertical = (f64::from(sum(heights)), 0.0);
        if let Some(os2) = self.table(b"OS/2") {
            // Some old fonts count from 1 to 9.
            weight = match u16_at(os2, 4).unwrap_or(0) {
                4 => 350,
                5 => 400,
                value @ 1..=9 => value * 100,
                value => value,
            };
            let style = u16_at(os2, 62).unwrap_or(0);
            (is_bold, is_italic) = (style & 1 << 5 != 0, style & 1 != 0);
            strike_out = measure(os2, 26, b"strs")
                .zip(measure(os2, 28, b"stro"))
                .filter(|(size, position)| *size > 0 && *position >= 0)
                .map(|(size, position)| (f64::from(position), f64::from(size)));
            // Subtitle sizes are based on the measures that Windows uses.
            let windows = measure(os2, 74, b"hcla").zip(measure(os2, 76, b"hcld"));
            let typographic = both(measure(os2, 68, b"hasc"), measure(os2, 70, b"hdsc"));
            if let Some(typographic) = typographic {
                vertical = (f64::from(sum(typographic)), -f64::from(typographic.1));
            }
            if let Some(windows) = windows.filter(|v| sum(*v) != 0) {
                heights = windows;
            } else if sum(heights) == 0
                && let Some(typographic) = typographic
            {
                heights = typographic;
            }
        }
        if sum(heights) <= 0 {
            heights = (y_max, y_min.saturating_neg());
        }
        if sum(heights) <= 0 {
            return None;
        }
        let underline = self.table(b"post").and_then(|post| {
            let (position, size) = (measure(post, 8, b"undo")?, measure(post, 10, b"unds")?);
            (position <= 0 && size > 0).then(|| (f64::from(position), f64::from(size)))
        });
        self.units_per_em = units;
        self.long_offsets = long_offsets;
        self.glyph_count = glyph_count;
        self.advance_count = advance_count;
        self.weight = match weight {
            0 if is_bold => 700,
            0 => 400,
            weight => weight,
        };
        self.is_bold = is_bold;
        self.is_italic = is_italic;
        self.strike_out = strike_out;
        self.underline = underline;
        self.ascent = f64::from(heights.0);
        self.descent = f64::from(heights.1);
        self.vertical = vertical;
        Some(())
    }

    /// The glyph for a character, or `None` if the font does not have it.
    pub(crate) fn glyph(&self, c: char) -> Option<u16> {
        let glyph = self.cmap?.glyph(self.table(b"cmap")?, c);
        glyph.filter(|glyph| *glyph < self.glyph_count)
    }

    /// The glyph for a character in the variant that a second one chooses.
    fn variant(&self, c: char, selector: char) -> Option<u16> {
        self.cmap?.variant(self.table(b"cmap")?, c, selector)
    }

    /// How wide a glyph is.
    pub(crate) fn width(&self, glyph: u16) -> f64 {
        let index = usize::from(glyph).min(self.advance_count.saturating_sub(1));
        let table = self.table(b"hmtx");
        // Some old fonts have marks with a width below zero.
        let width = table.and_then(|table| i16_at(table, 4 * index));
        let width = f64::from(width.unwrap_or(0));
        if self.place.is_empty() {
            return width;
        }
        // The change can be found faster than with the outline.
        let change = self.size_change(Store::Widths, glyph);
        width + change.unwrap_or_else(|| self.outline(glyph).wider).round()
    }

    /// How high a glyph is in vertical text.
    pub(crate) fn height(&self, glyph: u16) -> f64 {
        let find = || {
            let count = usize::from(u16_at(self.table(b"vhea")?, 34)?);
            let index = usize::from(glyph).min(count.checked_sub(1)?);
            let height = f64::from(u16_at(self.table(b"vmtx")?, 4 * index)?);
            if self.place.is_empty() {
                return Some(height);
            }
            let change = self.size_change(Store::Heights, glyph);
            Some(height + change.unwrap_or(0.0).round())
        };
        find().unwrap_or(self.vertical.0)
    }

    /// Lays down a point of a glyph. In vertical text, all letters lie on
    /// their left side, so that they are upright after the text was turned.
    pub(crate) fn laid_down(&self, glyph: u16, p: Point) -> Point {
        let (_, lowest) = self.vertical;
        Point {
            x: self.height(glyph) + lowest - p.y,
            y: p.x + lowest,
        }
    }

    /// By how much the width or height of a glyph changes.
    fn size_change(&self, store: Store, glyph: u16) -> Option<f64> {
        let changes = self.changes(store)?;
        variations::width_change(self.table(store.table())?, glyph, changes)
    }

    /// How numbers change in this form of a variable font.
    fn changes(&self, store: Store) -> Option<Changes<'_>> {
        let table = self.table(store.table())?;
        let table = match store {
            Store::Widths | Store::Heights => table.get(u32_at(table, 4)? as usize..)?,
            Store::Places => {
                let has_changes = u32_at(table, 0)? >= 0x0001_0003;
                let offset = u32_at(table, 14).filter(|_| has_changes)?;
                table.get(offset as usize..).filter(|_| offset != 0)?
            }
            Store::Shapes => self.cff.as_ref()?.changes(table)?,
        };
        let shares = || variations::shares(table, &self.place).unwrap_or_default();
        let shares = self.shares[store as usize].get_or_init(shares);
        Some(Changes::new(table, shares))
    }

    /// Rounds the distance between two glyphs.
    fn rounded(&self, advance: f64) -> f64 {
        let pixels = LOADED_HEIGHT / (self.ascent + self.descent);
        (advance * pixels).round() / pixels
    }

    /// How far the next glyph is from this one.
    pub(crate) fn advance(&self, glyph: u16) -> f64 {
        self.rounded(self.width(glyph))
    }

    /// Whether the outlines are of the kind that comes from PostScript.
    fn is_postscript(&self) -> bool {
        self.cff.as_ref().is_some_and(|cff| !cff.is_second())
    }

    /// The slope of the letters if this stands in for an italic font.
    pub(crate) fn slant(&self, italic: bool) -> f64 {
        if self.is_italic || !italic {
            0.0
        } else if self.is_postscript() {
            POSTSCRIPT_SLANT
        } else {
            SLANT
        }
    }

    /// By how much strokes grow if this stands in for a bold font.
    pub(crate) fn bolder(&self, weight: u16) -> f64 {
        if self.is_bold || weight <= self.weight.saturating_add(WEIGHT_TOLERANCE) {
            return 0.0;
        }
        self.units_per_em / 64.0
    }

    /// The shape of a glyph, which is only read once. It is empty if too much
    /// was read already.
    pub(crate) fn outline(&self, glyph: u16) -> Arc<Outline> {
        let index = usize::from(glyph);
        let outlines = self.outlines.read().unwrap_or_else(PoisonError::into_inner);
        let Some(chunk) = outlines.get(index / CHUNK) else {
            return Arc::default();
        };
        let chunk = chunk.get_or_init(|| Box::new([const { OnceLock::new() }; CHUNK]));
        let place = &chunk[index % CHUNK];
        if place.get().is_none() && !self.reading.has_time() {
            return Arc::default();
        }
        let outline = place.get_or_init(|| {
            let mut effort = 0;
            let (path, wider) = self.path(glyph, &mut effort);
            self.reading.add(effort, path.segments.len());
            let slope = self.slant(true);
            let slant = |p: Point| Point {
                x: p.x + p.y * slope,
                y: p.y,
            };
            let slanted = Path {
                segments: path.segments.iter().map(|s| s.map(slant)).collect(),
            };
            Arc::new(Outline {
                bounds: [path.bounds(), slanted.bounds()],
                length: path.length(),
                path,
                wider,
                clockwise: OnceLock::new(),
            })
        });
        Arc::clone(outline)
    }

    /// Reads the outline of a glyph, and says how much wider that makes it.
    /// About how many points were looked at is added to a number.
    fn path(&self, glyph: u16, effort: &mut usize) -> (Path, f64) {
        if glyph >= self.glyph_count {
            return Default::default();
        }
        let Some(cff) = &self.cff else {
            return self.glyf_outline(glyph, effort).unwrap_or_default();
        };
        let table = self.table(if cff.is_second() { b"CFF2" } else { b"CFF " });
        let changes = self.changes(Store::Shapes);
        let path = table.and_then(|table| cff.outline(table, glyph, changes, effort));
        (path.unwrap_or_default(), 0.0)
    }
}

/// What has lists of changes.
#[derive(Clone, Copy)]
enum Store {
    Widths,
    Heights,
    /// Where glyphs go.
    Places,
    Shapes,
}

impl Store {
    fn table(self) -> &'static [u8; 4] {
        match self {
            Self::Widths => b"HVAR",
            Self::Heights => b"VVAR",
            Self::Places => b"GDEF",
            Self::Shapes => b"CFF2",
        }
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

#[cfg(test)]
mod tests {
    use super::sample::{Sample, coverage, far, load, rules, table, words};
    use super::*;

    /// A table with numbers at some places.
    fn sparse(len: usize, values: &[(usize, i32)]) -> Vec<u8> {
        let mut table = vec![0; len];
        for (at, value) in values {
            table[*at..at + 2].copy_from_slice(&words(&[*value]));
        }
        table
    }

    /// A collection that has the same font several times.
    fn collection(mut font: Vec<u8>, count: u32) -> Vec<u8> {
        // Offsets count from the start of the file.
        let start = 12 + 4 * count;
        for i in 0..usize::from(u16_at(&font, 4).unwrap()) {
            let at = 12 + 16 * i + 8;
            let offset = u32_at(&font, at).unwrap() + start;
            font[at..at + 4].copy_from_slice(&offset.to_be_bytes());
        }
        let mut file = b"ttcf\0\x01\0\0".to_vec();
        file.extend(count.to_be_bytes());
        file.extend(start.to_be_bytes().repeat(count as usize));
        file.extend(font);
        file
    }

    #[test]
    fn collections_have_several_fonts() {
        let fonts = load(&collection(Sample::new("a").data(), 2));
        assert_eq!(fonts.len(), 2);
        assert!(fonts.iter().all(|font| font.glyph('a') == Some(1)));
        assert!(load(b"ttcf").is_empty());
        assert!(load(b"wOF2 and nothing else").is_empty());
    }

    #[test]
    fn collections_that_are_too_large() {
        let mut fvar = words(&[1, 0, 16, 2, 1, 20, 100, 8]);
        fvar.extend(b"wght");
        fvar.extend(words(&[400, 0, 400, 0, 900, 0, 0, 0]));
        for i in 0..100 {
            fvar.extend(words(&[256, 0, 401 + i, 0]));
        }
        let font = Sample::new("a").with(b"fvar", fvar).data();
        let count = |copies: u32| load(&collection(font.clone(), copies)).len();
        // The form that the outlines have is there as well.
        assert_eq!(count(2), 202);
        assert_eq!(count(200), 1111);
    }

    #[test]
    fn measures() {
        let plain = Sample::new("a").font();
        assert_eq!((plain.ascent, plain.descent), (800.0, 200.0));
        assert_eq!((plain.weight, plain.is_bold), (400, false));
        assert_eq!((plain.underline, plain.strike_out), (None, None));
        // What is for Windows comes first.
        let os2 = [
            (4, 7),
            (26, 60),
            (28, 300),
            (62, 1 << 5),
            (74, 900),
            (76, 250),
        ];
        let post = [(8, -100), (10, 50)];
        let font = Sample::new("a")
            .with(b"OS/2", sparse(78, &os2))
            .with(b"post", sparse(32, &post))
            .font();
        assert_eq!((font.ascent, font.descent), (900.0, 250.0));
        assert_eq!((font.weight, font.is_bold), (700, true));
        assert_eq!(font.underline, Some((-100.0, 50.0)));
        assert_eq!(font.strike_out, Some((300.0, 60.0)));
        // Other fonts are made bold and leaning if they have to.
        assert_eq!((plain.bolder(700), font.bolder(900)), (1000.0 / 64.0, 0.0));
        assert_eq!((plain.slant(false), plain.slant(true)), (0.0, SLANT));
    }

    #[test]
    fn letters_of_vertical_text() {
        let corner = Point { x: 100.0, y: 700.0 };
        let font = Sample::new("a").font();
        assert_eq!(font.height(1), 1000.0);
        assert_eq!(font.laid_down(1, corner), Point { x: 300.0, y: 100.0 });
        // The lowest point of letters can be below the baseline.
        let os2 = sparse(78, &[(68, 880), (70, -120)]);
        let sizes = sparse(36, &[(34, 1)]);
        let font = Sample::new("a")
            .with(b"OS/2", os2)
            .with(b"vhea", sizes)
            .with(b"vmtx", words(&[900, 0]))
            .font();
        assert_eq!(font.height(1), 900.0);
        assert_eq!(font.laid_down(1, corner), Point { x: 80.0, y: -20.0 });
    }

    /// The number one in tables.
    const ONE: i32 = 0x4000;

    /// Two forms of a font. In the heavier one, the right side of the first
    /// letter moves by 250.
    fn variable(chars: &str) -> Sample {
        let mut fvar = words(&[1, 0, 16, 2, 1, 20, 2, 8]);
        fvar.extend(b"wght");
        fvar.extend(words(&[400, 0, 400, 0, 900, 0, 0, 0]));
        fvar.extend(words(&[256, 0, 400, 0, 257, 0, 900, 0]));
        // Four points come after those of the glyph, for its size.
        let mut glyph = words(&[1, 10, 20, 0xa000, ONE]);
        glyph.extend([0, 0x47]);
        glyph.extend(words(&[0, 250, 250, 0, 0, 250, 0, 0]));
        glyph.extend([0x87, 0]);
        let end = glyph.len() as i32 / 2;
        let gvar = table![1, 0, 1, 0, far(vec![]), 2, 0, far(glyph), 0, 0, end];
        // The line below is thicker, and letters are closer together.
        let store = |change: i32| {
            let regions = words(&[1, 1, 0, ONE, ONE]);
            table![1, far(regions), 1, far(words(&[1, 1, 1, 0, change]))]
        };
        let mvar = table![1, 0, 0, 8, 1, store(20), b"unds", 0, 0];
        let gdef = table![1, 3, 0, 0, 0, 0, 0, far(store(-50))];
        let device = words(&[0, 0, 0x8000]);
        let closer = table![1, coverage(&[1]), 0x0044, -100, device];
        let gpos = rules(b"latn", &[(b"kern", &[0])], vec![(1, 0, closer)]);
        let names = [(3, 1, "Moonforge"), (3, 256, "Regular"), (3, 257, "Heavy")];
        Sample::new(chars)
            .with(b"fvar", fvar)
            .with(b"gvar", gvar)
            .with(b"MVAR", mvar)
            .with(b"GDEF", gdef)
            .with(b"GPOS", gpos)
            .with(b"post", sparse(32, &[(8, -100), (10, 50)]))
            .with(b"name", sample::names(&names))
    }

    fn options(script: [u8; 4]) -> Options {
        Options {
            right_to_left: crate::unicode::is_right_to_left(script) == Some(true),
            script,
            ligatures: true,
            kerning: true,
            vertical: false,
        }
    }

    #[test]
    fn variable_fonts() {
        let sample = variable("a");
        let fonts = load(&sample.data());
        assert_eq!(fonts.len(), 2);
        let numbers = |font: &Font| {
            let edge = font.outline(1).bounds(false).unwrap().max.x;
            let placed = font.shape(&[], &['a'], &[], options(*b"latn"), &mut { usize::MAX });
            let thickness = font.underline.unwrap().1;
            (
                font.weight,
                edge,
                font.width(1),
                placed[0].advance,
                thickness,
            )
        };
        assert_eq!(numbers(&fonts[0]), (400, 900.0, 1000.0, 900.0, 50.0));
        assert_eq!(numbers(&fonts[1]), (900, 1150.0, 1250.0, 1100.0, 70.0));
        let meaning = fonts[1].names.meaning("moonforge heavy", false);
        assert_eq!(meaning, names::Called::Exactly);
        // The widths can have changes of their own, which are faster to read.
        let list = words(&[2, 1, 1, 0, 0, 125]);
        let store = table![1, far(words(&[1, 1, 0, ONE, ONE])), 1, far(list)];
        let hvar = table![1, 0, far(store), 0, 0];
        let fonts = load(&sample.with(b"HVAR", hvar).data());
        assert_eq!(fonts[1].width(1), 1125.0);
    }

    /// Damages fonts with all kinds of tables. Nothing may panic or hang.
    #[test]
    fn damaged_fonts() {
        let two = || coverage(&[1, 2]);
        let point = |x: i32| words(&[1, x, 700]);
        let replacements = vec![
            (1, 0, table![2, two(), 2, 3, 4]),
            (2, 0, table![1, two(), 2, table![2, 1, 3], table![0]]),
            (3, 0, table![1, two(), 2, table![2, 1, 3], table![1, 4]]),
            (
                4,
                8,
                table![1, two(), 2, table![1, table![3, 2, 2]], table![0]],
            ),
            (5, 0, table![3, 2, 1, two(), coverage(&[3]), 0, 0]),
            (6, 0, table![3, 1, two(), 1, two(), 1, two(), 2, 0, 1, 0, 2]),
            (7, 0, table![1, 1, far(table![1, two(), 1])]),
            (8, 0x10, table![1, two(), 1, two(), 1, two(), 2, 3, 4]),
        ];
        let marks = || table![2, 0, point(50), 0, point(60)];
        let bases = table![2, point(500), point(400)];
        let parts = table![2, table![2, point(1), point(2)], table![1, point(3)]];
        let classes = || words(&[1, 1, 2, 1, 1]);
        let places = vec![
            (
                1,
                0,
                table![1, two(), 0x0055, 10, 20, words(&[0, 0, 0x8000]), 0],
            ),
            (
                2,
                0,
                table![2, two(), 4, 0, classes(), classes(), 2, 2, 1, 2, 3, 4],
            ),
            (
                3,
                1,
                table![1, two(), 2, point(1), point(2), point(3), point(4)],
            ),
            (4, 0, table![1, two(), coverage(&[3, 4]), 1, marks(), bases]),
            (5, 0, table![1, two(), coverage(&[3, 4]), 1, marks(), parts]),
            (6, 0x100, table![1, two(), two(), 1, marks(), marks()]),
            (7, 0, table![3, 2, 1, two(), coverage(&[3]), 0, 0]),
            (8, 0, table![3, 1, two(), 1, two(), 1, two(), 1, 0, 0]),
        ];
        let texts = [
            (b"latn", b"latn", "ab\u{301}a\u{e9}1\u{2044}2"),
            (b"arab", b"arab", "\u{628}\u{64e}\u{628}\u{644}\u{627}"),
            (
                b"deva",
                b"dev2",
                "\u{930}\u{94d}\u{915}\u{94d}\u{930}\u{93f}\u{902}",
            ),
            (b"khmr", b"khmr", "\u{1780}\u{17d2}\u{179a}\u{17c4}\u{17c1}"),
            (
                b"mymr",
                b"mym2",
                "\u{1004}\u{103a}\u{1039}\u{1000}\u{1031}\u{1036}",
            ),
            (b"java", b"java", "\u{a98f}\u{a9c0}\u{a9ab}\u{a9ba}\u{a9b6}"),
            (b"hang", b"hang", "\u{1112}\u{1161}\u{11ab}한"),
            (b"thai", b"thai", "\u{e01}\u{e49}\u{e33}"),
        ];
        let features: [(&[u8; 4], &[i32]); 6] = [
            (b"ccmp", &[0, 1, 6]),
            (b"rphf", &[3]),
            (b"init", &[5, 7]),
            (b"liga", &[2, 3, 4, 5]),
            (b"kern", &[0, 1, 2, 7]),
            (b"mark", &[3, 4, 5, 6]),
        ];
        let mut random = sample::random();
        for (script, name, text) in texts {
            let chars: Vec<char> = text.chars().collect();
            let good = variable(text)
                .with(b"GSUB", rules(name, &features, replacements.clone()))
                .with(b"GPOS", rules(name, &features, places.clone()))
                .with(
                    b"kern",
                    table![0, 1, 0, 28, 1, &[1, 0, 0, 0, 1, 2, -200][..]],
                )
                .data();
            for _ in 0..300 {
                let mut data = good.clone();
                for _ in 0..=random(5) {
                    let at = random(data.len());
                    data[at] = random(256) as u8;
                }
                data.truncate(good.len() - random(20) * random(20));
                for font in load(&data) {
                    font.shape(&[], &chars, &[], options(*script), &mut { usize::MAX });
                    for glyph in 0..5 {
                        font.outline(glyph);
                        font.height(glyph);
                    }
                }
            }
        }
    }
}
