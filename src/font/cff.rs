//! Glyph shapes in the Compact Font Format, used by OpenType fonts with
//! PostScript curves.

use std::cmp::Ordering;

use super::reader::{slice, u16_at, u32_at};
use super::variations::Changes;
use crate::drawing::Point;
use crate::path::Path;

/// Limits that no real glyph reaches, against hostile fonts.
const MAX_DEPTH: u32 = 10;
const MAX_STEPS: u32 = 200_000;
const MAX_STACK: usize = 513;
/// How much of a dictionary is read. It has a few dozen entries.
const MAX_DICTIONARY: usize = 4096;

/// Where the objects of an index are: they are numbered from zero.
#[derive(Clone, Copy, Debug, Default)]
struct Index {
    count: usize,
    offset_size: usize,
    offsets: usize,
}

#[derive(Debug)]
pub(super) struct Cff {
    glyphs: Index,
    global: Index,
    /// There is one part, unless the font is of the kind for Chinese, Japanese
    /// or Korean.
    parts: Vec<Part>,
    select: Option<usize>,
    is_second: bool,
    /// Where the second version of the format says how numbers change in
    /// variable fonts.
    changes: Option<usize>,
}

/// A part of a font.
#[derive(Clone, Copy, Debug, Default)]
struct Part {
    /// Its subroutines.
    local: Index,
    /// Which list says how its numbers change.
    list: u16,
}

/// Reads the head of a list, and says where the list ends.
type ReadIndex = fn(&[u8], usize) -> Option<(Index, usize)>;

impl Index {
    /// Reads the index at the offset, and says where it ends.
    fn parse(data: &[u8], offset: usize) -> Option<(Self, usize)> {
        let count = usize::from(u16_at(data, offset)?);
        Self::with_count(data, offset + 2, count)
    }

    /// The same for the second version of the format.
    fn parse_second(data: &[u8], offset: usize) -> Option<(Self, usize)> {
        let count = u32_at(data, offset)? as usize;
        Self::with_count(data, offset + 4, count)
    }

    fn with_count(data: &[u8], offset: usize, count: usize) -> Option<(Self, usize)> {
        if count == 0 {
            return Some((Self::default(), offset));
        }
        let index = Self {
            count,
            offset_size: usize::from(*data.get(offset)?),
            offsets: offset + 1,
        };
        if !(1..=4).contains(&index.offset_size) {
            return None;
        }
        let end = index.position(data, count)?;
        Some((index, end))
    }

    fn position(&self, data: &[u8], i: usize) -> Option<usize> {
        let bytes = slice(data, self.offsets + i * self.offset_size, self.offset_size)?;
        let offset = bytes.iter().fold(0, |n, b| n << 8 | usize::from(*b));
        // Offsets count from the byte before the objects.
        let objects = self.offsets + (self.count + 1) * self.offset_size;
        (objects - 1).checked_add(offset)
    }

    fn get<'a>(&self, data: &'a [u8], i: usize) -> Option<&'a [u8]> {
        if i >= self.count {
            return None;
        }
        data.get(self.position(data, i)?..self.position(data, i + 1)?)
    }
}

