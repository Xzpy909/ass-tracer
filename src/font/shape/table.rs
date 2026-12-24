//! What the tables `GSUB` and `GPOS` have in common.

use super::gpos::Position;
use super::{Glyph, Kind, Options};
use crate::font::partition;
use crate::font::reader::{slice, u16_at, u32_at};

/// Limits for broken or hostile fonts.
const MAX_SUBTABLES: usize = 256;
const MAX_LOOKUPS: usize = 512;
const MAX_STEPS: u32 = 1_000_000;
const MAX_DEPTH: u8 = 16;
/// The longest sequence that a rule can look for.
const MAX_LENGTH: usize = 64;
/// How many times longer the text can get.
const MAX_GROWTH: usize = 16;

/// The part of a table that an offset inside it points to.
pub(super) fn part(table: &[u8], position: usize) -> Option<&[u8]> {
    let offset = usize::from(u16_at(table, position)?);
    table.get(offset..).filter(|_| offset != 0)
}

/// The position of a glyph in a coverage table.
pub(super) fn coverage(table: &[u8], glyph: u16) -> Option<usize> {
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

/// The class of a glyph. Those that are not mentioned are in class 0.
pub(super) fn class(table: &[u8], glyph: u16) -> u16 {
    let find = || match u16_at(table, 0)? {
        1 => {
            let index = glyph.checked_sub(u16_at(table, 2)?)?;
            let count = u16_at(table, 4)?;
            u16_at(table, 6 + 2 * usize::from(index)).filter(|_| index < count)
        }
        2 => {
            let count = usize::from(u16_at(table, 2)?);
            let i = partition(count, |i| {
                u16_at(table, 4 + 6 * i + 2).is_some_and(|end| end < glyph)
            });
            let range = slice(table, 4 + 6 * i, 6).filter(|_| i < count)?;
            (u16_at(range, 0)? <= glyph).then(|| u16_at(range, 4))?
        }
        _ => None,
    };
    find().unwrap_or(0)
}

/// What the font says about its glyphs.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Gdef<'a> {
    kinds: Option<&'a [u8]>,
    mark_classes: Option<&'a [u8]>,
    mark_sets: Option<&'a [u8]>,
}

impl<'a> Gdef<'a> {
    pub(super) fn new(table: &'a [u8]) -> Self {
        let has_sets = u32_at(table, 0).is_some_and(|version| version >= 0x0001_0002);
        Self {
            kinds: part(table, 4),
            mark_classes: part(table, 10),
            mark_sets: part(table, 12).filter(|_| has_sets),
        }
    }

    /// Whether a glyph is in one of the numbered sets of marks.
    fn is_in_set(&self, set: u16, glyph: u16) -> bool {
        let find = || {
            let sets = self.mark_sets?;
            let count = u16_at(sets, 2)?;
            let offset = u32_at(sets, 4 + 4 * usize::from(set)).filter(|_| set < count)?;
            coverage(sets.get(offset as usize..)?, glyph)
        };
        find().is_some()
    }
}

/// The text that is being worked on.
pub(super) struct Buffer<'a> {
    pub(super) glyphs: Vec<Glyph>,
    /// As many as there are glyphs, once no more are replaced.
    pub(super) positions: Vec<Position>,
    gdef: Gdef<'a>,
    /// How many ligatures there are.
    pub(super) ligatures: u32,
    max_length: usize,
}

impl<'a> Buffer<'a> {
    pub(super) fn new(glyphs: Vec<Glyph>, gdef: Gdef<'a>) -> Self {
        let mut buffer = Self {
            max_length: glyphs.len() * MAX_GROWTH,
            positions: Vec::with_capacity(glyphs.len()),
            glyphs,
            gdef,
            ligatures: 0,
        };
        for i in 0..buffer.glyphs.len() {
            let (id, kind) = (buffer.glyphs[i].id, buffer.glyphs[i].kind);
            buffer.replace(i, id, kind);
        }
        buffer
    }

    pub(super) fn can_grow(&self, by: usize) -> bool {
        self.glyphs.len() + by <= self.max_length
    }

