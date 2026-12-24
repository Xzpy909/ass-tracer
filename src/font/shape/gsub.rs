//! Replacing glyphs with others, for ligatures such as "fi" and for letters
//! that connect.

use super::table::{Buffer, Layout, Lookup, counted, coverage, covers, part};
use super::{Form, Kind, Options};
use crate::font::reader::u16_at;

impl Layout<'_> {
    /// Applies the replacements that are on by default.
    pub(super) fn substitute(&mut self, buffer: &mut Buffer, options: Options) {
        let features = self.features(options);
        let connects = buffer.glyphs.iter().any(|glyph| glyph.form.is_some());
        let mut stage = |tags: &[&[u8; 4]], form: Option<Form>| {
            for lookup in Self::lookups(&features, |tag| tags.contains(&tag)) {
                let _ = self.apply(lookup, buffer, |glyph| form.is_none() || glyph.form == form);
            }
        };
        let direction: [&[u8; 4]; 2] = if options.right_to_left {
            [b"rtla", b"rtlm"]
        } else {
            [b"ltra", b"ltrm"]
        };
        let looks: [&[u8; 4]; 2] = if options.ligatures {
            [b"liga", b"clig"]
        } else {
            [b"rlig"; 2]
        };
        if !connects {
            let first = [b"ccmp", b"locl", b"rlig", b"calt", b"rclt"];
            let tags: Vec<&[u8; 4]> = first.into_iter().chain(direction).chain(looks).collect();
            stage(&tags, None);
            return;
        }
        // Letters get their form before they turn into ligatures.
        stage(&direction, None);
        stage(&[b"ccmp", b"locl"], None);
        stage(&[b"isol"], Some(Form::Isolated));
        stage(&[b"fina"], Some(Form::Final));
        stage(&[b"medi"], Some(Form::Medial));
        stage(&[b"init"], Some(Form::Initial));
        stage(&[b"rlig"], None);
        stage(&[b"calt", b"rclt"], None);
        if options.ligatures {
            stage(&looks, None);
        }
        stage(&[b"mset"], None);
    }

    /// Applies a rule. Returns where to go on.
    pub(super) fn replace_at(
        &mut self,
        kind: u16,
        table: &[u8],
        lookup: &Lookup,
        buffer: &mut Buffer,
        i: usize,
    ) -> Option<usize> {
        let id = buffer.glyphs[i].id;
        let same = buffer.glyphs[i].kind;
        let format = u16_at(table, 0)?;
        let index = coverage(part(table, 2)?, id)?;
        match kind {
            1 => {
                let new = match format {
                    1 => id.wrapping_add(u16_at(table, 4)?),
                    2 => u16_at(table, 6 + 2 * index)?,
                    _ => return None,
                };
                buffer.replace(i, new, same);
            }
            // One glyph turns into several.
            2 => {
                let (new, _) = counted(part(table, 6 + 2 * index)?, 0, 0)?;
                let Some((first, rest)) = new.split_first() else {
                    buffer.glyphs.remove(i);
                    return Some(i);
                };
                if !buffer.can_grow(rest.len()) {
                    return None;
                }
                buffer.replace(i, *first, same);
                let copy = buffer.glyphs[i].clone();
                let places = i + 1..i + 1;
                buffer
                    .glyphs
                    .splice(places, rest.iter().map(|_| copy.clone()));
                for (k, id) in rest.iter().enumerate() {
                    buffer.replace(i + 1 + k, *id, same);
                }
                return Some(i + new.len());
            }
            // There is a choice, and the first one is as good as any.
            3 => {
                let new = u16_at(part(table, 6 + 2 * index)?, 2)?;
                buffer.replace(i, new, same);
            }
            4 => return self.ligature(part(table, 6 + 2 * index)?, lookup, buffer, i),
            // The only kind that goes from the end to the start.
            8 => {
                let (before, at) = counted(table, 4, 0)?;
                let (after, at) = counted(table, at, 0)?;
                let is_covered = |id: u16, offset: u16| covers(table, offset, id);
                let rule = (&before[..], &[][..], &after[..]);
                self.find_chained(lookup, buffer, i, rule, [&is_covered; 3])?;
                buffer.replace(i, u16_at(table, at + 2 + 2 * index)?, same);
            }
            _ => return None,
        }
        Some(i + 1)
    }

    fn ligature(
        &mut self,
        set: &[u8],
        lookup: &Lookup,
        buffer: &mut Buffer,
        i: usize,
    ) -> Option<usize> {
        let matches = |id: u16, number: u16| id == number;
        for k in 0..usize::from(u16_at(set, 0)?) {
            self.step()?;
            let rule = part(set, 2 + 2 * k)?;
            let Some((parts, _)) = counted(rule, 2, 1) else {
                continue;
            };
            let Some(places) = self.find(lookup, buffer, i, &parts, &matches, true) else {
                continue;
            };
            let id = u16_at(rule, 0)?;
            let all_marks = places
                .iter()
                .chain([&i])
                .all(|place| buffer.glyphs[*place].kind == Kind::Mark);
            buffer.replace(
                i,
                id,
                if all_marks {
                    Kind::Mark
                } else {
                    Kind::Ligature
                },
            );
            let end = places.last().copied().unwrap_or(i);
            let cluster = buffer.glyphs[i].cluster;
            if !all_marks {
                buffer.ligatures += 1;
                buffer.glyphs[i].ligature = buffer.ligatures;
                buffer.glyphs[i].component = 0;
                // Marks in between stay, and remember their letter.
                let mut component = 1;
                for place in i + 1..buffer.glyphs.len() {
                    if places.contains(&place) {
                        component += 1;
                    } else if place < end || buffer.glyphs[place].kind == Kind::Mark {
                        buffer.glyphs[place].ligature = buffer.ligatures;
                        buffer.glyphs[place].component = component;
                    } else {
                        break;
                    }
                }
            }
            for glyph in &mut buffer.glyphs[i..=end] {
                glyph.cluster = cluster;
            }
            // Characters after it can belong to one of its letters.
            for place in end + 1..buffer.glyphs.len() {
                if buffer.glyphs[place].kind != Kind::Mark {
                    break;
                }
                buffer.glyphs[place].cluster = cluster;
            }
            for place in places.iter().rev() {
                buffer.glyphs.remove(*place);
            }
            return Some(i + 1);
        }
        None
    }
}
