//! Moving glyphs: kerning, marks, and letters that connect at an angle.

use super::table::{Buffer, Filter, Layout, class, coverage, part};
use super::{Feature, Glyph, Kind, Options};
use crate::drawing::Point;
use crate::font::reader::{i16_at, u16_at};
use crate::font::search;

/// From this distance on, the way to a letter is not added up for each of its
/// marks.
const FAR: usize = 64;

/// Where a glyph goes, compared to the end of the one before it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Position {
    pub(super) advance: f64,
    pub(super) x: f64,
    pub(super) y: f64,
    /// Its place can be relative to that of another glyph.
    link: Option<Link>,
}

/// The other glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Link {
    /// The letter that a mark is on, or another mark.
    Base(usize),
    /// A letter that is connected. It only decides about the height.
    Neighbour(usize),
}

impl Position {
    pub(super) fn new(advance: f64) -> Self {
        Self {
            advance,
            ..Self::default()
        }
    }
}

/// Turns places that are relative to other glyphs into normal ones.
pub(super) fn follow(positions: &mut [Position], right_to_left: bool) {
    // The way from the first glyph to the start of each, if one is far away.
    let mut starts: Vec<f64> = Vec::new();
    let mut path = Vec::new();
    for start in 0..positions.len() {
        let mut i = start;
        while let Some(link) = positions[i].link.take() {
            path.push((i, link));
            i = match link {
                Link::Base(other) | Link::Neighbour(other) => other,
            };
        }
        for (i, link) in path.drain(..).rev() {
            match link {
                Link::Neighbour(other) => positions[i].y += positions[other].y,
                Link::Base(base) => {
                    let sum = |positions: &[Position]| -> f64 {
                        positions.iter().map(|position| position.advance).sum()
                    };
                    let between = if i - base > FAR {
                        if starts.is_empty() {
                            starts.push(0.0);
                            starts.extend(positions.iter().scan(0.0, |sum, position| {
                                *sum += position.advance;
                                Some(*sum)
                            }));
                        }
                        if right_to_left {
                            starts[i + 1] - starts[base + 1]
                        } else {
                            starts[base] - starts[i]
                        }
                    } else if right_to_left {
                        sum(&positions[base + 1..=i])
                    } else {
                        -sum(&positions[base..i])
                    };
                    positions[i].x += positions[base].x + between;
                    positions[i].y += positions[base].y;
                }
            }
        }
    }
}