    /// Exchanges a glyph. The kind is used if the font does not say what the
    /// new one is.
    pub(super) fn replace(&mut self, i: usize, id: u16, kind: Kind) {
        let glyph = &mut self.glyphs[i];
        glyph.id = id;
        glyph.kind = match self.gdef.kinds.map(|table| class(table, id)) {
            None => kind,
            Some(1) => Kind::Base,
            Some(2) => Kind::Ligature,
            Some(3) => Kind::Mark,
            Some(_) => Kind::Other,
        };
        let classes = self.gdef.mark_classes;
        glyph.mark_class = classes.map_or(0, |table| class(table, id));
    }

    /// Whether a rule skips a glyph.
    pub(super) fn is_ignored(&self, i: usize, lookup: &Lookup) -> bool {
        let glyph = &self.glyphs[i];
        let flags = lookup.flags;
        match glyph.kind {
            Kind::Other => false,
            Kind::Base => flags & 2 != 0,
            Kind::Ligature => flags & 4 != 0,
            Kind::Mark if flags & 8 != 0 => true,
            Kind::Mark if flags & 0x10 != 0 => !self.gdef.is_in_set(lookup.mark_set, glyph.id),
            Kind::Mark => flags >> 8 != 0 && flags >> 8 != glyph.mark_class,
        }
    }

    pub(super) fn next(&self, i: usize, lookup: &Lookup) -> Option<usize> {
        (i + 1..self.glyphs.len()).find(|i| !self.is_ignored(*i, lookup))
    }

    pub(super) fn previous(&self, i: usize, lookup: &Lookup) -> Option<usize> {
        (0..i).rev().find(|i| !self.is_ignored(*i, lookup))
    }
}

/// A list of rules that are tried one after the other.
pub(super) struct Lookup<'a> {
    pub(super) flags: u16,
    mark_set: u16,
    /// The kind of rule, and where it is.
    subtables: Vec<(u16, &'a [u8])>,
}

/// One of the two tables.
pub(super) struct Layout<'a> {
    table: &'a [u8],
    is_gpos: bool,
    pub(super) right_to_left: bool,
    steps: u32,
}

/// Compares a glyph with a number in a rule.
type Matcher<'a> = &'a dyn Fn(u16, u16) -> bool;

impl<'a> Layout<'a> {
    pub(super) fn new(table: &'a [u8], is_gpos: bool) -> Self {
        Self {
            table,
            is_gpos,
            right_to_left: false,
            steps: 0,
        }
    }

    /// Counts what is done, so that it ends at some point.
    pub(super) fn step(&mut self) -> Option<()> {
        self.steps += 1;
        (self.steps <= MAX_STEPS).then_some(())
    }

    /// The features for a script: their names and where they are.
    pub(super) fn features(&self, options: Options) -> Vec<([u8; 4], &'a [u8])> {
        self.find_features(options).unwrap_or_default()
    }