/// Finds the values of an entry in a dictionary.
fn entry(dict: &[u8], wanted: u16) -> Option<Vec<f64>> {
    let dict = &dict[..dict.len().min(MAX_DICTIONARY)];
    let mut values = Vec::new();
    let mut pos = 0;
    while let Some(&byte) = dict.get(pos) {
        pos += 1;
        let next = |i: usize| dict.get(pos + i).copied().map(i32::from);
        match byte {
            0..=27 => {
                let mut operator = u16::from(byte);
                if byte == 12 {
                    operator = 0x0c00 | u16::from(*dict.get(pos)?);
                    pos += 1;
                }
                if operator == wanted {
                    return Some(values);
                }
                values.clear();
            }
            28 => {
                values.push(f64::from(u16_at(dict, pos)?.cast_signed()));
                pos += 2;
            }
            29 => {
                let bytes = slice(dict, pos, 4)?.try_into().ok()?;
                values.push(f64::from(i32::from_be_bytes(bytes)));
                pos += 4;
            }
            30 => {
                let mut text = String::new();
                'number: loop {
                    let pair = *dict.get(pos)?;
                    pos += 1;
                    for digit in [pair >> 4, pair & 15] {
                        match digit {
                            0..=9 => text.push(char::from(b'0' + digit)),
                            10 => text.push('.'),
                            11 => text.push('e'),
                            12 => text.push_str("e-"),
                            14 => text.push('-'),
                            _ => break 'number,
                        }
                    }
                }
                values.push(crate::number::float(&text));
            }
            32..=246 => values.push(f64::from(i32::from(byte) - 139)),
            247..=250 => {
                values.push(f64::from((i32::from(byte) - 247) * 256 + next(0)? + 108));
                pos += 1;
            }
            251..=254 => {
                values.push(f64::from(-(i32::from(byte) - 251) * 256 - next(0)? - 108));
                pos += 1;
            }
            _ => {}
        }
    }
    None
}

/// The first value of an entry, which is a place in the file.
fn offset(dict: &[u8], wanted: u16) -> Option<usize> {
    Some(*entry(dict, wanted)?.first()? as usize)
}

/// Reads what the glyphs of a part have in common.
fn part(data: &[u8], dict: &[u8], index: ReadIndex) -> Option<Part> {
    let private = entry(dict, 18)?;
    let (size, start) = (*private.first()? as usize, *private.get(1)? as usize);
    let dict = slice(data, start, size)?;
    let local = offset(dict, 19).and_then(|relative| index(data, start.checked_add(relative)?));
    Some(Part {
        local: local.map_or_else(Index::default, |(index, _)| index),
        list: offset(dict, 22).unwrap_or(0) as u16,
    })
}

impl Cff {
    pub(super) fn parse(data: &[u8]) -> Option<Self> {
        let header = usize::from(*data.get(2)?);
        let (_, end) = Index::parse(data, header)?;
        let (fonts, end) = Index::parse(data, end)?;
        let (_, end) = Index::parse(data, end)?;
        let (global, _) = Index::parse(data, end)?;
        let top = fonts.get(data, 0)?;
        let (glyphs, _) = Index::parse(data, offset(top, 17)?)?;
        let mut cff = Self {
            glyphs,
            global,
            parts: Vec::new(),
            select: None,
            is_second: false,
            changes: None,
        };
        if let Some(array) = offset(top, 0x0c24) {
            let (parts, _) = Index::parse(data, array)?;
            cff.select = offset(top, 0x0c25);
            cff.read_parts(data, parts, Index::parse);
        } else {
            let part = part(data, top, Index::parse);
            cff.parts.push(part.unwrap_or_default());
        }
        Some(cff)
    }

    /// Reads the second version of the format.
    pub(super) fn parse_second(data: &[u8]) -> Option<Self> {
        let header = usize::from(*data.get(2)?);
        let size = usize::from(u16_at(data, 3)?);
        let top = slice(data, header, size)?;
        let (global, _) = Index::parse_second(data, header + size)?;
        let (glyphs, _) = Index::parse_second(data, offset(top, 17)?)?;
        let (parts, _) = Index::parse_second(data, offset(top, 0x0c24)?)?;
        let mut cff = Self {
            glyphs,
            global,
            parts: Vec::new(),
            select: offset(top, 0x0c25),
            is_second: true,
            // It starts with its length.
            changes: offset(top, 24).and_then(|offset| offset.checked_add(2)),
        };
        cff.read_parts(data, parts, Index::parse_second);
        Some(cff)
    }

    fn read_parts(&mut self, data: &[u8], parts: Index, index: ReadIndex) {
        for i in 0..parts.count.min(256) {
            let part = parts.get(data, i).and_then(|dict| part(data, dict, index));
            self.parts.push(part.unwrap_or_default());
        }
    }

    /// About how many bytes were looked at to find all parts, at most.
    pub(super) fn effort(&self) -> usize {
        4 * MAX_DICTIONARY * self.parts.len()
    }

