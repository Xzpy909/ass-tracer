//! Replacing glyphs with others, mostly to form ligatures such as "fi".

use super::reader::{slice, u16_at, u32_at};
use super::{Font, partition};

/// Limits for broken or hostile fonts.
const MAX_SUBTABLES: usize = 256;
const MAX_LOOKUPS: usize = 512;
const MAX_STEPS: u32 = 1_000_000;

/// A glyph and the index of the character it came from.
pub(crate) type Glyph = (u16, usize);

/// The position of a glyph in a coverage table.
fn coverage(table: &[u8], glyph: u16) -> Option<usize> {
    let count = usize::from(u16_at(table, 2)?);
    match u16_at(table, 0)? {
        1 => {
            let value = |i: usize| u16_at(table, 4 + 2 * i);
            let i = partition(count, |i| value(i).is_some_and(|v| v < glyph));
            (i < count && value(i)? == glyph).then_some(i)
        }
        2 => {
            let i = partition(count, |i| {
                u16_at(table, 4 + 6 * i + 2).is_some_and(|end| end < glyph)
            });
            let range = slice(table, 4 + 6 * i, 6).filter(|_| i < count)?;
            let index = glyph.checked_sub(u16_at(range, 0)?)?;
            Some(usize::from(u16_at(range, 4)?) + usize::from(index))
        }
        _ => None,
    }
}

impl Font {
    /// Applies the replacements that are on by default. Those that are only
    /// for looks can be left out.
    pub(crate) fn substitute(&self, glyphs: &mut Vec<Glyph>, ligatures: bool) {
        let Some(table) = self.table(b"GSUB") else {
            return;
        };
        let mut steps = 0;
        for lookup in lookups(table, ligatures).unwrap_or_default() {
            let _ = apply(table, lookup, glyphs, &mut steps);
        }
    }
}

/// The numbers of the lookups to apply, in order.
fn lookups(table: &[u8], ligatures: bool) -> Option<Vec<u16>> {
    let at = |base: usize, offset: usize| {
        let offset = usize::from(u16_at(table, base + offset)?);
        (offset != 0).then_some(base + offset)
    };
    let scripts = at(0, 4)?;
    let count = usize::from(u16_at(table, scripts)?);
    let find = |tag: &[u8]| {
        (0..count).find_map(|i| {
            let record = scripts + 2 + 6 * i;
            (slice(table, record, 4)? == tag)
                .then(|| u16_at(table, record + 4))
                .flatten()
        })
    };
    let script = scripts + usize::from(find(b"latn").or_else(|| find(b"DFLT"))?);
    let language = at(script, 0)?;
    let features = at(0, 6)?;
    let mut lookups = Vec::new();
    for i in 0..usize::from(u16_at(table, language + 4)?) {
        let index = usize::from(u16_at(table, language + 6 + 2 * i)?);
        let record = slice(table, features + 2 + 6 * index, 6)?;
        let wanted = match &record[..4] {
            b"ccmp" | b"rlig" => true,
            b"liga" | b"clig" => ligatures,
            _ => false,
        };
        if wanted && lookups.len() < MAX_LOOKUPS {
            let feature = features + usize::from(u16_at(record, 4)?);
            let count = usize::from(u16_at(table, feature + 2)?);
            lookups.extend(
                (0..count.min(MAX_LOOKUPS)).map_while(|i| u16_at(table, feature + 4 + 2 * i)),
            );
        }
    }
    lookups.sort_unstable();
    lookups.dedup();
    Some(lookups)
}

fn apply(table: &[u8], lookup: u16, glyphs: &mut Vec<Glyph>, steps: &mut u32) -> Option<()> {
    let list = usize::from(u16_at(table, 8)?);
    let lookup = list + usize::from(u16_at(table, list + 2 + 2 * usize::from(lookup))?);
    let kind = u16_at(table, lookup)?;
    let count = usize::from(u16_at(table, lookup + 4)?).min(MAX_SUBTABLES);
    let mut subtables = Vec::new();
    for i in 0..count {
        let mut start = lookup + usize::from(u16_at(table, lookup + 6 + 2 * i)?);
        let mut kind = kind;
        if kind == 7 {
            kind = u16_at(table, start + 2)?;
            start = start.checked_add(u32_at(table, start + 4)? as usize)?;
        }
        if let Some(subtable) = table.get(start..) {
            subtables.push((kind, subtable));
        }
    }
    let mut i = 0;
    while i < glyphs.len() {
        for (kind, subtable) in &subtables {
            *steps += 1;
            if *steps > MAX_STEPS {
                return None;
            }
            let done = match kind {
                1 => single(subtable, &mut glyphs[i]),
                4 => ligature(subtable, glyphs, i, steps),
                _ => None,
            };
            if done.is_some() {
                break;
            }
        }
        i += 1;
    }
    Some(())
}

/// The part of a subtable that an offset inside it points to.
fn part(table: &[u8], position: usize) -> Option<&[u8]> {
    table.get(usize::from(u16_at(table, position)?)..)
}

fn single(table: &[u8], glyph: &mut Glyph) -> Option<()> {
    let index = coverage(part(table, 2)?, glyph.0)?;
    glyph.0 = match u16_at(table, 0)? {
        1 => glyph.0.wrapping_add(u16_at(table, 4)?),
        2 => u16_at(table, 6 + 2 * index)?,
        _ => return None,
    };
    Some(())
}

fn ligature(table: &[u8], glyphs: &mut Vec<Glyph>, at: usize, steps: &mut u32) -> Option<()> {
    let index = coverage(part(table, 2)?, glyphs[at].0)?;
    let set = part(table, 6 + 2 * index)?;
    for i in 0..usize::from(u16_at(set, 0)?) {
        *steps += 1;
        let ligature = part(set, 2 + 2 * i)?;
        let count = usize::from(u16_at(ligature, 2)?);
        let rest = glyphs.get(at + 1..at + count).unwrap_or_default();
        let matches = count > 0
            && rest.len() == count - 1
            && rest
                .iter()
                .enumerate()
                .all(|(k, glyph)| u16_at(ligature, 4 + 2 * k) == Some(glyph.0));
        if matches {
            glyphs[at].0 = u16_at(ligature, 0)?;
            glyphs.drain(at + 1..at + count);
            return Some(());
        }
    }
    None
}
