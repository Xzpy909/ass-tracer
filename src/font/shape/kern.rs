//! The old table for kerning, which fonts without `GPOS` have.

use super::Kind;
use super::table::Buffer;
use crate::font::partition;
use crate::font::reader::{i16_at, slice, u16_at, u32_at};

/// Limit for broken or hostile fonts.
const MAX_SUBTABLES: usize = 32;

pub(super) fn apply(table: &[u8], buffer: &mut Buffer) {
    let letters = (0..buffer.glyphs.len()).filter(|i| buffer.glyphs[*i].kind != Kind::Mark);
    let letters: Vec<usize> = letters.collect();
    let subtables = subtables(table);
    for pair in letters.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let ids = (buffer.glyphs[a].id, buffer.glyphs[b].id);
        let by: f64 = subtables.iter().filter_map(|table| find(table, ids)).sum();
        // Both sides get the same share.
        buffer.positions[a].advance += by / 2.0;
        buffer.positions[b].advance += by / 2.0;
        buffer.positions[b].x += by / 2.0;
    }
}

/// The lists of pairs for horizontal text.
fn subtables(table: &[u8]) -> Vec<&[u8]> {
    let mut subtables = Vec::new();
    if u16_at(table, 0) != Some(0) {
        return subtables;
    }
    let count = usize::from(u16_at(table, 2).unwrap_or(0));
    let mut rest = table.get(4..).unwrap_or_default();
    for i in 0..count.min(MAX_SUBTABLES) {
        let (Some(length), Some(coverage)) = (u16_at(rest, 2), u16_at(rest, 4)) else {
            break;
        };
        // Pairs, horizontal, and neither limits nor vertical shifts.
        if coverage & 0xff07 == 1 {
            subtables.push(rest.get(6..).unwrap_or_default());
        }
        // The length of the last one can be too large for its field.
        if i + 1 < count {
            rest = rest.get(usize::from(length).max(6)..).unwrap_or_default();
        }
    }
    subtables
}

fn find(table: &[u8], (a, b): (u16, u16)) -> Option<f64> {
    let count = usize::from(u16_at(table, 0)?);
    let wanted = u32::from(a) << 16 | u32::from(b);
    let pair = |i: usize| u32_at(table, 8 + 6 * i);
    let i = partition(count, |i| pair(i).is_some_and(|pair| pair < wanted));
    let record = slice(table, 8 + 6 * i, 6).filter(|_| i < count)?;
    (u32_at(record, 0)? == wanted).then(|| i16_at(record, 4).map(f64::from))?
}