    /// Whether this is the second version of the format.
    pub(super) fn is_second(&self) -> bool {
        self.is_second
    }

    /// The part of the table about changes in variable fonts.
    pub(super) fn changes<'a>(&self, data: &'a [u8]) -> Option<&'a [u8]> {
        data.get(self.changes?..)
    }

    /// Which part of the font a glyph belongs to.
    fn part(&self, data: &[u8], glyph: u16) -> Option<usize> {
        let Some(select) = self.select else {
            return Some(0);
        };
        match *data.get(select)? {
            0 => data
                .get(select + 1 + usize::from(glyph))
                .map(|v| usize::from(*v)),
            3 => {
                let count = usize::from(u16_at(data, select + 1)?);
                // Each range ends where the next one starts.
                let start = |i: usize| u16_at(data, select + 3 + 3 * i);
                let i = super::search(count, |i| {
                    Some(if start(i + 1)? <= glyph {
                        Ordering::Less
                    } else if start(i)? > glyph {
                        Ordering::Greater
                    } else {
                        Ordering::Equal
                    })
                })?;
                data.get(select + 3 + 3 * i + 2).map(|v| usize::from(*v))
            }
            _ => None,
        }
    }

    /// Draws a glyph. Variable fonts have changes for it. The number of steps
    /// is added to `effort`.
    pub(super) fn outline(
        &self,
        data: &[u8],
        glyph: u16,
        changes: Option<Changes>,
        effort: &mut usize,
    ) -> Option<Path> {
        let part = self.part(data, glyph)?;
        let part = self.parts.get(part).copied().unwrap_or_default();
        let mut machine = Machine {
            data,
            global: self.global,
            local: part.local,
            changes,
            list: part.list,
            shares: None,
            stack: Vec::with_capacity(48),
            pen: Point::default(),
            path: Path::default(),
            hints: 0,
            // Only the first version has it.
            width_seen: self.is_second,
            steps: 0,
        };
        machine.run(self.glyphs.get(data, usize::from(glyph))?, 0);
        *effort += machine.steps as usize;
        Some(machine.path)
    }
}

/// Follows the drawing program of a glyph.
struct Machine<'a> {
    data: &'a [u8],
    global: Index,
    local: Index,
    /// How numbers change, the list that is used, and how much its changes
    /// count.
    changes: Option<Changes<'a>>,
    list: u16,
    shares: Option<Vec<f64>>,
    stack: Vec<f64>,
    pen: Point,
    path: Path,
    hints: usize,
    width_seen: bool,
    steps: u32,
}

enum Flow {
    Continue,
    Stop,
}

impl<'a> Machine<'a> {
    fn step(&mut self, dx: f64, dy: f64) -> Point {
        self.pen.x += dx;
        self.pen.y += dy;
        self.pen
    }

    fn line(&mut self, dx: f64, dy: f64) {
        let p = self.step(dx, dy);
        self.path.line_to(p);
    }

    fn curve(&mut self, d: [f64; 6]) {
        let a = self.step(d[0], d[1]);
        let b = self.step(d[2], d[3]);
        let p = self.step(d[4], d[5]);
        self.path.curve_to(a, b, p);
    }

    /// The first instruction can have the width of the glyph as an extra value.
    fn drop_width(&mut self, has_extra: bool) {
        if !self.width_seen {
            self.width_seen = true;
            if has_extra {
                self.stack.remove(0);
            }
        }
    }

    fn count_hints(&mut self) {
        self.drop_width(self.stack.len() % 2 == 1);
        self.hints += self.stack.len() / 2;
        self.stack.clear();
    }

