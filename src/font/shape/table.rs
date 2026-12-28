//! What the tables `GSUB` and `GPOS` have in common.

use std::ops::Range;

use super::gpos::Position;
use super::lookup::{Lookup, Lookups, Subtable};
use super::{Feature, Features, Glyph, Hidden, Kind};
use crate::font::reader::{slice, u16_at, u32_at};
use crate::font::variations::{self, Changes};
use crate::font::{compare_range, search};

/// Limits for broken or hostile fonts: how much is done for one text, for each
/// of its characters, and at most.
const STEPS: usize = 50_000;
const STEPS_PER_CHARACTER: usize = 10_000;
const MAX_STEPS: usize = 1_000_000;
/// About how many nanoseconds a step takes.
const STEP: usize = 20;
const MAX_DEPTH: u8 = 16;
/// The most features of one script, and lookups of one feature.
const MAX_FEATURES: usize = 1024;
const MAX_LOOKUPS: usize = 4096;
/// The longest sequence that a rule can look for.
const MAX_LENGTH: usize = 64;
/// How far a letter can be from its marks.
const MAX_MARKS: usize = 256;
/// How many times longer the text can get.
const MAX_GROWTH: usize = 16;

/// The part of a table that an offset inside it points to.
pub(super) fn part(table: &[u8], position: usize) -> Option<&[u8]> {
    let offset = usize::from(u16_at(table, position)?);
    table.get(offset..).filter(|_| offset != 0)
}

/// A range of glyphs in a list of them: the first, the last, and a number.
pub(super) fn range(list: &[u8], i: usize) -> Option<(u16, u16, u16)> {
    let range = slice(list, 4 + 6 * i, 6)?;
    Some((u16_at(range, 0)?, u16_at(range, 2)?, u16_at(range, 4)?))
}

/// Finds the range with a glyph. Returns where it starts, and its number.
fn in_ranges(list: &[u8], count: usize, glyph: u16) -> Option<(u16, u16)> {
    let i = search(count, |i| {
        let (first, last, _) = range(list, i)?;
        Some(compare_range(&(first..=last), &glyph))
    })?;
    range(list, i).map(|(first, _, number)| (first, number))
}

