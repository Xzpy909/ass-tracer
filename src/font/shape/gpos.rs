//! Moving glyphs: kerning, marks, and letters that connect at an angle.

use super::table::{Buffer, Layout, Lookup, class, coverage, part};
use super::{Kind, Options};
use crate::drawing::Point;
use crate::font::reader::{i16_at, u16_at};

/// Where a glyph goes, compared to the end of the one before it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Position {
    pub(super) advance: f64,
    pub(super) x: f64,
    pub(super) y: f64,
    /// The glyph that a mark sits on. Its place is relative to that one.
    pub(super) base: Option<usize>,
    /// The neighbour whose height decides about the height of this one.
    pub(super) neighbour: Option<usize>,
}

/// Turns places that are relative to other glyphs into normal ones.
pub(super) fn follow(positions: &mut [Position], right_to_left: bool) {
    // Neighbours can be on either side, but all of a line are on the same.
    let indices = 0..positions.len();
    let mut take = |i: usize, is_wanted: fn(usize, usize) -> bool| {
        if let Some(other) = positions[i].neighbour.filter(|other| is_wanted(*other, i)) {
            positions[i].y += positions[other].y;
        }
    };
    indices.clone().rev().for_each(|i| take(i, |a, b| a > b));
    indices.clone().for_each(|i| take(i, |a, b| a < b));
    for i in indices {
        let Some(base) = positions[i].base.filter(|base| *base < i) else {
            continue;
        };
        let between = if right_to_left {
            positions[base + 1..=i].iter().map(|p| p.advance).sum()
        } else {
            -positions[base..i].iter().map(|p| p.advance).sum::<f64>()
        };
        positions[i].x += positions[base].x + between;
        positions[i].y += positions[base].y;
    }
}

impl Layout<'_> {
    /// Applies the rules that are on by default. Returns whether there are any
    /// for kerning, which is only used if it is wanted.
    pub(super) fn position(&mut self, buffer: &mut Buffer, options: Options) -> bool {
        let features = self.features(options);
        let lookups = Self::lookups(&features, |tag| match tag {
            b"mark" | b"mkmk" | b"curs" | b"dist" | b"abvm" | b"blwm" => true,
            b"kern" => options.kerning,
            _ => false,
        });
        self.right_to_left = options.right_to_left;
        for lookup in lookups {
            let _ = self.apply(lookup, buffer, |_| true);
        }
        features.iter().any(|(tag, _)| tag == b"kern")
    }

    /// Applies a rule. Returns where to go on.
    pub(super) fn position_at(
        &mut self,
        kind: u16,
        table: &[u8],
        lookup: &Lookup,
        buffer: &mut Buffer,
        i: usize,
    ) -> Option<usize> {
        let id = buffer.glyphs[i].id;
        let format = u16_at(table, 0)?;
        let index = coverage(part(table, 2)?, id)?;
        match kind {
            1 => {
                let values = u16_at(table, 4)?;
                let at = match format {
                    1 => 6,
                    2 => 8 + index * size(values),
                    _ => return None,
                };
                shift(table, at, values, &mut buffer.positions[i])?;
                Some(i + 1)
            }
            2 => {
                let next = buffer.next(i, lookup)?;
                let other = buffer.glyphs[next].id;
                let values = [u16_at(table, 4)?, u16_at(table, 6)?];
                let sizes = values.map(size);
                let (table, at) = match format {
                    1 => {
                        let set = part(table, 10 + 2 * index)?;
                        let record = 2 + sizes[0] + sizes[1];
                        let count = usize::from(u16_at(set, 0)?);
                        let place = |k: usize| 2 + k * record;
                        let k = crate::font::partition(count, |k| {
                            u16_at(set, place(k)).is_some_and(|id| id < other)
                        });
                        if k >= count || u16_at(set, place(k))? != other {
                            return None;
                        }
                        (set, place(k) + 2)
                    }
                    2 => {
                        let first = class(part(table, 8)?, id);
                        let second = class(part(table, 10)?, other);
                        let counts = (u16_at(table, 12)?, u16_at(table, 14)?);
                        if first >= counts.0 || second >= counts.1 {
                            return None;
                        }
                        let row = usize::from(first) * usize::from(counts.1);
                        let record = row + usize::from(second);
                        (table, 16 + record * (sizes[0] + sizes[1]))
                    }
                    _ => return None,
                };
                shift(table, at, values[0], &mut buffer.positions[i])?;
                shift(table, at + sizes[0], values[1], &mut buffer.positions[next])?;
                // The second one can start another pair if it did not move.
                Some(if values[1] == 0 { next } else { next + 1 })
            }
            3 => self.connect(table, lookup, buffer, i, index),
            4..=6 => attach(kind, table, lookup, buffer, i, index),
            _ => None,
        }
    }

    /// Puts the start of a letter where the one before it ends.
    fn connect(
        &mut self,
        table: &[u8],
        lookup: &Lookup,
        buffer: &mut Buffer,
        i: usize,
        index: usize,
    ) -> Option<usize> {
        let records = part(table, 2)?;
        let entry = anchor(table, 6 + 4 * index)?;
        let last = buffer.previous(i, lookup)?;
        let last_index = coverage(records, buffer.glyphs[last].id)?;
        let exit = anchor(table, 6 + 4 * last_index + 2)?;
        let positions = &mut buffer.positions;
        if self.right_to_left {
            let by = exit.x + positions[last].x;
            positions[last].advance -= by;
            positions[last].x -= by;
            positions[i].advance = entry.x + positions[i].x;
        } else {
            positions[last].advance = exit.x + positions[last].x;
            let by = entry.x + positions[i].x;
            positions[i].advance -= by;
            positions[i].x -= by;
        }
        // The flag says that the last letter stays on the baseline.
        if lookup.flags & 1 != 0 {
            positions[last].neighbour = Some(i);
            positions[last].y = entry.y - exit.y;
        } else {
            positions[i].neighbour = Some(last);
            positions[i].y = exit.y - entry.y;
        }
        Some(i + 1)
    }
}