    fn find_features(&self, options: Options) -> Option<Vec<([u8; 4], &'a [u8])>> {
        let find = |table: &'a [u8], first: usize, count: usize, tag: [u8; 4]| {
            (0..count).find_map(|i| {
                let record = slice(table, first + 6 * i, 6)?;
                (record[..4] == tag).then(|| part(table, first + 6 * i + 4))?
            })
        };
        let scripts = part(self.table, 4)?;
        let count = usize::from(u16_at(scripts, 0)?);
        let (tag, language) = tags(options.script);
        let script = [tag, *b"DFLT", *b"dflt", *b"latn"]
            .into_iter()
            .find_map(|tag| find(scripts, 2, count, tag))?;
        let languages = usize::from(u16_at(script, 2)?);
        let system = language
            .and_then(|tag| find(script, 4, languages, tag))
            .or_else(|| part(script, 0))?;
        let all = part(self.table, 6)?;
        let feature = |index: u16| {
            let record = 2 + 6 * usize::from(index);
            let tag = slice(all, record, 4)?.try_into().ok()?;
            Some((tag, part(all, record + 4)?))
        };
        let mut features = Vec::new();
        // One feature can be required, whatever its name is.
        if let Some(index) = u16_at(system, 2).filter(|index| *index != 0xffff)
            && let Some((_, table)) = feature(index)
        {
            features.push((*b"rlig", table));
        }
        let count = usize::from(u16_at(system, 4)?).min(MAX_LOOKUPS);
        let indices = (0..count).map_while(|i| u16_at(system, 6 + 2 * i));
        features.extend(indices.filter_map(feature));
        Some(features)
    }

    /// The numbers of the lookups of some features, in order.
    pub(super) fn lookups(
        features: &[([u8; 4], &[u8])],
        is_wanted: impl Fn(&[u8; 4]) -> bool,
    ) -> Vec<u16> {
        let mut lookups = Vec::new();
        for (_, table) in features.iter().filter(|(tag, _)| is_wanted(tag)) {
            let count = usize::from(u16_at(table, 2).unwrap_or(0));
            let numbers = (0..count).map_while(|i| u16_at(table, 4 + 2 * i));
            lookups.extend(numbers.take(MAX_LOOKUPS));
        }
        lookups.sort_unstable();
        lookups.dedup();
        lookups
    }

    pub(super) fn lookup(&self, index: u16) -> Option<Lookup<'a>> {
        let list = part(self.table, 8)?;
        let table = part(list, 2 + 2 * usize::from(index)).filter(|_| {
            // The number of lookups comes first.
            u16_at(list, 0).is_some_and(|count| index < count)
        })?;
        let kind = u16_at(table, 0)?;
        let flags = u16_at(table, 2)?;
        let count = usize::from(u16_at(table, 4)?);
        let extension = if self.is_gpos { 9 } else { 7 };
        let subtable = |i: usize| {
            let subtable = part(table, 6 + 2 * i)?;
            if kind == extension {
                let offset = u32_at(subtable, 4)? as usize;
                return Some((u16_at(subtable, 2)?, subtable.get(offset..)?));
            }
            Some((kind, subtable))
        };
        Some(Lookup {
            flags,
            mark_set: u16_at(table, 6 + 2 * count).unwrap_or(0),
            subtables: (0..count.min(MAX_SUBTABLES)).filter_map(subtable).collect(),
        })
    }

    /// Applies a lookup everywhere. The condition can leave out glyphs.
    pub(super) fn apply(
        &mut self,
        index: u16,
        buffer: &mut Buffer,
        condition: impl Fn(&Glyph) -> bool,
    ) -> Option<()> {
        let lookup = self.lookup(index)?;
        if !self.is_gpos && lookup.subtables.first().is_some_and(|(kind, _)| *kind == 8) {
            for i in (0..buffer.glyphs.len()).rev() {
                if condition(&buffer.glyphs[i]) && !buffer.is_ignored(i, &lookup) {
                    self.apply_at(&lookup, buffer, i, 0)?;
                }
            }
            return Some(());
        }
        let mut i = 0;
        while i < buffer.glyphs.len() {
            let mut next = i + 1;
            if condition(&buffer.glyphs[i]) && !buffer.is_ignored(i, &lookup) {
                next = self.apply_at(&lookup, buffer, i, 0)?.unwrap_or(next);
            }
            i = next;
        }
        Some(())
    }

    /// Applies the first rule that fits at one place. Returns where to go on,
    /// or `None` in the inner option if there was no such rule. The outer one
    /// says that it takes too long.
    fn apply_at(
        &mut self,
        lookup: &Lookup<'a>,
        buffer: &mut Buffer,
        i: usize,
        depth: u8,
    ) -> Option<Option<usize>> {
        for &(kind, table) in &lookup.subtables {
            self.step()?;
            let next = match (self.is_gpos, kind) {
                (false, 5) | (true, 7) => self.context(lookup, table, buffer, i, depth),
                (false, 6) | (true, 8) => self.chained_context(lookup, table, buffer, i, depth),
                (false, kind) => self.replace_at(kind, table, lookup, buffer, i),
                (true, kind) => self.position_at(kind, table, lookup, buffer, i),
            };
            if next.is_some() {
                return Some(next);
            }
        }
        Some(None)
    }

    /// The places of the glyphs that a rule asks for, from `i` on. They have
    /// to fit the numbers in the table.
    pub(super) fn find(
        &mut self,
        lookup: &Lookup,
        buffer: &Buffer,
        i: usize,
        numbers: &[u16],
        matches: Matcher,
        forwards: bool,
    ) -> Option<Vec<usize>> {
        let mut places = Vec::with_capacity(numbers.len());
        let mut last = i;
        for number in numbers {
            self.step()?;
            last = if forwards {
                buffer.next(last, lookup)?
            } else {
                buffer.previous(last, lookup)?
            };
            if !matches(buffer.glyphs[last].id, *number) {
                return None;
            }
            places.push(last);
        }
        Some(places)
    }

    /// Applies other lookups at places of a sequence that was found.
    fn nested(
        &mut self,
        records: &[u8],
        count: usize,
        buffer: &mut Buffer,
        mut places: Vec<usize>,
        depth: u8,
    ) -> Option<usize> {
        for i in 0..count.min(MAX_LENGTH) {
            let sequence = usize::from(u16_at(records, 4 * i)?);
            let index = u16_at(records, 4 * i + 2)?;
            let Some(&place) = places.get(sequence).filter(|_| depth < MAX_DEPTH) else {
                continue;
            };
            let Some(lookup) = self.lookup(index) else {
                continue;
            };
            if place >= buffer.glyphs.len() || buffer.is_ignored(place, &lookup) {
                continue;
            }
            let length = buffer.glyphs.len();
            self.apply_at(&lookup, buffer, place, depth + 1)?;
            let new_length = buffer.glyphs.len();
            if new_length > length {
                let added = new_length - length;
                for other in &mut places[sequence + 1..] {
                    *other += added;
                }
                let new = place + 1..=place + added;
                places.splice(sequence + 1..sequence + 1, new);
            } else if new_length < length {
                let removed = length - new_length;
                let end = (sequence + 1 + removed).min(places.len());
                places.drain(sequence + 1..end);
                for other in &mut places[sequence + 1..] {
                    *other = other.saturating_sub(removed).max(place + 1);
                }
            }
        }
        let end = places.last().map_or(0, |last| last + 1);
        Some(end.min(buffer.glyphs.len()))
    }

    fn context(
        &mut self,
        lookup: &Lookup<'a>,
        table: &[u8],
        buffer: &mut Buffer,
        i: usize,
        depth: u8,
    ) -> Option<usize> {
        let id = buffer.glyphs[i].id;
        let format = u16_at(table, 0)?;
        if format == 3 {
            let count = usize::from(u16_at(table, 2)?);
            let actions = usize::from(u16_at(table, 4)?);
            let numbers = numbers(table, 6, count)?;
            let is_covered = |id: u16, offset: u16| covers(table, offset, id);
            if !is_covered(id, *numbers.first()?) {
                return None;
            }
            let rest = self.find(lookup, buffer, i, &numbers[1..], &is_covered, true)?;
            let places = std::iter::once(i).chain(rest).collect();
            return self.nested(table.get(6 + 2 * count..)?, actions, buffer, places, depth);
        }
        let covered = coverage(part(table, 2)?, id)?;
        let classes = part(table, 4).filter(|_| format == 2).unwrap_or_default();
        let by_class = |id: u16, number: u16| class(classes, id) == number;
        let by_id = |id: u16, number: u16| id == number;
        let (set, matches): (_, Matcher) = match format {
            1 => (part(table, 6 + 2 * covered)?, &by_id),
            2 => {
                let index = class(classes, id);
                if index >= u16_at(table, 6)? {
                    return None;
                }
                (part(table, 8 + 2 * usize::from(index))?, &by_class)
            }
            _ => return None,
        };
        for k in 0..usize::from(u16_at(set, 0)?) {
            self.step()?;
            let rule = part(set, 2 + 2 * k)?;
            let count = usize::from(u16_at(rule, 0)?).checked_sub(1)?;
            let actions = usize::from(u16_at(rule, 2)?);
            let numbers = numbers(rule, 4, count)?;
            if let Some(rest) = self.find(lookup, buffer, i, &numbers, matches, true) {
                let places = std::iter::once(i).chain(rest).collect();
                let records = rule.get(4 + 2 * count..)?;
                return self.nested(records, actions, buffer, places, depth);
            }
        }
        None
    }

    fn chained_context(
        &mut self,
        lookup: &Lookup<'a>,
        table: &[u8],
        buffer: &mut Buffer,
        i: usize,
        depth: u8,
    ) -> Option<usize> {
        let id = buffer.glyphs[i].id;
        let format = u16_at(table, 0)?;
        if format == 3 {
            let (before, at) = counted(table, 2, 0)?;
            let (input, at) = counted(table, at, 0)?;
            let (after, at) = counted(table, at, 0)?;
            let is_covered = |id: u16, offset: u16| covers(table, offset, id);
            if !is_covered(id, *input.first()?) {
                return None;
            }
            let matchers: [Matcher; 3] = [&is_covered; 3];
            let rule = (&before[..], &input[1..], &after[..]);
            let places = self.find_chained(lookup, buffer, i, rule, matchers)?;
            let actions = usize::from(u16_at(table, at)?);
            return self.nested(table.get(at + 2..)?, actions, buffer, places, depth);
        }
        let covered = coverage(part(table, 2)?, id)?;
        let classes = |position: usize| part(table, position).filter(|_| format == 2);
        let classes = [4, 6, 8].map(|position| classes(position).unwrap_or_default());
        let by_class = classes.map(|table| move |id: u16, number: u16| class(table, id) == number);
        let by_id = |id: u16, number: u16| id == number;
        let (set, matchers): (_, [Matcher; 3]) = match format {
            1 => (part(table, 6 + 2 * covered)?, [&by_id; 3]),
            2 => {
                let index = class(classes[1], id);
                if index >= u16_at(table, 10)? {
                    return None;
                }
                let set = part(table, 12 + 2 * usize::from(index))?;
                (set, [&by_class[0], &by_class[1], &by_class[2]])
            }
            _ => return None,
        };
        for k in 0..usize::from(u16_at(set, 0)?) {
            self.step()?;
            let rule = part(set, 2 + 2 * k)?;
            let (before, at) = counted(rule, 0, 0)?;
            // The first glyph is known already and not in the list.
            let (input, at) = counted(rule, at, 1)?;
            let (after, at) = counted(rule, at, 0)?;
            let sequence = (&before[..], &input[..], &after[..]);
            if let Some(places) = self.find_chained(lookup, buffer, i, sequence, matchers) {
                let actions = usize::from(u16_at(rule, at)?);
                return self.nested(rule.get(at + 2..)?, actions, buffer, places, depth);
            }
        }
        None
    }

    /// Looks for a sequence between two others.
    pub(super) fn find_chained(
        &mut self,
        lookup: &Lookup,
        buffer: &Buffer,
        i: usize,
        (before, input, after): (&[u16], &[u16], &[u16]),
        matchers: [Matcher; 3],
    ) -> Option<Vec<usize>> {
        let rest = self.find(lookup, buffer, i, input, matchers[1], true)?;
        let last = rest.last().copied().unwrap_or(i);
        self.find(lookup, buffer, last, after, matchers[2], true)?;
        self.find(lookup, buffer, i, before, matchers[0], false)?;
        Some(std::iter::once(i).chain(rest).collect())
    }
}