impl Layout<'_> {
    /// Applies the rules for the same features as before.
    pub(super) fn position(&mut self, buffer: &mut Buffer, options: Options, features: &[Feature]) {
        self.right_to_left = options.right_to_left;
        self.apply_features(buffer, features);
    }

    /// Applies a rule. Returns where to go on.
    pub(super) fn position_at(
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
        match kind {
            1 => {
                let values = u16_at(table, 4)?;
                let at = match format {
                    1 => 6,
                    2 => 8 + index * size(values),
                    _ => return None,
                };
                self.shift(table, at, values, &mut buffer.positions[i])?;
                Some(i + 1)
            }
            2 => {
                let next = buffer.next(i, filter);
                self.steps((next.unwrap_or(buffer.glyphs.len()) - i) / 16)?;
                let next = next?;
                let other = buffer.glyphs[next].id;
                let values = [u16_at(table, 4)?, u16_at(table, 6)?];
                let sizes = values.map(size);
                let (table, at) = match format {
                    1 => {
                        let set = part(table, 10 + 2 * index)?;
                        let record = 2 + sizes[0] + sizes[1];
                        let count = usize::from(u16_at(set, 0)?);
                        let place = |k: usize| 2 + k * record;
                        let k = search(count, |k| Some(u16_at(set, place(k))?.cmp(&other)))?;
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
                self.shift(table, at, values[0], &mut buffer.positions[i])?;
                self.shift(table, at + sizes[0], values[1], &mut buffer.positions[next])?;
                // The second one can start another pair if it did not move.
                Some(if values[1] == 0 { next } else { next + 1 })
            }
            3 => self.connect(table, filter, buffer, i, index),
            4..=6 => self.attach(kind, table, filter, buffer, i, index),
            _ => None,
        }
    }

    /// Puts the start of a letter where the one before it ends.
    fn connect(
        &mut self,
        table: &[u8],
        filter: Filter,
        buffer: &mut Buffer,
        i: usize,
        index: usize,
    ) -> Option<usize> {
        let records = part(table, 2)?;
        let entry = self.anchor(table, 6 + 4 * index)?;
        let last = buffer.previous(i, filter);
        self.steps((i - last.unwrap_or(0)) / 16)?;
        let last = last?;
        let last_index = coverage(records, buffer.glyphs[last].id)?;
        let exit = self.anchor(table, 6 + 4 * last_index + 2)?;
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
        if filter.flags & 1 != 0 {
            self.link_heights(positions, last, i, entry.y - exit.y)?;
        } else {
            self.link_heights(positions, i, last, exit.y - entry.y)?;
        }
        Some(i + 1)
    }

    /// Makes the height of a letter depend on that of a neighbour. If it
    /// already depends on another one, that one depends on this letter from now
    /// on.
    fn link_heights(
        &mut self,
        positions: &mut [Position],
        letter: usize,
        neighbour: usize,
        by: f64,
    ) -> Option<()> {
        let mut last = letter;
        let mut y = positions[letter].y;
        let mut link = positions[letter].link.take();
        let mut count = 0;
        while let Some(Link::Neighbour(other)) = link
            && other != neighbour
        {
            link = positions[other].link.replace(Link::Neighbour(last));
            y = std::mem::replace(&mut positions[other].y, -y);
            last = other;
            count += 1;
        }
        positions[letter].link = Some(Link::Neighbour(neighbour));
        positions[letter].y = by;
        if positions[neighbour].link == Some(Link::Neighbour(letter)) {
            positions[neighbour].link = None;
            positions[neighbour].y = 0.0;
        }
        self.steps(count / 4)
    }

    /// Puts a mark on a letter, on a part of a ligature, or on another mark.
    fn attach(
        &mut self,
        kind: u16,
        table: &[u8],
        filter: Filter,
        buffer: &mut Buffer,
        i: usize,
        index: usize,
    ) -> Option<usize> {
        let marks = part(table, 8)?;
        let bases = part(table, 10)?;
        let classes = usize::from(u16_at(table, 6)?);
        let class = usize::from(u16_at(marks, 2 + 4 * index)?);
        let mark_anchor = self.anchor(marks, 2 + 4 * index + 2)?;
        if class >= classes {
            return None;
        }
        let glyphs = &buffer.glyphs;
        let covered = |i: usize| coverage(part(table, 4)?, glyphs[i].id);
        let is_letter =
            |glyph: &Glyph| glyph.kind != Kind::Mark && !filter.passes(glyph.hidden, false);
        let mark = &glyphs[i];
        let base = match kind {
            4 => (0..i).rev().find(|base| {
                is_letter(&glyphs[*base])
                    && (is_first_part(glyphs, *base) || covered(*base).is_some())
            }),
            5 => (0..i).rev().find(|base| is_letter(&glyphs[*base])),
            _ => buffer.previous(i, filter.for_marks()),
        };
        // Usually, it is close.
        self.steps((i - base.unwrap_or(0)) / 8)?;
        let base = base?;
        if kind == 6 {
            // Marks on different letters of a ligature have nothing to do with
            // each other, but a mark can be a ligature itself.
            let glyph = &glyphs[base];
            let is_ligature = |glyph: &Glyph| glyph.ligature != 0 && glyph.component == 0;
            let fits = if glyph.ligature == mark.ligature {
                glyph.ligature == 0 || glyph.component == mark.component
            } else {
                is_ligature(glyph) || is_ligature(mark)
            };
            if glyph.kind != Kind::Mark || !fits {
                return None;
            }
        }
        let base_index = covered(base)?;
        let base_anchor = if kind == 5 {
            let ligature = part(bases, 2 + 2 * base_index)?;
            let count = usize::from(u16_at(ligature, 0)?);
            let is_on_part = mark.ligature != 0 && mark.ligature == glyphs[base].ligature;
            let component = match mark.component {
                component if is_on_part && component > 0 => component.min(count),
                _ => count,
            };
            let row = component.checked_sub(1)?;
            self.anchor(ligature, 2 + 2 * (row * classes + class))?
        } else {
            self.anchor(bases, 2 + 2 * (base_index * classes + class))?
        };
        let position = &mut buffer.positions[i];
        position.link = Some(Link::Base(base));
        position.x = base_anchor.x - mark_anchor.x;
        position.y = base_anchor.y - mark_anchor.y;
        Some(i + 1)
    }

    /// The point that an offset leads to.
    fn anchor(&self, table: &[u8], position: usize) -> Option<Point> {
        let anchor = part(table, position)?;
        let can_change = u16_at(anchor, 0)? == 3;
        let value = |i: usize| {
            let value = f64::from(i16_at(anchor, 2 + 2 * i)?);
            let change = can_change.then(|| self.change(anchor, 6 + 2 * i));
            Some(value + change.unwrap_or(0.0))
        };
        Some(Point {
            x: value(0)?,
            y: value(1)?,
        })
    }

    /// Changes a position by the values at some place.
    fn shift(&self, table: &[u8], at: usize, values: u16, position: &mut Position) -> Option<()> {
        // After the values, there can be offsets to how much they change.
        let place = |bit: u32| {
            let is_there = values & 1 << bit != 0;
            is_there.then(|| at + size(values & ((1 << bit) - 1)))
        };
        for (bit, value) in (0..).zip([&mut position.x, &mut position.y, &mut position.advance]) {
            if let Some(at) = place(bit) {
                *value += f64::from(i16_at(table, at)?);
            }
            if let Some(at) = place(bit + 4) {
                *value += self.change(table, at);
            }
        }
        Some(())
    }
}

/// If rules made several glyphs of one, marks are on the first of them.
fn is_first_part(glyphs: &[Glyph], i: usize) -> bool {
    let glyph = &glyphs[i];
    let is_next = |last: &Glyph| {
        last.kind != Kind::Mark
            && last.is_multiplied
            && last.ligature == glyph.ligature
            && last.component + 1 == glyph.component
    };
    !glyph.is_multiplied || i == 0 || !is_next(&glyphs[i - 1])
}

/// How many bytes there are for a set of values.
fn size(values: u16) -> usize {
    2 * (values & 0xff).count_ones() as usize
}

#[cfg(test)]
mod tests {
    use crate::font::sample::{Sample, coverage, ligature, rules, table, words};

    /// Where the glyphs of a text go: their advance and their shift. The
    /// letters from "a" on are the glyphs from one on, and there are two marks
    /// after "z". All are 1000 wide, except for the marks.
    fn place(rule: (i32, i32, Vec<u8>), feature: &[u8; 4], text: &str) -> Vec<[f64; 3]> {
        let mut font = Sample::new("abcdefghijklmnopqrstuvwxyz\u{301}\u{302}");
        for mark in ['\u{301}', '\u{302}'] {
            font = font.with_box(mark, [0, 700, 100, 800], 0);
        }
        let joined = rules(
            b"latn",
            &[(b"liga", &[0])],
            vec![(4, 8, ligature(&[1, 2], 3).2)],
        );
        let places = rules(b"latn", &[(feature, &[0])], vec![rule]);
        let font = font.with(b"GSUB", joined).with(b"GPOS", places);
        let placed = font.place(text).into_iter();
        placed
            .map(|placed| [placed.advance, placed.x, placed.y])
            .collect()
    }

    const NORMAL: [f64; 3] = [1000.0, 0.0, 0.0];

    #[test]
    fn single_glyphs() {
        let one = table![1, coverage(&[4]), 0b0111, 10, 20, 30];
        let moved = [1030.0, 10.0, 20.0];
        assert_eq!(place((1, 0, one), b"kern", "dxd"), [moved, NORMAL, moved]);
        // Each one can have its own values.
        let several = table![2, coverage(&[4, 5]), 0b0100, 2, -30, 40];
        let [first, second] = [970.0, 1040.0].map(|advance| [advance, 0.0, 0.0]);
        assert_eq!(
            place((1, 0, several), b"dist", "dex"),
            [first, second, NORMAL]
        );
    }

    #[test]
    fn pairs() {
        let set = || table![1, 5, -100];
        let glyphs = || table![1, coverage(&[4]), 0b0100, 0, 1, set()];
        let first = [900.0, 0.0, 0.0];
        let placed = place((2, 0, glyphs()), b"kern", "deed");
        assert_eq!(placed, [first, NORMAL, NORMAL, NORMAL]);
        // The same with classes: both letters are in class one.
        let classes = || words(&[1, 4, 2, 1, 1]);
        let values = &[0, 0, 0, -100][..];
        let by_class = table![
            2,
            coverage(&[4, 5]),
            0b0100,
            0,
            classes(),
            classes(),
            2,
            2,
            values
        ];
        let placed = place((2, 0, by_class), b"kern", "dedx");
        assert_eq!(placed, [first, first, NORMAL, NORMAL]);
        // Marks in between do not matter if the flags say so.
        let placed = place((2, 8, glyphs()), b"kern", "d\u{301}e");
        assert_eq!((placed[0][0], placed[2][0]), (900.0, 1000.0));
    }

    fn anchor(x: i32, y: i32) -> Vec<u8> {
        words(&[1, x, y])
    }

    #[test]
    fn letters_that_connect() {
        // The way in is at 100, 50, and the way out at 800, 150.
        let rule = || table![1, coverage(&[4]), 1, anchor(100, 50), anchor(800, 150)];
        let placed = place((3, 0, rule()), b"curs", "ddd");
        let steps = [
            [800.0, 0.0, 0.0],
            [700.0, -100.0, 100.0],
            [900.0, -100.0, 200.0],
        ];
        assert_eq!(placed, steps);
        // With this flag, the last one is on the line.
        let placed = place((3, 1, rule()), b"curs", "ddd");
        assert_eq!([0, 1, 2].map(|i| placed[i][2]), [-200.0, -100.0, 0.0]);
    }

    #[test]
    fn marks_on_letters() {
        // The first mark belongs above, and the second one below. The points
        // where they are attached are 50 away from their left side.
        let marks = || {
            let coverage = coverage(&[27, 28]);
            let anchors = table![2, 0, anchor(50, 700), 1, anchor(50, 800)];
            (coverage, anchors)
        };
        let points = || table![1, anchor(500, 710), anchor(400, 0)];
        let (list, anchors) = marks();
        let on_letters = table![1, list, coverage(&[4]), 2, anchors, points()];
        let placed = place((4, 0, on_letters), b"mark", "d\u{301}\u{302}");
        assert_eq!(placed[1], [0.0, -550.0, 10.0]);
        assert_eq!(placed[2], [0.0, -650.0, -800.0]);

        // The letters "a" and "b" become "c", which has points for both.
        let (list, anchors) = marks();
        let parts = [250, 750].map(|x| [anchor(x, 700), anchor(x, 0)]);
        let [[a, b], [c, d]] = parts;
        let points = table![1, table![2, a, b, c, d]];
        let on_parts = table![1, list, coverage(&[3]), 2, anchors, points];
        let rule = (5, 0, on_parts);
        let x = |text: &str| place(rule.clone(), b"mark", text)[1][1];
        assert_eq!(x("a\u{301}b"), 250.0 - 50.0 - 1000.0);
        assert_eq!(x("ab\u{301}"), 750.0 - 50.0 - 1000.0);
    }

    #[test]
    fn marks_on_marks() {
        let marks = table![1, 0, anchor(50, 700)];
        let points = table![1, anchor(50, 900)];
        let rule = table![1, coverage(&[28]), coverage(&[27]), 1, marks, points];
        let placed = place((6, 0, rule.clone()), b"mkmk", "d\u{301}\u{302}");
        assert_eq!([placed[1][2], placed[2][2]], [0.0, 200.0]);
        // It has to be right behind the other one.
        let placed = place((6, 0, rule), b"mkmk", "d\u{302}\u{301}");
        assert_eq!([placed[1][2], placed[2][2]], [0.0, 0.0]);
    }
}