    fn subroutine(&mut self, index: Index) -> Option<&'a [u8]> {
        let bias = match index.count {
            0..1240 => 107,
            1240..33900 => 1131,
            _ => 32768,
        };
        let number = self.stack.pop()? as i64 + bias;
        index.get(self.data, usize::try_from(number).ok()?)
    }

    fn run(&mut self, code: &'a [u8], depth: u32) -> Flow {
        self.execute(code, depth).unwrap_or(Flow::Stop)
    }

    fn execute(&mut self, code: &'a [u8], depth: u32) -> Option<Flow> {
        let mut pos = 0;
        while let Some(&byte) = code.get(pos) {
            pos += 1;
            self.steps += 1;
            if self.steps > MAX_STEPS || depth > MAX_DEPTH || self.stack.len() > MAX_STACK {
                return None;
            }
            let next = |i: usize| code.get(pos + i).copied().map(i32::from);
            match byte {
                28 => {
                    self.stack.push(f64::from(u16_at(code, pos)?.cast_signed()));
                    pos += 2;
                    continue;
                }
                32..=246 => {
                    self.stack.push(f64::from(i32::from(byte) - 139));
                    continue;
                }
                247..=250 => {
                    let value = (i32::from(byte) - 247) * 256 + next(0)? + 108;
                    self.stack.push(f64::from(value));
                    pos += 1;
                    continue;
                }
                251..=254 => {
                    let value = -(i32::from(byte) - 251) * 256 - next(0)? - 108;
                    self.stack.push(f64::from(value));
                    pos += 1;
                    continue;
                }
                255 => {
                    let bytes = slice(code, pos, 4)?.try_into().ok()?;
                    self.stack
                        .push(f64::from(i32::from_be_bytes(bytes)) / 65536.0);
                    pos += 4;
                    continue;
                }
                // Subroutines share the stack.
                10 | 29 => {
                    let index = if byte == 10 { self.local } else { self.global };
                    let code = self.subroutine(index)?;
                    if let Flow::Stop = self.execute(code, depth + 1)? {
                        return Some(Flow::Stop);
                    }
                    continue;
                }
                11 => return Some(Flow::Continue),
                14 => return Some(Flow::Stop),
                15 => {
                    self.list = self.stack.pop()? as u16;
                    self.shares = None;
                }
                16 => {
                    self.blend()?;
                    continue;
                }
                1 | 3 | 18 | 23 => self.count_hints(),
                19 | 20 => {
                    self.count_hints();
                    pos += self.hints.div_ceil(8);
                }
                21 | 22 | 4 => {
                    let wanted = if byte == 21 { 2 } else { 1 };
                    self.drop_width(self.stack.len() > wanted);
                    let first = *self.stack.first()?;
                    let p = match byte {
                        21 => {
                            let second = *self.stack.get(1)?;
                            self.step(first, second)
                        }
                        22 => self.step(first, 0.0),
                        _ => self.step(0.0, first),
                    };
                    self.path.move_to(p);
                }
                12 => {
                    let operator = *code.get(pos)?;
                    pos += 1;
                    self.flex(operator)?;
                }
                _ => {
                    let stack = std::mem::take(&mut self.stack);
                    self.draw(byte, &stack);
                    self.stack = stack;
                }
            }
            self.stack.clear();
        }
        Some(Flow::Continue)
    }

    /// Changes some numbers on the stack. After them, there are the changes for
    /// each, and how many there are.
    fn blend(&mut self) -> Option<()> {
        let count = self.stack.pop()? as usize;
        let shares = match self.shares.take() {
            Some(shares) => shares,
            None => {
                let changes = self.changes?;
                let shares = changes.shares(self.list)?;
                if shares.len() > MAX_STACK {
                    return None;
                }
                self.steps += shares.len() as u32 / 8;
                shares.collect()
            }
        };
        let size = count.checked_mul(shares.len() + 1)?;
        let first = self.stack.len().checked_sub(size)?;
        for i in 0..count {
            let changes = self.stack.get(first + count + i * shares.len()..)?;
            let changes = changes.iter().zip(&shares);
            let change: f64 = changes.map(|(change, share)| change * share).sum();
            self.stack[first + i] += change;
        }
        self.stack.truncate(first + count);
        self.shares = Some(shares);
        Some(())
    }

    fn draw(&mut self, operator: u8, v: &[f64]) {
        let six = |v: &[f64]| [v[0], v[1], v[2], v[3], v[4], v[5]];
        match operator {
            // rlineto
            5 => v
                .as_chunks::<2>()
                .0
                .iter()
                .for_each(|d| self.line(d[0], d[1])),
            // hlineto, vlineto
            6 | 7 => {
                for (i, d) in v.iter().enumerate() {
                    if (i % 2 == 0) == (operator == 6) {
                        self.line(*d, 0.0);
                    } else {
                        self.line(0.0, *d);
                    }
                }
            }
            // rrcurveto
            8 => v.as_chunks::<6>().0.iter().for_each(|d| self.curve(six(d))),
            // rcurveline
            24 if v.len() >= 2 => {
                let (curves, line) = v.split_at(v.len() - 2);
                curves
                    .as_chunks::<6>()
                    .0
                    .iter()
                    .for_each(|d| self.curve(six(d)));
                self.line(line[0], line[1]);
            }
            // rlinecurve
            25 if v.len() >= 6 => {
                let (lines, curve) = v.split_at(v.len() - 6);
                lines
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .for_each(|d| self.line(d[0], d[1]));
                self.curve(six(curve));
            }
            // vvcurveto
            26 => {
                let (mut dx, v) = v.split_at(v.len() % 4);
                for d in v.as_chunks::<4>().0 {
                    let first = dx.first().copied().unwrap_or(0.0);
                    self.curve([first, d[0], d[1], d[2], 0.0, d[3]]);
                    dx = &[];
                }
            }
            // hhcurveto
            27 => {
                let (mut dy, v) = v.split_at(v.len() % 4);
                for d in v.as_chunks::<4>().0 {
                    let first = dy.first().copied().unwrap_or(0.0);
                    self.curve([d[0], first, d[1], d[2], d[3], 0.0]);
                    dy = &[];
                }
            }
            // vhcurveto, hvcurveto
            30 | 31 => {
                let count = v.len() / 4;
                let last = if v.len() % 4 == 1 {
                    v[v.len() - 1]
                } else {
                    0.0
                };
                for (i, d) in v.as_chunks::<4>().0.iter().enumerate() {
                    let extra = if i + 1 == count { last } else { 0.0 };
                    if (i % 2 == 0) == (operator == 31) {
                        self.curve([d[0], 0.0, d[1], d[2], extra, d[3]]);
                    } else {
                        self.curve([0.0, d[0], d[1], d[2], d[3], extra]);
                    }
                }
            }
            _ => {}
        }
    }

    /// The instructions for two curves that are almost a line.
    fn flex(&mut self, operator: u8) -> Option<()> {
        let v = std::mem::take(&mut self.stack);
        let (first, second) = match (operator, &v[..]) {
            // hflex
            (34, &[a, b, c, d, e, f, g, ..]) => ([a, 0.0, b, c, d, 0.0], [e, 0.0, f, -c, g, 0.0]),
            // flex
            (35, v) if v.len() >= 12 => (v[..6].try_into().ok()?, v[6..12].try_into().ok()?),
            // hflex1
            (36, &[a, b, c, d, e, f, g, h, i, ..]) => {
                ([a, b, c, d, e, 0.0], [f, 0.0, g, h, i, -(b + d + h)])
            }
            // flex1
            (37, &[a, b, c, d, e, f, g, h, i, j, k, ..]) => {
                let (dx, dy) = (a + c + e + g + i, b + d + f + h + j);
                let (x, y) = if dx.abs() > dy.abs() {
                    (k, -dy)
                } else {
                    (-dx, k)
                };
                ([a, b, c, d, e, f], [g, h, i, j, x, y])
            }
            // Arithmetic, which fonts have long stopped using.
            _ => return None,
        };
        self.curve(first);
        self.curve(second);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::sample::{far, table, words};
    use crate::font::variations;
    use crate::path::Segment;

    const OPERATORS: [(&str, &[u8]); 31] = [
        ("hstem", &[1]),
        ("vmoveto", &[4]),
        ("rlineto", &[5]),
        ("hlineto", &[6]),
        ("vlineto", &[7]),
        ("rrcurveto", &[8]),
        ("callsubr", &[10]),
        ("return", &[11]),
        ("endchar", &[14]),
        ("vsindex", &[15]),
        ("blend", &[16]),
        ("hintmask", &[19]),
        ("rmoveto", &[21]),
        ("hmoveto", &[22]),
        ("rcurveline", &[24]),
        ("rlinecurve", &[25]),
        ("vvcurveto", &[26]),
        ("hhcurveto", &[27]),
        ("callgsubr", &[29]),
        ("vhcurveto", &[30]),
        ("hvcurveto", &[31]),
        ("hflex", &[12, 34]),
        ("flex", &[12, 35]),
        ("hflex1", &[12, 36]),
        ("flex1", &[12, 37]),
        // Entries of dictionaries.
        ("CharStrings", &[17]),
        ("Private", &[18]),
        ("Subrs", &[19]),
        ("vstore", &[24]),
        ("FDArray", &[12, 36]),
        ("FDSelect", &[12, 37]),
    ];

    /// Translates a program or a dictionary. Numbers always have three bytes,
    /// and those with a hash sign are single bytes.
    fn code(text: &str) -> Vec<u8> {
        let word = |word: &str| -> Vec<u8> {
            if let Some((_, code)) = OPERATORS.iter().find(|(name, _)| *name == word) {
                code.to_vec()
            } else if let Some(byte) = word.strip_prefix('#') {
                vec![u8::from_str_radix(byte, 16).unwrap()]
            } else {
                [&[28], &words(&[word.parse().unwrap()])[..]].concat()
            }
        };
        text.split_whitespace().flat_map(word).collect()
    }

    /// A list of objects. The second version of the format has a longer count.
    fn index(objects: &[Vec<u8>], is_second: bool) -> Vec<u8> {
        let count = [0, objects.len() as i32];
        let mut index = words(if is_second { &count } else { &count[1..] });
        if objects.is_empty() {
            return index;
        }
        index.push(2);
        let mut at = 1;
        index.extend(words(&[at]));
        for object in objects {
            at += object.len() as i32;
            index.extend(words(&[at]));
        }
        index.extend(objects.concat());
        index
    }

    fn programs(list: &[&str]) -> Vec<Vec<u8>> {
        list.iter().map(|text| code(text)).collect()
    }

    /// A font with some glyphs and subroutines.
    fn font(glyphs: &[&str], local: &[&str], global: &[&str]) -> Vec<u8> {
        let glyphs = index(&programs(glyphs), false);
        let head = |glyphs: usize, private: usize| {
            let top = code(&format!("{glyphs} CharStrings 4 {private} Private"));
            let name = b"Moonforge".to_vec();
            let lists = [vec![name], vec![top], vec![], programs(global)];
            let lists = lists.map(|list| index(&list, false)).concat();
            [vec![1, 0, 4, 2], lists].concat()
        };
        let start = head(0, 0).len();
        let private = code("4 Subrs");
        let local = index(&programs(local), false);
        [head(start, start + glyphs.len()), glyphs, private, local].concat()
    }

    fn draw(program: &str) -> Vec<Segment> {
        let font = font(&[program], &[], &[]);
        let cff = Cff::parse(&font).unwrap();
        cff.outline(&font, 0, None, &mut 0).unwrap().segments
    }

    #[test]
    fn lines() {
        let p = |x: f64, y: f64| Point { x, y };
        let expected = [
            Segment::Move(p(10.0, 20.0)),
            Segment::Line(p(40.0, 20.0)),
            Segment::Line(p(40.0, 60.0)),
            Segment::Line(p(10.0, 60.0)),
        ];
        assert_eq!(
            draw("10 20 rmoveto 30 0 0 40 -30 0 rlineto endchar"),
            expected
        );
        assert_eq!(draw("10 20 rmoveto 30 40 -30 hlineto"), expected);
        assert_eq!(draw("10 20 rmoveto 30 hlineto 40 -30 vlineto"), expected);
        assert_eq!(draw("10 0 rmoveto 20 vmoveto")[1], expected[0]);
        assert_eq!(draw("0 20 rmoveto 10 hmoveto")[1], expected[0]);
    }

    #[test]
    fn curves() {
        // The same curves with all instructions that can draw them.
        let same = [
            ("10 0 20 30 0 40 rrcurveto", "10 20 30 40 hvcurveto"),
            ("10 0 20 30 5 40 rrcurveto", "10 20 30 40 5 hvcurveto"),
            ("0 10 20 30 40 0 rrcurveto", "10 20 30 40 vhcurveto"),
            ("0 10 20 30 40 5 rrcurveto", "10 20 30 40 5 vhcurveto"),
            (
                "1 0 2 3 0 4 rrcurveto 0 5 6 7 8 9 rrcurveto",
                "1 2 3 4 5 6 7 8 9 hvcurveto",
            ),
            ("0 10 20 30 0 40 rrcurveto", "10 20 30 40 vvcurveto"),
            ("5 10 20 30 0 40 rrcurveto", "5 10 20 30 40 vvcurveto"),
            ("10 0 20 30 40 0 rrcurveto", "10 20 30 40 hhcurveto"),
            ("10 5 20 30 40 0 rrcurveto", "5 10 20 30 40 hhcurveto"),
            (
                "1 2 3 4 5 6 rrcurveto 7 8 rlineto",
                "1 2 3 4 5 6 7 8 rcurveline",
            ),
            (
                "7 8 rlineto 1 2 3 4 5 6 rrcurveto",
                "7 8 1 2 3 4 5 6 rlinecurve",
            ),
            // Two curves that are almost a line.
            (
                "1 2 3 4 5 6 rrcurveto 7 8 9 10 11 12 rrcurveto",
                "1 2 3 4 5 6 7 8 9 10 11 12 50 flex",
            ),
            (
                "1 0 2 3 4 0 rrcurveto 5 0 6 -3 7 0 rrcurveto",
                "1 2 3 4 5 6 7 hflex",
            ),
            (
                "1 2 3 4 5 0 rrcurveto 6 0 7 8 9 -14 rrcurveto",
                "1 2 3 4 5 6 7 8 9 hflex1",
            ),
            (
                "1 2 3 4 5 6 rrcurveto 7 8 9 10 -25 11 rrcurveto",
                "1 2 3 4 5 6 7 8 9 10 11 flex1",
            ),
        ];
        for (long, short) in same {
            let [long, drawn] = [long, short].map(|text| draw(&format!("0 0 rmoveto {text}")));
            assert!(long.len() > 1);
            assert_eq!(long, drawn, "{short}");
        }
    }

    #[test]
    fn widths_and_hints_are_not_drawn() {
        let expected = draw("10 20 rmoveto 30 hlineto");
        for text in [
            "777 10 20 rmoveto 30 hlineto",
            "777 1 2 hstem 10 20 rmoveto 30 hlineto",
            // Nine of them need two bytes, which could be instructions.
            "1 2 3 4 5 6 7 8 hstem 1 2 3 4 5 6 7 8 9 10 hintmask #15 #15 10 20 rmoveto 30 hlineto",
        ] {
            assert_eq!(draw(text), expected, "{text}");
        }
        assert_eq!(draw("777 endchar"), []);
    }

    #[test]
    fn subroutines() {
        // They count from -107.
        let glyphs = [
            "10 20 rmoveto -107 callsubr 5 hlineto",
            "10 20 rmoveto -107 callgsubr 5 hlineto",
            "10 20 rmoveto -106 callsubr",
        ];
        let local = ["30 hlineto return", "-106 callsubr"];
        let global = ["30 hlineto endchar"];
        let font = font(&glyphs, &local, &global);
        let cff = Cff::parse(&font).unwrap();
        let outline = |glyph: u16| cff.outline(&font, glyph, None, &mut 0).unwrap().segments;
        assert_eq!(outline(0), draw("10 20 rmoveto 30 hlineto 5 hlineto"));
        // The end is the end, even in there.
        assert_eq!(outline(1), draw("10 20 rmoveto 30 hlineto"));
        // One that uses itself stops at some point.
        assert_eq!(outline(2), draw("10 20 rmoveto"));
        assert!(cff.outline(&font, 3, None, &mut 0).is_none());
    }

    #[test]
    fn fonts_with_parts() {
        // The two parts have different subroutines with the same number.
        let glyphs = index(&programs(&["0 0 rmoveto -107 callsubr"; 3]), false);
        let parts = ["10 hlineto", "20 hlineto"].map(|text| index(&programs(&[text]), false));
        let selections = [
            vec![0, 0, 1, 1],
            [
                vec![3],
                words(&[2, 0]),
                vec![0],
                words(&[1]),
                vec![1],
                words(&[3]),
            ]
            .concat(),
        ];
        for select in selections {
            let head = |glyphs: usize, array: usize, select: usize| {
                let top = format!("{array} FDArray {select} FDSelect {glyphs} CharStrings");
                let lists = [vec![vec![]], vec![code(&top)], vec![], vec![]];
                [
                    vec![1, 0, 4, 2],
                    lists.map(|list| index(&list, false)).concat(),
                ]
                .concat()
            };
            let array = |start: usize| {
                let second = start + 4 + parts[0].len();
                let dicts = [start, second].map(|at| code(&format!("4 {at} Private")));
                index(&dicts, false)
            };
            let start = head(0, 0, 0).len();
            let array_at = start + glyphs.len();
            let select_at = array_at + array(0).len();
            let head = head(start, array_at, select_at);
            let array = array(select_at + select.len());
            let mut font = [head, glyphs.clone(), array, select].concat();
            for part in &parts {
                font.extend([&code("4 Subrs"), part].map(|part| &part[..]).concat());
            }
            let cff = Cff::parse(&font).unwrap();
            let drawn =
                [0, 1, 2].map(|glyph| cff.outline(&font, glyph, None, &mut 0).unwrap().segments);
            let [short, long] = [10, 20].map(|x| draw(&format!("0 0 rmoveto {x} hlineto")));
            assert_eq!(drawn, [short, long.clone(), long]);
        }
    }

    #[test]
    fn variable_outlines() {
        // One region is for heavy forms, and the other one for light ones.
        let regions = words(&[1, 2, 0, 0x4000, 0x4000, -0x4000, -0x4000, 0]);
        let lists = [&[0, 0, 1, 0][..], &[0, 0, 2, 0, 1]].map(words);
        let [first, second] = lists;
        let store = table![1, far(regions), 2, far(first), far(second)];
        let glyphs = index(
            &programs(&[
                "100 200 10 20 2 blend rmoveto 30 hlineto",
                "1 vsindex 100 10 -10 1 blend 0 rmoveto",
            ]),
            true,
        );
        let top = |glyphs: usize, array: usize, store: usize| {
            code(&format!(
                "{glyphs} CharStrings {array} FDArray {store} vstore"
            ))
        };
        let head = |top: Vec<u8>| {
            let size = words(&[top.len() as i32]);
            [vec![2, 0, 5], size, top, index(&[], true)].concat()
        };
        let array = index(&[code("0 0 Private")], true);
        let start = head(top(0, 0, 0)).len();
        let array_at = start + glyphs.len();
        let head = head(top(start, array_at, array_at + array.len()));
        let length = words(&[store.len() as i32]);
        let font = [head, glyphs, array, length, store].concat();

        let cff = Cff::parse_second(&font).unwrap();
        assert!(cff.is_second());
        let drawn = |glyph: u16, place: f64| {
            let table = cff.changes(&font).unwrap();
            let shares = variations::shares(table, &[place]).unwrap();
            let changes = Changes::new(table, &shares);
            cff.outline(&font, glyph, Some(changes), &mut 0)
                .unwrap()
                .segments
        };
        assert_eq!(drawn(0, 0.0), draw("100 200 rmoveto 30 hlineto"));
        assert_eq!(drawn(0, 0.5), draw("105 210 rmoveto 30 hlineto"));
        assert_eq!(drawn(1, 1.0), draw("110 0 rmoveto"));
        assert_eq!(drawn(1, -1.0), draw("90 0 rmoveto"));
    }
}