/// Whether the coverage table at an offset has a glyph.
pub(super) fn covers(table: &[u8], offset: u16, glyph: u16) -> bool {
    table
        .get(usize::from(offset)..)
        .is_some_and(|table| coverage(table, glyph).is_some())
}

fn numbers(table: &[u8], start: usize, count: usize) -> Option<Vec<u16>> {
    if count > MAX_LENGTH {
        return None;
    }
    (0..count).map(|i| u16_at(table, start + 2 * i)).collect()
}

/// A list with its length in front, and where it ends. The length can include
/// numbers that are not there.
pub(super) fn counted(table: &[u8], start: usize, missing: usize) -> Option<(Vec<u16>, usize)> {
    let count = usize::from(u16_at(table, start)?).checked_sub(missing)?;
    Some((numbers(table, start + 2, count)?, start + 2 + 2 * count))
}

/// The names that fonts use for a script, and for its most common language.
fn tags(script: [u8; 4]) -> ([u8; 4], Option<[u8; 4]>) {
    let tag = match &script {
        b"laoo" => *b"lao ",
        b"yiii" => *b"yi  ",
        b"nkoo" => *b"nko ",
        b"vaii" => *b"vai ",
        b"hira" => *b"kana",
        _ => script,
    };
    let language = match &script {
        b"latn" => *b"ENG ",
        b"arab" => *b"ARA ",
        b"cyrl" => *b"RUS ",
        b"grek" => *b"ELL ",
        b"hebr" => *b"IWR ",
        b"hira" | b"kana" => *b"JAN ",
        b"hang" => *b"KOR ",
        b"thai" => *b"THA ",
        b"syrc" => *b"SYR ",
        b"thaa" => *b"DIV ",
        b"nkoo" => *b"NKO ",
        _ => return (tag, None),
    };
    (tag, Some(language))
}
