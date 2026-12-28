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
                self.steps((buffer.glyphs.len() - i) / 8)?;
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
                let set = part(table, 6 + 2 * index)?;
                self.steps(usize::from(u16_at(set, 0)?) / 16)?;
                let mut rules = ligatures(set);
                let (new, places) = rules.find_map(|(new, parts)| {
                    self.step()?;
                    let places = self.find(filter, buffer, i, parts, &matches, Side::Input)?;
                    Some((new, places))
                })?;
                if !places.is_empty() {
                    self.steps(places.len() * (buffer.glyphs.len() - i) / 8)?;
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

#[cfg(test)]
mod tests {
    use crate::font::sample::{Sample, coverage, far, ligature, rules, table, words};

    type Rule = (i32, i32, Vec<u8>);

    /// What becomes of a text with a rule. It can use the others by number.
    /// The letters from "a" on are the glyphs from one on.
    fn apply(rule: Rule, others: Vec<Rule>, text: &str) -> String {
        let rules = rules(b"latn", &[(b"ccmp", &[0])], [vec![rule], others].concat());
        let font = Sample::new("abcdefghijklmnopqrstuvwxyz\u{301}");
        font.with(b"GSUB", rules).shape(text)
    }

    #[test]
    fn one_for_one() {
        let next = table![1, coverage(&[1, 3]), 1];
        assert_eq!(apply((1, 0, next), vec![], "abc"), "bbd");
        let list = table![2, coverage(&[1, 3]), 2, 24, 25];
        assert_eq!(apply((1, 0, list.clone()), vec![], "abc"), "xby");
        // The table can be far away.
        let elsewhere = table![1, 1, far(list)];
        assert_eq!(apply((7, 0, elsewhere), vec![], "abc"), "xby");
    }

    #[test]
    fn several_for_one() {
        let several = table![1, coverage(&[1]), 1, table![3, 24, 25, 26]];
        assert_eq!(apply((2, 0, several), vec![], "bab"), "bxyzb");
        let none = table![1, coverage(&[1]), 1, table![0]];
        assert_eq!(apply((2, 0, none), vec![], "bab"), "bb");
    }

    #[test]
    fn choices() {
        let choice = table![1, coverage(&[1]), 1, table![2, 24, 25]];
        assert_eq!(apply((3, 0, choice.clone()), vec![], "aaaa"), "xxxx");
        // This feature wants a different one each time.
        let rules = rules(b"latn", &[(b"rand", &[0])], vec![(3, 0, choice)]);
        let shaped = Sample::new("abcdefghijklmnopqrstuvwxyz").with(b"GSUB", rules);
        let shaped = shaped.shape("aaaaaaaa");
        assert!(shaped.contains('x') && shaped.contains('y'), "{shaped}");
    }

    #[test]
    fn one_for_several() {
        let (kind, _, rule) = ligature(&[1, 2], 26);
        assert_eq!(apply((kind, 0, rule.clone()), vec![], "ababa"), "zza");
        // Whether marks are in the way depends on the flags.
        assert_eq!(
            apply((kind, 0, rule.clone()), vec![], "a\u{301}b"),
            "a\u{301}b"
        );
        assert_eq!(apply((kind, 8, rule), vec![], "a\u{301}b"), "z\u{301}");
        // The first rule that fits is used.
        let set = table![2, table![26, 3, 2, 3], table![25, 2, 2]];
        let rules = table![1, coverage(&[1]), 1, set];
        assert_eq!(apply((4, 0, rules), vec![], "ababc"), "yz");
    }

    #[test]
    fn rules_for_sequences() {
        // "b" becomes "x" if it is between "a" and "c".
        let single = (1, 0, table![2, coverage(&[2]), 1, 24]);
        let classes = || words(&[1, 1, 3, 1, 2, 3]);
        let ranges = || words(&[2, 3, 1, 1, 1, 2, 2, 2, 3, 3, 3]);
        let action = &[1, 1][..];
        // Each rule can be about glyphs, classes, or lists of glyphs.
        let sequence = || words(&[3, 1, 2, 3, 1, 1]);
        let whole = [
            table![1, coverage(&[1]), 1, table![1, sequence()]],
            table![2, coverage(&[1]), classes(), 2, 0, table![1, sequence()]],
            table![
                3,
                3,
                1,
                coverage(&[1]),
                coverage(&[2]),
                coverage(&[3]),
                action
            ],
        ];
        let chain = || words(&[1, 1, 1, 1, 3, 1, 0, 1]);
        let parts = [
            table![1, coverage(&[2]), 1, table![1, chain()]],
            table![
                2,
                coverage(&[2]),
                classes(),
                ranges(),
                classes(),
                3,
                0,
                0,
                table![1, chain()]
            ],
            table![
                3,
                1,
                coverage(&[1]),
                1,
                coverage(&[2]),
                1,
                coverage(&[3]),
                1,
                0,
                1
            ],
        ];
        let whole = whole.map(|rule| (5, 0, rule));
        for rule in whole.into_iter().chain(parts.map(|rule| (6, 0, rule))) {
            let result = apply(rule, vec![single.clone()], "abcabacbc");
            assert_eq!(result, "axcabacbc");
        }
    }

    #[test]
    fn sequences_can_change_their_length() {
        // The first letter becomes two, and then the last one another one.
        let two = (2, 0, table![1, coverage(&[1]), 1, table![2, 24, 25]]);
        let last = (1, 0, table![2, coverage(&[2]), 1, 26]);
        let actions = &[0, 1, 2, 2][..];
        let rule = table![3, 2, 2, coverage(&[1]), coverage(&[2]), actions];
        assert_eq!(apply((5, 0, rule), vec![two, last], "abab"), "xyzxyz");
        // Three letters become one.
        let one = ligature(&[1, 2, 3], 24);
        let last = (1, 0, table![2, coverage(&[4]), 1, 26]);
        let lists = [1, 2, 3, 4].map(|id| coverage(&[id]));
        let [a, b, c, d] = lists;
        let rule = table![3, 4, 2, a, b, c, d, 0, 1, 1, 2];
        assert_eq!(apply((5, 0, rule), vec![one, last], "abcdd"), "xzd");
    }

    #[test]
    fn from_the_end_to_the_start() {
        // What is in front of a "b" becomes one as well.
        let rule = table![1, coverage(&[1]), 0, 1, coverage(&[2]), 1, 2];
        assert_eq!(apply((8, 0, rule), vec![], "aabaacaa"), "bbbaacaa");
    }
}
