//! The lists of rules in the tables `GSUB` and `GPOS`. They are read only once
//! per font, together with a rough idea of the glyphs that they are about:
//! most rules have nothing to do with most text.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};

use super::table::{part, range};
use crate::font::reader::{u16_at, u32_at};

/// The lookups of a table, by number.
#[derive(Debug)]
pub(in crate::font) struct Lookups {
    list: OnceLock<Vec<OnceLock<Lookup>>>,
    /// How many subtables and parts of their lists of glyphs can still be
    /// read, for all tables of a file.
    effort: Arc<AtomicUsize>,
}

/// A list of rules that are tried one after the other.
#[derive(Debug, Default)]
pub(super) struct Lookup {
    pub(super) flags: u16,
    pub(super) mark_set: u16,
    pub(super) subtables: Vec<Subtable>,
    /// The glyphs at which any of the rules can start.
    pub(super) starts: Digest,
}

#[derive(Debug)]
pub(super) struct Subtable {
    pub(super) kind: u16,
    /// Where it is, from the start of the table.
    pub(super) at: usize,
    pub(super) starts: Digest,
}

/// A rough list of glyphs. It can have more than it should, but never less.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Digest([u64; 3]);

impl Digest {
    /// Each number has one bit for a group of this many glyphs, as a power of
    /// two, and the same one for others that are far away.
    const GROUPS: [u32; 3] = [0, 4, 9];

    fn add(&mut self, first: u16, last: u16) {
        for (bits, group) in self.0.iter_mut().zip(Self::GROUPS) {
            let (first, last) = (first >> group, last >> group);
            let count = u32::from(last.saturating_sub(first)) + 1;
            let mask = u64::MAX >> 64u32.saturating_sub(count).min(63);
            *bits |= mask.rotate_left(u32::from(first % 64));
        }
    }

    fn merge(&mut self, other: Self) {
        for (bits, other) in self.0.iter_mut().zip(other.0) {
            *bits |= other;
        }
    }

    pub(super) fn may_have(&self, glyph: u16) -> bool {
        let mut parts = self.0.iter().zip(Self::GROUPS);
        parts.all(|(bits, group)| (bits >> ((glyph >> group) % 64)) & 1 != 0)
    }
}

impl Lookups {
    pub(in crate::font) fn new(effort: Arc<AtomicUsize>) -> Self {
        Self {
            list: OnceLock::new(),
            effort,
        }
    }

    /// A limit for broken or hostile fonts, by the size of the file. Without
    /// parts that are used again and again, much less is enough.
    pub(in crate::font) fn effort(size: usize) -> usize {
        size.saturating_add(1 << 14)
    }

    pub(super) fn get(&self, table: &[u8], is_gpos: bool, index: u16) -> Option<&Lookup> {
        let list = self.list.get_or_init(|| {
            let list = part(table, 8).unwrap_or_default();
            let count = usize::from(u16_at(list, 0).unwrap_or(0));
            (0..count.min(list.len() / 2))
                .map(|_| OnceLock::new())
                .collect()
        });
        let lookup = list.get(usize::from(index))?;
        Some(lookup.get_or_init(|| self.read(table, is_gpos, index).unwrap_or_default()))
    }

    /// Whether there is time to read more.
    fn has_time(&self, effort: usize) -> bool {
        // Several threads at once can make it a little less exact.
        let rest = self.effort.load(Relaxed).checked_sub(effort);
        self.effort.store(rest.unwrap_or(0), Relaxed);
        rest.is_some()
    }

    fn read(&self, table: &[u8], is_gpos: bool, index: u16) -> Option<Lookup> {
        let start = usize::from(u16_at(table, 8)?);
        let start = start + usize::from(u16_at(table, start + 2 + 2 * usize::from(index))?);
        let kind = u16_at(table, start)?;
        let count = usize::from(u16_at(table, start + 4)?);
        let mut lookup = Lookup {
            flags: u16_at(table, start + 2)?,
            mark_set: u16_at(table, start + 6 + 2 * count).unwrap_or(0),
            ..Lookup::default()
        };
        let extension = if is_gpos { 9 } else { 7 };
        for i in 0..count {
            let Some(offset) = u16_at(table, start + 6 + 2 * i).filter(|_| self.has_time(1)) else {
                break;
            };
            let mut at = start + usize::from(offset);
            let mut kind = Some(kind);
            if kind == Some(extension) {
                // It is somewhere else, because the offset is too large.
                kind = u16_at(table, at + 2);
                at = at.saturating_add(u32_at(table, at + 4).unwrap_or(0) as usize);
            }
            let Some((kind, subtable)) = kind.zip(table.get(at..)) else {
                continue;
            };
            if let Some(starts) = self.read_starts(subtable, kind, is_gpos) {
                lookup.starts.merge(starts);
                lookup.subtables.push(Subtable { kind, at, starts });
            }
        }
        Some(lookup)
    }

    /// The glyphs at which the rules of a subtable can start.
    fn read_starts(&self, table: &[u8], kind: u16, is_gpos: bool) -> Option<Digest> {
        let context = if is_gpos { 7 } else { 5 };
        let position = match (u16_at(table, 0)?, kind) {
            // One rule for a sequence, with a list of glyphs for each place.
            (3, kind) if kind == context => 6,
            (3, kind) if kind == context + 1 => 6 + 2 * usize::from(u16_at(table, 2)?),
            _ => 2,
        };
        let coverage = part(table, position)?;
        let mut starts = Digest::default();
        let count = usize::from(u16_at(coverage, 2)?);
        if !self.has_time(count / 8) {
            return None;
        }
        match u16_at(coverage, 0)? {
            1 => {
                for glyph in (0..count).map_while(|i| u16_at(coverage, 4 + 2 * i)) {
                    starts.add(glyph, glyph);
                }
            }
            2 => {
                for (first, last, _) in (0..count).map_while(|i| range(coverage, i)) {
                    starts.add(first, last);
                }
            }
            _ => return None,
        }
        Some(starts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digests_have_all_glyphs() {
        for (first, last) in [(3, 3), (60, 70), (0, 65535), (500, 4000), (65535, 65535)] {
            let mut digest = Digest::default();
            digest.add(first, last);
            assert!((first..=last).all(|glyph| digest.may_have(glyph)));
        }
        let mut digest = Digest::default();
        assert!((0..=65535).all(|glyph| !digest.may_have(glyph)));
        digest.add(100, 110);
        let count = (0..=65535).filter(|glyph| digest.may_have(*glyph)).count();
        assert!(count < 100, "{count}");
    }
}
