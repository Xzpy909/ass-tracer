//! Replacing glyphs with others, for ligatures such as "fi" and for letters
//! that connect.

use super::Kind;
use super::table::{
    Buffer, Filter, Layout, Numbers, Side, counted, coverage, covers, ligatures, part,
};
use crate::font::reader::u16_at;

impl Layout<'_> {
    /// Applies a rule. Returns where to go on.
    pub(super) fn replace_at(
        &mut self,
        kind: u16,
        table: &[u8],
        filter: Filter,
        buffer: &mut Buffer,
        i: usize,
    ) -> Option<usize> {
        let id = buffer.glyphs[i].id;
        let format = u16_at(table, 0)?;
        let index = coverage(part(table, 2)?, id)?;
        let new = match kind {
            1 => match format {
                1 => id.wrapping_add(u16_at(table, 4)?),
                2 => u16_at(table, 6 + 2 * index)?,
                _ => return None,
            },
            2 => {
                let (new, _) = counted(part(table, 6 + 2 * index)?, 0, 0)?;
                return multiply(buffer, i, new);
            }
            // There is a choice.
            3 => {
                let set = part(table, 6 + 2 * index)?;
                let count = u32::from(u16_at(set, 0)?);
                let choice = match filter.is_random() {
                    true => self.random().checked_rem(count)?,
                    false => 0,
                };
                u16_at(set, 2 + 2 * choice as usize)?
            }
            4 => {
                let matches = |id: u16, number: u16| id == number;
                let mut rules = ligatures(part(table, 6 + 2 * index)?);
                let (new, places) = rules.find_map(|(new, parts)| {
                    self.step()?;
                    let places = self.find(filter, buffer, i, parts, &matches, Side::Input)?;
                    Some((new, places))
                })?;
                if !places.is_empty() {
                    join(buffer, i, &places, new);
                    return Some(i + 1);
                }
                new
            }
            // The only kind that goes from the end to the start.
            8 => {
                let (before, at) = counted(table, 4, 0)?;
                let (after, at) = counted(table, at, 0)?;
                let is_covered = |id: u16, offset: u16| covers(table, offset, id);
                self.find(filter, buffer, i, before, &is_covered, Side::Before)?;
                self.find(filter, buffer, i, after, &is_covered, Side::After)?;
                u16_at(table, at + 2 + 2 * index)?
            }
            _ => return None,
        };
        buffer.replace(i, new, buffer.glyphs[i].kind);
        Some(i + 1)
    }
}

/// Puts any number of glyphs in the place of one. Returns where to go on.
fn multiply(buffer: &mut Buffer, i: usize, new: Numbers) -> Option<usize> {
    let count = new.iter().len();
    if count == 0 {
        buffer.glyphs.remove(i);
        return Some(i);
    }
    if !buffer.can_grow(count - 1) {
        return None;
    }
    let glyph = buffer.glyphs[i].clone();
    let kind = match glyph.kind {
        Kind::Ligature if count > 1 => Kind::Base,
        kind => kind,
    };
    let copies = (1..count).map(|_| glyph.clone());
    buffer.glyphs.splice(i + 1..i + 1, copies);
    for (k, id) in new.iter().enumerate() {
        buffer.replace(i + k, id, kind);
        let glyph = &mut buffer.glyphs[i + k];
        glyph.is_multiplied |= count > 1;
        if glyph.ligature == 0 {
            glyph.component = k;
        }
    }
    Some(i + count)
}

/// Puts one glyph in the place of several.
pub(super) fn join(buffer: &mut Buffer, i: usize, places: &[usize], new: u16) {
    let end = places.last().map_or(i, |last| *last);
    buffer.merge_clusters(i..end + 1);
    let glyphs = &mut buffer.glyphs;
    let kind = glyphs[i].kind;
    let only_marks = places.iter().all(|place| glyphs[*place].kind == Kind::Mark);
    // A letter with a mark is still a letter, and several marks are a mark.
    let is_ligature = !only_marks || !matches!(kind, Kind::Base | Kind::Mark);
    if is_ligature {
        buffer.ligatures += 1;
        let ligature = buffer.ligatures;
        let mut last = (glyphs[i].ligature, glyphs[i].parts);
        let mut parts = last.1;
        // Marks in between stay, and remember their letter. So do those after
        // it that are on a part of the last glyph.
        for (place, glyph) in glyphs.iter_mut().enumerate().skip(i + 1) {
            if places.contains(&place) {
                last = (glyph.ligature, glyph.parts);
                parts += last.1;
            } else if place < end
                || (glyph.component != 0 && glyph.ligature != 0 && glyph.ligature == last.0)
            {
                let component = match glyph.component {
                    0 => last.1,
                    component => component.min(last.1),
                };
                glyph.component = parts - last.1 + component;
                glyph.ligature = ligature;
            } else {
                break;
            }
        }
        glyphs[i].ligature = ligature;
        glyphs[i].component = 0;
        glyphs[i].parts = parts;
    }
    buffer.replace(i, new, if is_ligature { Kind::Ligature } else { kind });
    buffer.glyphs[i].is_ligated = true;
    buffer.glyphs[i].is_multiplied = false;
    for place in places.iter().rev() {
        buffer.glyphs.remove(*place);
    }
}
