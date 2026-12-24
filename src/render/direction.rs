//! Text that is written from right to left, and the scripts of characters.

use super::layout::Glyph;
use crate::unicode::{self, BidiClass};

/// The directions of the text of an event.
#[derive(Debug)]
pub(super) struct Direction {
    classes: Vec<BidiClass>,
    /// Odd levels are from right to left.
    pub(super) levels: Vec<u8>,
    /// The main direction around each character.
    bases: Vec<u8>,
    /// Whether the text is put in order as a whole. If not, that only happens
    /// inside of runs that look the same, like in older renderers.
    pub(super) whole: bool,
    /// Whether each character is put in order apart from the one before it.
    separate: Vec<bool>,
}

impl Direction {
    /// Characters come with a flag that says whether they start a new run.
    pub(super) fn new(text: &[char], separate: Vec<bool>, whole: bool) -> Self {
        let classes: Vec<BidiClass> = text.iter().map(|c| unicode::bidi_class(*c)).collect();
        let mut levels = Vec::with_capacity(text.len());
        let mut bases = Vec::with_capacity(text.len());
        let mut start = 0;
        for i in 0..text.len() {
            let ends = text[i] == '\n' || i + 1 == text.len() || (!whole && separate[i + 1]);
            if ends {
                let base = if whole { None } else { Some(0) };
                let (part, base) = unicode::levels(&classes[start..=i], base);
                levels.extend(part);
                bases.resize(i + 1, base);
                start = i + 1;
            }
        }
        Self {
            classes,
            levels,
            bases,
            whole,
            separate,
        }
    }

    pub(super) fn is_right_to_left(&self, i: usize) -> bool {
        self.levels[i] % 2 == 1
    }

    /// The order in which to show the glyphs of a line, from left to right.
    pub(super) fn order(&self, line: std::ops::Range<usize>) -> Vec<usize> {
        let mut order = Vec::with_capacity(line.len());
        let mut start = line.start;
        for i in line.clone() {
            if i + 1 == line.end || (!self.whole && self.separate[i + 1]) {
                let (classes, levels) = (&self.classes[start..=i], &self.levels[start..=i]);
                let part = unicode::order(classes, levels, self.bases[start]);
                order.extend(part.into_iter().map(|k| start + k));
                start = i + 1;
            }
        }
        order
    }
}

/// The script of each character. What many scripts use belongs to the letter
/// before it, or else to the next one.
pub(super) fn scripts(text: &[char]) -> Vec<[u8; 4]> {
    let mut scripts: Vec<[u8; 4]> = text.iter().map(|c| unicode::script(*c)).collect();
    let is_shared = |script: &[u8; 4]| matches!(script, b"zyyy" | b"zinh");
    let fill = |script: &mut [u8; 4], last: &mut Option<[u8; 4]>| {
        if !is_shared(script) {
            *last = Some(*script);
        } else if let Some(last) = last {
            *script = *last;
        }
    };
    let mut last = None;
    scripts
        .iter_mut()
        .for_each(|script| fill(script, &mut last));
    let mut last = None;
    let from_end = scripts.iter_mut().rev();
    from_end.for_each(|script| fill(script, &mut last));
    scripts
}

/// Puts the glyphs of a line next to each other.
pub(super) fn put_in_order(glyphs: &mut [Glyph], order: &[usize]) {
    let mut x = 0.0;
    for &i in order {
        glyphs[i].x = x;
        if !glyphs[i].skip {
            x += glyphs[i].advance;
        }
    }
}