/// Puts a mark on a letter, on a part of a ligature, or on another mark.
fn attach(
    kind: u16,
    table: &[u8],
    lookup: &Lookup,
    buffer: &mut Buffer,
    i: usize,
    index: usize,
) -> Option<usize> {
    let marks = part(table, 8)?;
    let bases = part(table, 10)?;
    let classes = usize::from(u16_at(table, 6)?);
    let class = usize::from(u16_at(marks, 2 + 4 * index)?);
    let mark_anchor = anchor(marks, 2 + 4 * index + 2)?;
    if class >= classes {
        return None;
    }
    let glyphs = &buffer.glyphs;
    let base = if kind == 6 {
        let base = buffer.previous(i, lookup)?;
        let (a, b) = (&glyphs[base], &glyphs[i]);
        // Marks on different letters of a ligature have nothing to do with
        // each other.
        let same = a.ligature == b.ligature && a.component == b.component;
        if a.kind != Kind::Mark || !(same || a.ligature == 0 || b.ligature == 0) {
            return None;
        }
        base
    } else {
        (0..i).rev().find(|base| glyphs[*base].kind != Kind::Mark)?
    };
    let base_index = coverage(part(table, 4)?, glyphs[base].id)?;
    let base_anchor = if kind == 5 {
        let ligature = part(bases, 2 + 2 * base_index)?;
        let count = usize::from(u16_at(ligature, 0)?);
        let (glyph, mark) = (&glyphs[base], &glyphs[i]);
        let component = if glyph.ligature != 0 && glyph.ligature == mark.ligature {
            mark.component.min(count)
        } else {
            count
        };
        let row = component.checked_sub(1)?;
        anchor(ligature, 2 + 2 * (row * classes + class))?
    } else {
        anchor(bases, 2 + 2 * (base_index * classes + class))?
    };
    let position = &mut buffer.positions[i];
    position.base = Some(base);
    position.x = base_anchor.x - mark_anchor.x;
    position.y = base_anchor.y - mark_anchor.y;
    Some(i + 1)
}

/// The point that an offset leads to.
fn anchor(table: &[u8], position: usize) -> Option<Point> {
    let anchor = part(table, position)?;
    Some(Point {
        x: f64::from(i16_at(anchor, 2)?),
        y: f64::from(i16_at(anchor, 4)?),
    })
}

/// How many bytes there are for a set of values.
fn size(values: u16) -> usize {
    2 * (values & 0xff).count_ones() as usize
}

/// Changes a position by the values at some place.
fn shift(table: &[u8], mut at: usize, values: u16, position: &mut Position) -> Option<()> {
    for bit in 0..3 {
        if values & 1 << bit != 0 {
            let value = f64::from(i16_at(table, at)?);
            at += 2;
            match bit {
                0 => position.x += value,
                1 => position.y += value,
                _ => position.advance += value,
            }
        }
    }
    Some(())
}