/// The position of a glyph in a coverage table.
pub(super) fn coverage(table: &[u8], glyph: u16) -> Option<usize> {
    let count = usize::from(u16_at(table, 2)?);
    match u16_at(table, 0)? {
        1 => search(count, |i| Some(u16_at(table, 4 + 2 * i)?.cmp(&glyph))),
        2 => {
            let (start, first) = in_ranges(table, count, glyph)?;
            Some(usize::from(first) + usize::from(glyph - start))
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
            in_ranges(table, count, glyph).map(|(_, class)| class)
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

    /// Finds out what a glyph is. The guess is for fonts that do not say it.
    fn classify(&self, glyph: &mut Glyph, guess: Kind) {
        glyph.kind = match self.kinds.map(|table| class(table, glyph.id)) {
            None => guess,
            Some(1) => Kind::Base,
            Some(2) => Kind::Ligature,
            Some(3) => Kind::Mark,
            Some(_) => Kind::Other,
        };
        let classes = self.mark_classes;
        glyph.mark_class = classes.map_or(0, |table| class(table, glyph.id));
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

/// Features that are not for every glyph. Each has a bit in
/// [`Glyph::features`].
const SELECTIVE: [&[u8; 4]; 21] = [
    b"isol", b"init", b"medi", b"med2", b"fina", b"fin2", b"fin3", b"rtlm", b"rphf", b"pref",
    b"blwf", b"abvf", b"half", b"pstf", b"cfar", b"ljmo", b"vjmo", b"tjmo", b"numr", b"dnom",
    b"frac",
];

/// The bit that all glyphs have.
pub(super) const ALWAYS: u32 = 1 << 31;

/// The bit of a feature that is not for every glyph.
pub(super) fn bit(tag: &[u8; 4]) -> u32 {
    let index = SELECTIVE.iter().position(|other| *other == tag);
    index.map_or(ALWAYS, |index| 1 << index)
}

// How the rules of a feature are applied, as bits.

/// They stay inside of a syllable.
pub(super) const SYLLABLE: u8 = 1;
/// The zero width joiner is not skipped.
pub(super) const JOINER: u8 = 2;
/// Nor is the zero width non-joiner, not even around what is replaced.
pub(super) const NON_JOINER: u8 = 4;
/// Only for glyphs that have the bit of the feature.
pub(super) const MARKED: u8 = 8;
/// If there is a choice, a different one is made each time.
pub(super) const RANDOM: u8 = 16;

/// What a lookup is used for.
#[derive(Clone, Copy, Debug)]
pub(super) struct Scope {
    pub(super) features: u32,
    pub(super) flags: u8,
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
        for glyph in &mut buffer.glyphs {
            buffer.gdef.classify(glyph, glyph.kind);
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
        glyph.is_replaced = true;
        glyph.hidden = Hidden::No;
        glyph.space = None;
        self.gdef.classify(glyph, kind);
    }

    /// Makes one letter of the glyphs in a range, and of all that belong to
    /// the same letters as those.
    pub(super) fn merge_clusters(&mut self, range: Range<usize>) {
        let glyphs = &mut self.glyphs;
        let clusters = glyphs[range.clone()].iter().map(|glyph| glyph.cluster);
        let Some(cluster) = clusters.min() else {
            return;
        };
        let (mut start, mut end) = (range.start, range.end);
        while end < glyphs.len() && glyphs[end].cluster == glyphs[end - 1].cluster {
            end += 1;
        }
        while start > 0 && glyphs[start - 1].cluster == glyphs[start].cluster {
            start -= 1;
        }
        for glyph in &mut glyphs[start..end] {
            glyph.cluster = cluster;
        }
    }

    /// Moves a glyph to another place, which makes one letter of all that is
    /// in between.
    pub(super) fn move_glyph(&mut self, from: usize, to: usize) {
        self.merge_clusters(from.min(to)..from.max(to) + 1);
        if from < to {
            self.glyphs[from..=to].rotate_left(1);
        } else {
            self.glyphs[to..=from].rotate_right(1);
        }
    }

    /// Whether a rule skips a glyph because of what the font says about it.
    pub(super) fn is_ignored(&self, i: usize, filter: Filter) -> bool {
        let glyph = &self.glyphs[i];
        let flags = filter.flags;
        match glyph.kind {
            Kind::Other => false,
            Kind::Base => flags & 2 != 0,
            Kind::Ligature => flags & 4 != 0,
            Kind::Mark if flags & 8 != 0 => true,
            Kind::Mark if flags & 0x10 != 0 => !self.gdef.is_in_set(filter.mark_set, glyph.id),
            Kind::Mark => flags >> 8 != 0 && flags >> 8 != glyph.mark_class,
        }
    }

    pub(super) fn next(&self, i: usize, filter: Filter) -> Option<usize> {
        (i + 1..self.glyphs.len()).find(|i| self.is_seen(*i, filter))
    }

    pub(super) fn previous(&self, i: usize, filter: Filter) -> Option<usize> {
        (0..i).rev().find(|i| self.is_seen(*i, filter))
    }

    pub(super) fn is_seen(&self, i: usize, filter: Filter) -> bool {
        !self.is_ignored(i, filter) && !filter.passes(self.glyphs[i].hidden, false)
    }

    /// Whether one rule can be about two glyphs. It cannot if they are marks
    /// on different letters of a ligature, except where the ligature itself
    /// is skipped.
    fn belong_together(&self, first: usize, other: usize, filter: Filter) -> bool {
        let part = |i: usize| (self.glyphs[i].ligature, self.glyphs[i].component);
        let (a, b) = (part(first), part(other));
        if a.0 == 0 || a.1 == 0 {
            return b.0 == 0 || b.1 == 0 || b.0 == a.0;
        }
        let mut same = (0..first)
            .rev()
            .take(MAX_MARKS)
            .take_while(|i| part(*i).0 == a.0);
        a == b
            || same
                .find(|i| part(*i).1 == 0)
                .is_some_and(|i| self.is_ignored(i, filter))
    }
}

/// Which glyphs the rules of a lookup skip.
#[derive(Clone, Copy, Debug)]
pub(super) struct Filter {
    pub(super) flags: u16,
    mark_set: u16,
    scope: Scope,
    is_gpos: bool,
}

impl Filter {
    /// The same, but with all glyphs that are not marks, and only the marks
    /// that the rules do not skip.
    pub(super) fn for_marks(self) -> Self {
        Self {
            flags: self.flags & !0b1110,
            ..self
        }
    }

    fn across_syllables(mut self) -> Self {
        self.scope.flags &= !SYLLABLE;
        self
    }

    pub(super) fn is_random(self) -> bool {
        self.scope.flags & RANDOM != 0
    }

    /// Whether a character that cannot be seen is skipped if it does not fit.
    pub(super) fn passes(self, hidden: Hidden, is_context: bool) -> bool {
        let flags = self.scope.flags;
        match hidden {
            Hidden::No | Hidden::Kept => false,
            Hidden::Yes => true,
            Hidden::Joiner => is_context || flags & JOINER == 0,
            Hidden::NonJoiner => self.is_gpos || (is_context && flags & NON_JOINER == 0),
        }
    }
}

/// One of the two tables, for one script.
pub(super) struct Layout<'a> {
    table: &'a [u8],
    lookups: &'a Lookups,
    is_gpos: bool,
    pub(super) right_to_left: bool,
    /// The name of the script for which the font has rules.
    pub(super) script: Option<[u8; 4]>,
    /// The features for it: their names and where they are.
    features: Vec<([u8; 4], &'a [u8])>,
    /// The features that were applied, and how.
    pub(super) used: Vec<Feature>,
    /// How places change in a variable font.
    changes: Option<Changes<'a>>,
    /// How long the text was before the current lookup.
    length: usize,
    /// How much can still be done, and how much was done.
    steps: usize,
    used_steps: usize,
    random: u32,
}

/// Compares a glyph with a number in a rule.
type Matcher<'a> = &'a dyn Fn(u16, u16) -> bool;

/// A rule for a sequence of glyphs. The first one is known already.
struct Sequence<'a> {
    before: Numbers<'a>,
    input: Numbers<'a>,
    after: Numbers<'a>,
    /// Which lookups to apply at which places, and how many there are.
    actions: &'a [u8],
    count: usize,
}

impl<'a> Sequence<'a> {
    /// The length of the input can include glyphs that are not in the list.
    fn read(table: &'a [u8], start: usize, is_chained: bool, missing: usize) -> Option<Self> {
        let (before, input, after, at) = if is_chained {
            let (before, at) = counted(table, start, 0)?;
            let (input, at) = counted(table, at, missing)?;
            let (after, at) = counted(table, at, 0)?;
            (before, input, after, at)
        } else {
            let count = usize::from(u16_at(table, start)?).checked_sub(missing)?;
            let input = Numbers::read(table, start + 4, count)?;
            (Numbers::default(), input, Numbers::default(), start + 2)
        };
        let skipped = if is_chained { 0 } else { 2 * input.0.len() };
        Some(Self {
            before,
            input,
            after,
            actions: table.get(at + 2 + skipped..)?,
            count: usize::from(u16_at(table, at)?),
        })
    }
}

impl<'a> Layout<'a> {
    /// The place is the one of a form of a variable font. The length of the
    /// text decides how much can be done, and so does the time that is left in
    /// nanoseconds.
    pub(super) fn new(
        table: &'a [u8],
        lookups: &'a Lookups,
        is_gpos: bool,
        script: [u8; 4],
        place: &[f64],
        length: usize,
        left: usize,
    ) -> Self {
        let mut layout = Self {
            table,
            lookups,
            is_gpos,
            right_to_left: false,
            script: None,
            features: Vec::new(),
            used: Vec::new(),
            changes: None,
            length,
            steps: 0,
            used_steps: 0,
            random: 1,
        };
        let steps = (STEPS + STEPS_PER_CHARACTER * length).min(MAX_STEPS);
        layout.steps = steps.min(left / STEP);
        let _ = layout.find_features(script, place);
        layout
    }

    /// About how many nanoseconds it took so far.
    pub(super) fn effort(&self) -> usize {
        STEP * self.used_steps
    }

    /// The same for places that change in a variable font.
    pub(super) fn with_changes(self, changes: Option<Changes<'a>>) -> Self {
        Self { changes, ..self }
    }

    /// By how much a number changes. A table says that, to which there is an
    /// offset.
    pub(super) fn change(&self, table: &[u8], position: usize) -> f64 {
        let change = |changes: Changes| changes.of(part(table, position)?);
        self.changes.and_then(change).unwrap_or(0.0)
    }

    /// Counts what is done, so that it ends at some point.
    pub(super) fn step(&mut self) -> Option<()> {
        self.steps(1)
    }

    /// The same for something that takes as long as several steps.
    pub(super) fn steps(&mut self, count: usize) -> Option<()> {
        let rest = self.steps.checked_sub(count);
        self.used_steps += count.min(self.steps);
        self.steps = rest.unwrap_or(0);
        rest.map(|_| ())
    }

    /// A number that is hard to guess, but always the same for the same text.
    pub(super) fn random(&mut self) -> u32 {
        self.random = self.random.wrapping_mul(48271) % 0x7fff_ffff;
        self.random
    }

    fn find_features(&mut self, script: [u8; 4], place: &[f64]) -> Option<()> {
        let find = |table: &'a [u8], first: usize, count: usize, tag: [u8; 4]| {
            (0..count).find_map(|i| {
                let record = slice(table, first + 6 * i, 6)?;
                (record[..4] == tag).then(|| part(table, first + 6 * i + 4))?
            })
        };
        let scripts = part(self.table, 4)?;
        let count = usize::from(u16_at(scripts, 0)?);
        let names = tags(script);
        let others = [*b"DFLT", *b"dflt", *b"latn"];
        let (tag, table) = names
            .into_iter()
            .chain(others)
            .find_map(|tag| Some((tag, find(scripts, 2, count, tag)?)))?;
        self.script = Some(tag);
        let languages = usize::from(u16_at(table, 2)?);
        let system = language(script)
            .and_then(|tag| find(table, 4, languages, tag))
            .or_else(|| part(table, 0))?;
        let all = part(self.table, 6)?;
        // Some features are different in some forms of a variable font.
        let others = variations::other_features(self.table, place).unwrap_or_default();
        let count = usize::from(u16_at(system, 4)?).min(MAX_FEATURES);
        self.steps(count * (1 + others.len() / 16))?;
        let feature = |index: u16| {
            let record = 2 + 6 * usize::from(index);
            let tag = slice(all, record, 4)?.try_into().ok()?;
            let other = others.iter().find(|(other, _)| *other == index);
            let table = other.map_or_else(|| part(all, record + 4), |(_, table)| Some(*table))?;
            Some((tag, table))
        };
        // One feature can be required, whatever its name is.
        if let Some(index) = u16_at(system, 2).filter(|index| *index != 0xffff)
            && let Some((_, table)) = feature(index)
        {
            self.features.push((*b"rlig", table));
        }
        let indices = (0..count).map_while(|i| u16_at(system, 6 + 2 * i));
        self.features.extend(indices.filter_map(feature));
        Some(())
    }

    pub(super) fn has(&self, tag: &[u8; 4]) -> bool {
        self.features.iter().any(|(other, _)| other == tag)
    }

    /// The numbers of the lookups of a feature.
    pub(super) fn lookups(&self, tag: &[u8; 4]) -> impl Iterator<Item = u16> {
        let features = self.features.iter().filter(move |(other, _)| other == tag);
        let lookups = features.flat_map(|(_, table)| {
            let count = usize::from(u16_at(table, 2).unwrap_or(0));
            (0..count).map_while(|i| u16_at(table, 4 + 2 * i))
        });
        lookups.take(MAX_LOOKUPS)
    }

    fn lookup(&self, index: u16) -> Option<&'a Lookup> {
        self.lookups.get(self.table, self.is_gpos, index)
    }

    /// Applies the rules of some features together, in the order in which the
    /// font has them. The features come with bits for how that is done.
    pub(super) fn stage(&mut self, buffer: &mut Buffer, features: &[Features]) {
        let start = self.used.len();
        for (flags, tags) in features {
            self.used.extend(tags.iter().map(|tag| (*flags, **tag)));
        }
        let used = std::mem::take(&mut self.used);
        self.apply_features(buffer, &used[start..]);
        self.used = used;
    }

    pub(super) fn apply_features(&mut self, buffer: &mut Buffer, features: &[Feature]) {
        let mut found: Vec<(u16, Scope)> = Vec::new();
        for (flags, tag) in features {
            if self.steps(self.features.len() / 32).is_none() {
                return;
            }
            let is_marked = flags & MARKED != 0;
            let scope = Scope {
                features: if is_marked { bit(tag) } else { ALWAYS },
                flags: *flags,
            };
            found.extend(self.lookups(tag).map(|lookup| (lookup, scope)));
        }
        if self.steps(found.len()).is_none() {
            return;
        }
        found.sort_by_key(|(index, _)| *index);
        // The same rules can be used by several features.
        found.dedup_by(|(other, more), (index, scope)| {
            let is_same = other == index;
            if is_same {
                scope.features |= more.features;
                scope.flags |= more.flags & (JOINER | NON_JOINER);
            }
            is_same
        });
        for (index, scope) in found {
            let _ = self.apply(index, buffer, scope);
        }
    }

    /// What a lookup skips when it is used for some of the glyphs.
    fn filter(&self, lookup: &Lookup, scope: Scope) -> Filter {
        Filter {
            flags: lookup.flags,
            mark_set: lookup.mark_set,
            scope,
            is_gpos: self.is_gpos,
        }
    }

    /// Applies a lookup everywhere.
    fn apply(&mut self, index: u16, buffer: &mut Buffer, scope: Scope) -> Option<()> {
        let lookup = self.lookup(index)?;
        let filter = self.filter(lookup, scope);
        self.length = buffer.glyphs.len();
        self.steps(self.length / 16)?;
        let is_wanted = |buffer: &Buffer, i: usize| {
            let glyph = &buffer.glyphs[i];
            lookup.starts.may_have(glyph.id)
                && glyph.features & scope.features != 0
                && !buffer.is_ignored(i, filter)
        };
        if !self.is_gpos
            && lookup
                .subtables
                .first()
                .is_some_and(|first| first.kind == 8)
        {
            for i in (0..buffer.glyphs.len()).rev() {
                if is_wanted(buffer, i) {
                    self.apply_at(lookup, filter, buffer, i, 0)?;
                }
            }
            return Some(());
        }
        let mut i = 0;
        while i < buffer.glyphs.len() {
            let mut next = i + 1;
            if is_wanted(buffer, i) {
                next = self.apply_at(lookup, filter, buffer, i, 0)?.unwrap_or(next);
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
        lookup: &'a Lookup,
        filter: Filter,
        buffer: &mut Buffer,
        i: usize,
        depth: u8,
    ) -> Option<Option<usize>> {
        let id = buffer.glyphs[i].id;
        let fits = |subtable: &&Subtable| subtable.starts.may_have(id);
        for subtable in lookup.subtables.iter().filter(fits) {
            self.step()?;
            let kind = subtable.kind;
            let table = self.table.get(subtable.at..)?;
            let next = match (self.is_gpos, kind) {
                (false, 5 | 6) | (true, 7 | 8) => {
                    let is_chained = kind == if self.is_gpos { 8 } else { 6 };
                    self.sequences(table, is_chained, id, |layout, sequence, matchers| {
                        let places = layout.find_sequence(filter, buffer, i, sequence, matchers)?;
                        layout.nested(sequence, filter.scope, buffer, places, depth)
                    })
                }
                (false, kind) => self.replace_at(kind, table, filter, buffer, i),
                (true, kind) => self.position_at(kind, table, filter, buffer, i),
            };
            if next.is_some() {
                return Some(next);
            }
        }
        Some(None)
    }

    /// Goes through the rules for sequences that start with a glyph until
    /// there is a result.
    fn sequences<T>(
        &mut self,
        table: &'a [u8],
        is_chained: bool,
        id: u16,
        mut attempt: impl FnMut(&mut Self, &Sequence<'a>, [Matcher; 3]) -> Option<T>,
    ) -> Option<T> {
        let format = u16_at(table, 0)?;
        if format == 3 {
            let mut sequence = Sequence::read(table, 2, is_chained, 0)?;
            let is_covered = |id: u16, offset: u16| covers(table, offset, id);
            let (first, rest) = sequence.input.split_first()?;
            if !is_covered(id, first) {
                return None;
            }
            sequence.input = rest;
            return attempt(self, &sequence, [&is_covered; 3]);
        }
        let covered = coverage(part(table, 2)?, id)?;
        let classes = |position: usize| part(table, position).unwrap_or_default();
        let by_class = |table: &'a [u8]| move |id: u16, number: u16| class(table, id) == number;
        let by_id = |id: u16, number: u16| id == number;
        let (before, input, after);
        let (set, matchers): (_, [Matcher; 3]) = match format {
            1 => (part(table, 6 + 2 * covered)?, [&by_id; 3]),
            2 => {
                let [a, b, c] = if is_chained { [4, 6, 8] } else { [4; 3] };
                (before, input, after) = (
                    by_class(classes(a)),
                    by_class(classes(b)),
                    by_class(classes(c)),
                );
                let index = usize::from(class(classes(b), id));
                let sets = if is_chained { 12 } else { 8 };
                if index >= usize::from(u16_at(table, sets - 2)?) {
                    return None;
                }
                (part(table, sets + 2 * index)?, [&before, &input, &after])
            }
            _ => return None,
        };
        for k in 0..usize::from(u16_at(set, 0)?) {
            self.step()?;
            let sequence = part(set, 2 + 2 * k);
            let sequence = sequence.and_then(|rule| Sequence::read(rule, 0, is_chained, 1));
            if let Some(sequence) = sequence
                && let Some(result) = attempt(self, &sequence, matchers)
            {
                return Some(result);
            }
        }
        None
    }

    /// Whether a lookup would replace exactly these glyphs.
    pub(super) fn would_replace(
        &mut self,
        index: u16,
        glyphs: &[u16],
        without_context: bool,
    ) -> bool {
        let (Some(lookup), Some((first, rest))) = (self.lookup(index), glyphs.split_first()) else {
            return false;
        };
        let covered = |table: &[u8]| coverage(part(table, 2)?, *first);
        lookup.subtables.iter().any(|subtable| {
            let table = self.table.get(subtable.at..).unwrap_or_default();
            if self.step().is_none() {
                return false;
            }
            match subtable.kind {
                1..=3 | 8 => rest.is_empty() && covered(table).is_some(),
                4 => covered(table)
                    .and_then(|index| part(table, 6 + 2 * index))
                    .is_some_and(|set| {
                        let count = u16_at(set, 0).unwrap_or(0);
                        self.steps(usize::from(count) / 2).is_some()
                            && ligatures(set)
                                .any(|(_, parts)| parts.iter().eq(rest.iter().copied()))
                    }),
                kind @ (5 | 6) => self
                    .sequences(table, kind == 6, *first, |_, sequence, matchers| {
                        let has_context =
                            !sequence.before.0.is_empty() || !sequence.after.0.is_empty();
                        let input = sequence.input;
                        let fits = input.0.len() == rest.len()
                            && !(has_context && without_context)
                            && rest
                                .iter()
                                .zip(input.iter())
                                .all(|(id, number)| matchers[1](*id, number));
                        fits.then_some(())
                    })
                    .is_some(),
                _ => false,
            }
        })
    }

    /// Looks for the glyphs that a rule asks for, from `i` on. They have to
    /// fit the numbers in the table. Returns the places of those that the rule
    /// is about.
    pub(super) fn find(
        &mut self,
        filter: Filter,
        buffer: &Buffer,
        i: usize,
        numbers: Numbers,
        matches: Matcher,
        side: Side,
    ) -> Option<Vec<usize>> {
        let scope = filter.scope;
        let is_context = side != Side::Input;
        let first = &buffer.glyphs[i];
        let mut places = Vec::new();
        let mut last = i;
        for number in numbers.iter() {
            loop {
                self.step()?;
                last = if side == Side::Before {
                    last.checked_sub(1)?
                } else {
                    last + 1
                };
                let glyph = buffer.glyphs.get(last)?;
                if buffer.is_ignored(last, filter) {
                    continue;
                }
                let is_inside = scope.flags & SYLLABLE == 0 || glyph.syllable == first.syllable;
                let is_wanted = is_context || glyph.features & scope.features != 0;
                if is_inside && is_wanted && matches(glyph.id, number) {
                    break;
                }
                if !filter.passes(glyph.hidden, is_context) {
                    return None;
                }
            }
            if side == Side::Input {
                if !buffer.belong_together(i, last, filter) {
                    return None;
                }
                places.push(last);
            }
        }
        Some(places)
    }

    /// Looks for a sequence between two others.
    fn find_sequence(
        &mut self,
        filter: Filter,
        buffer: &Buffer,
        i: usize,
        sequence: &Sequence,
        matchers: [Matcher; 3],
    ) -> Option<Vec<usize>> {
        let input = sequence.input;
        let mut places = self.find(filter, buffer, i, input, matchers[1], Side::Input)?;
        let last = places.last().copied().unwrap_or(i);
        // As in HarfBuzz, which libass uses, the end of a syllable does not
        // matter for what comes after several glyphs, and for what comes
        // before once the text has another length.
        let anywhere = filter.across_syllables();
        let after = if last == i { filter } else { anywhere };
        let is_even = buffer.glyphs.len() == self.length;
        let before = if is_even { filter } else { anywhere };
        self.find(
            after,
            buffer,
            last,
            sequence.after,
            matchers[2],
            Side::After,
        )?;
        self.find(
            before,
            buffer,
            i,
            sequence.before,
            matchers[0],
            Side::Before,
        )?;
        places.insert(0, i);
        Some(places)
    }

    /// Applies other lookups at places of a sequence that was found.
    fn nested(
        &mut self,
        sequence: &Sequence,
        scope: Scope,
        buffer: &mut Buffer,
        mut places: Vec<usize>,
        depth: u8,
    ) -> Option<usize> {
        let mut end = places.last()? + 1;
        for i in 0..sequence.count.min(MAX_LENGTH) {
            let action = |field: usize| u16_at(sequence.actions, 4 * i + 2 * field);
            let (at, index) = (usize::from(action(0)?), action(1)?);
            let Some(&place) = places.get(at).filter(|_| depth < MAX_DEPTH) else {
                continue;
            };
            let Some(lookup) = self.lookup(index) else {
                continue;
            };
            let filter = self.filter(lookup, scope);
            let length = buffer.glyphs.len();
            if place >= length {
                continue;
            }
            self.apply_at(lookup, filter, buffer, place, depth + 1)?;
            let new_length = buffer.glyphs.len();
            if new_length > length {
                let added = new_length - length;
                end += added;
                for other in &mut places[at + 1..] {
                    *other += added;
                }
                let new = place + 1..=place + added;
                places.splice(at + 1..at + 1, new);
            } else if new_length < length {
                let removed = length - new_length;
                end = end.saturating_sub(removed).max(place);
                let last = (at + 1 + removed).min(places.len());
                places.drain(at + 1..last);
                for other in &mut places[at + 1..] {
                    *other = other.saturating_sub(removed).max(place + 1);
                }
            }
        }
        Some(end.min(buffer.glyphs.len()))
    }
}

/// Which part of a rule is looked for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Before,
    Input,
    After,
}

/// The ligatures that start with a glyph: the new one, and the glyphs that
/// come after the first.
pub(super) fn ligatures(set: &[u8]) -> impl Iterator<Item = (u16, Numbers<'_>)> {
    let count = usize::from(u16_at(set, 0).unwrap_or(0));
    (0..count).filter_map(|k| {
        let rule = part(set, 2 + 2 * k)?;
        Some((u16_at(rule, 0)?, counted(rule, 2, 1)?.0))
    })
}

/// Whether the coverage table at an offset has a glyph.
pub(super) fn covers(table: &[u8], offset: u16, glyph: u16) -> bool {
    table
        .get(usize::from(offset)..)
        .is_some_and(|table| coverage(table, glyph).is_some())
}

/// Several numbers in a table.
#[derive(Clone, Copy, Default)]
pub(super) struct Numbers<'a>(&'a [[u8; 2]]);

impl<'a> Numbers<'a> {
    fn read(table: &'a [u8], start: usize, count: usize) -> Option<Self> {
        let bytes = slice(table, start, 2 * count).filter(|_| count <= MAX_LENGTH)?;
        Some(Self(bytes.as_chunks().0))
    }

    pub(super) fn iter(self) -> impl ExactSizeIterator<Item = u16> {
        self.0.iter().map(|bytes| u16::from_be_bytes(*bytes))
    }

    fn split_first(self) -> Option<(u16, Self)> {
        let (first, rest) = self.0.split_first()?;
        Some((u16::from_be_bytes(*first), Self(rest)))
    }
}

/// A list with its length in front, and where it ends. The length can include
/// numbers that are not there.
pub(super) fn counted(table: &[u8], start: usize, missing: usize) -> Option<(Numbers<'_>, usize)> {
    let count = usize::from(u16_at(table, start)?).checked_sub(missing)?;
    let numbers = Numbers::read(table, start + 2, count)?;
    Some((numbers, start + 2 + 2 * count))
}

/// The names that fonts use for a script, best first.
fn tags(script: [u8; 4]) -> Vec<[u8; 4]> {
    // Scripts for which the way in which fonts work has changed.
    let newer = match &script {
        b"beng" => b"bng2",
        b"deva" => b"dev2",
        b"gujr" => b"gjr2",
        b"guru" => b"gur2",
        b"knda" => b"knd2",
        b"mlym" => b"mlm2",
        b"mymr" => b"mym2",
        b"orya" => b"ory2",
        b"taml" => b"tml2",
        b"telu" => b"tel2",
        b"laoo" => return vec![*b"lao "],
        b"yiii" => return vec![*b"yi  "],
        b"nkoo" => return vec![*b"nko "],
        b"vaii" => return vec![*b"vai "],
        b"hira" => return vec![*b"kana"],
        _ => return vec![script],
    };
    let mut newest = *newer;
    newest[3] = b'3';
    vec![newest, *newer, script]
}

/// The name that fonts use for the most common language of a script.
fn language(script: [u8; 4]) -> Option<[u8; 4]> {
    Some(match &script {
        b"arab" => *b"ARA ",
        b"armn" => *b"HYE ",
        b"beng" => *b"BEN ",
        b"cans" => *b"INU ",
        b"cher" => *b"CHR ",
        b"copt" => *b"COP ",
        b"cyrl" => *b"RUS ",
        b"deva" => *b"HIN ",
        b"ethi" => *b"AMH ",
        b"geor" => *b"KAT ",
        b"grek" => *b"ELL ",
        b"gujr" => *b"GUJ ",
        b"guru" => *b"PAN ",
        b"hang" => *b"KOR ",
        b"hebr" => *b"IWR ",
        b"hira" | b"kana" => *b"JAN ",
        b"khmr" => *b"KHM ",
        b"knda" => *b"KAN ",
        b"laoo" => *b"LAO ",
        b"latn" => *b"ENG ",
        b"mlym" => *b"MAL ",
        b"mong" => *b"MNG ",
        b"mymr" => *b"BRM ",
        b"nkoo" => *b"NKO ",
        b"orya" => *b"ORI ",
        b"sinh" => *b"SNH ",
        b"syrc" => *b"SYR ",
        b"taml" => *b"TAM ",
        b"telu" => *b"TEL ",
        b"tglg" => *b"TGL ",
        b"thaa" => *b"DIV ",
        b"thai" => *b"THA ",
        b"tibt" => *b"TIB ",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::sample::{self, Sample, far, ligature, rules, table, words};

    #[test]
    fn lists_of_glyphs() {
        let lists = [
            sample::coverage(&[3, 4, 5, 9]),
            words(&[2, 2, 3, 5, 0, 9, 9, 3]),
        ];
        for list in lists {
            let places = [2, 3, 5, 6, 9, 10].map(|glyph| coverage(&list, glyph));
            assert_eq!(places, [None, Some(0), Some(2), None, Some(3), None]);
        }
        let classes = [
            words(&[1, 3, 4, 1, 2, 0, 1]),
            words(&[2, 3, 3, 3, 1, 4, 4, 2, 6, 6, 1]),
        ];
        for list in classes {
            let classes = [2, 3, 4, 5, 6, 7].map(|glyph| class(&list, glyph));
            assert_eq!(classes, [0, 1, 2, 0, 1, 0]);
        }
    }

    #[test]
    fn rules_skip_some_marks() {
        // The font knows two marks of different classes, and one set with the
        // second one. The letters are a ligature if there is nothing between.
        let shape = |flags: i32, text: &str| {
            let font = Sample::new("abz\u{301}\u{302}");
            let sets = table![1, 1, far(sample::coverage(&[5]))];
            let kinds = words(&[1, 1, 5, 1, 1, 1, 3, 3]);
            let classes = words(&[1, 4, 2, 1, 2]);
            let gdef = table![1, 2, kinds, 0, 0, classes, sets];
            let (kind, _, rule) = ligature(&[1, 2], 3);
            let table = rules(b"latn", &[(b"liga", &[0])], vec![(kind, flags, rule)]);
            font.with(b"GDEF", gdef).with(b"GSUB", table).shape(text)
        };
        let [first, second] = ["a\u{301}b", "a\u{302}b"];
        assert_eq!(shape(0, first), first);
        assert_eq!(shape(8, first), "z\u{301}");
        // Only marks of one class matter.
        assert_eq!(shape(0x100, first), first);
        assert_eq!(shape(0x100, second), "z\u{302}");
        // Only marks in the set do.
        assert_eq!(shape(0x10, first), "z\u{301}");
        assert_eq!(shape(0x10, second), second);
    }

    #[test]
    fn scripts_and_their_rules() {
        let other = || vec![(1, 0, table![1, sample::coverage(&[1]), 1])];
        let shape = |script: &[u8; 4], feature: &[u8; 4], text: &str| {
            let table = rules(script, &[(feature, &[0])], other());
            Sample::new("abc").with(b"GSUB", table).shape(text)
        };
        assert_eq!(shape(b"latn", b"ccmp", "ac"), "bc");
        assert_eq!(shape(b"DFLT", b"ccmp", "ac"), "bc");
        assert_eq!(shape(b"cyrl", b"ccmp", "ac"), "ac");
        // Features that nobody asked for.
        assert_eq!(shape(b"latn", b"smcp", "ac"), "ac");
        assert_eq!(tags(*b"deva"), [*b"dev3", *b"dev2", *b"deva"]);
        assert_eq!(tags(*b"grek"), [*b"grek"]);
    }
}
