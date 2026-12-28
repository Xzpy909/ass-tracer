//! The Unicode Bidirectional Algorithm: in which order to put text that mixes
//! scripts written from left to right and from right to left.
//!
//! Pairs of brackets get no special treatment, because older renderers do
//! not know that rule and scripts were made for them.

use super::BidiClass::{self, *};

/// How deep directions can be nested.
const MAX_DEPTH: u8 = 125;

/// How deep directions are nested at each character. Odd levels are from right
/// to left. Without a base level, the first letter decides it. The base level
/// is returned as well.
pub(crate) fn levels(classes: &[BidiClass], base: Option<u8>) -> (Vec<u8>, u8) {
    let base = base.unwrap_or_else(|| first_strong(classes).unwrap_or(0));
    let mut levels = vec![base; classes.len()];
    let mut resolved = classes.to_vec();
    explicit(classes, &mut resolved, &mut levels, base);
    let nested = levels.clone();
    for sequence in sequences(classes, &nested) {
        let start = *sequence.first().unwrap_or(&0);
        let end = *sequence.last().unwrap_or(&0);
        let level = nested[start];
        // The directions around the sequence.
        let visible = |i: &usize| !is_removed(classes[*i]);
        let before = (0..start).rev().find(visible).map_or(base, |i| nested[i]);
        let after = if is_isolate(classes[end]) {
            base
        } else {
            let next = (end + 1..classes.len()).find(visible);
            next.map_or(base, |i| nested[i])
        };
        let edge = |other: u8| direction(level.max(other));
        weak(&mut resolved, &sequence, edge(before));
        neutral(&mut resolved, &sequence, level, edge(before), edge(after));
        for &i in &sequence {
            levels[i] += match (level % 2, resolved[i]) {
                (0, R) | (1, L | EN | AN) => 1,
                (0, EN | AN) => 2,
                _ => 0,
            };
        }
    }
    // What was left out goes along with what is before it.
    let mut last = base;
    for (level, class) in levels.iter_mut().zip(classes) {
        if is_removed(*class) {
            *level = last;
        }
        last = *level;
    }
    // Separators, and spaces before them or at the end, are at the base level.
    let mut at_end = true;
    for (level, class) in levels.iter_mut().zip(classes).rev() {
        match class {
            B | S => at_end = true,
            class if is_space(*class) => {}
            _ => at_end = false,
        }
        if at_end {
            *level = base;
        }
    }
    (levels, base)
}

/// The order in which to show the characters of a line, from left to right.
pub(crate) fn order(classes: &[BidiClass], levels: &[u8], base: u8) -> Vec<usize> {
    let mut levels = levels.to_vec();
    let spaces = classes
        .iter()
        .rev()
        .take_while(|class| matches!(class, B | S) || is_space(**class));
    let spaces = spaces.count().min(levels.len());
    let text = levels.len() - spaces;
    levels[text..].fill(base);
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let highest = levels.iter().copied().max().unwrap_or(0);
    let lowest = levels.iter().copied().filter(|level| level % 2 == 1).min();
    for limit in (lowest.unwrap_or(u8::MAX)..=highest).rev() {
        let same = |a: &usize, b: &usize| (levels[*a] >= limit) == (levels[*b] >= limit);
        // Parts of higher levels are already turned around, but stay together.
        for part in order.chunk_by_mut(same) {
            if levels[part[0]] >= limit {
                part.reverse();
            }
        }
    }
    order
}

fn direction(level: u8) -> BidiClass {
    if level % 2 == 1 { R } else { L }
}

fn is_isolate(class: BidiClass) -> bool {
    matches!(class, LRI | RLI | FSI)
}

fn is_removed(class: BidiClass) -> bool {
    matches!(class, LRE | LRO | RLE | RLO | PDF | BN)
}

fn is_space(class: BidiClass) -> bool {
    class == WS || class == PDI || is_isolate(class) || is_removed(class)
}

/// The level that the first letter outside of any isolate asks for.
fn first_strong(classes: &[BidiClass]) -> Option<u8> {
    let mut depth = 0u32;
    for class in classes {
        match class {
            LRI | RLI | FSI => depth += 1,
            PDI if depth > 0 => depth -= 1,
            L if depth == 0 => return Some(0),
            R | AL if depth == 0 => return Some(1),
            B => break,
            _ => {}
        }
    }
    None
}

/// Follows the characters that control the order (rules X1 to X8).
fn explicit(classes: &[BidiClass], resolved: &mut [BidiClass], levels: &mut [u8], base: u8) {
    struct Entry {
        level: u8,
        forced: Option<BidiClass>,
        isolate: bool,
    }
    let mut stack = vec![Entry {
        level: base,
        forced: None,
        isolate: false,
    }];
    // How many opened directions were too deep and have to be closed again.
    let (mut lost_isolates, mut lost_embeddings) = (0u32, 0u32);
    let mut isolates = 0u32;
    for (i, &class) in classes.iter().enumerate() {
        // There is always one entry left.
        let (level, forced) = stack.last().map_or((base, None), |e| (e.level, e.forced));
        levels[i] = level;
        let up = |right: bool| {
            let next = level + 1;
            if (next % 2 == 1) == right {
                next
            } else {
                next + 1
            }
        };
        match class {
            LRE | LRO | RLE | RLO => {
                let next = up(matches!(class, RLE | RLO));
                if next <= MAX_DEPTH && lost_isolates == 0 && lost_embeddings == 0 {
                    stack.push(Entry {
                        level: next,
                        forced: match class {
                            LRO => Some(L),
                            RLO => Some(R),
                            _ => None,
                        },
                        isolate: false,
                    });
                } else if lost_isolates == 0 {
                    lost_embeddings += 1;
                }
            }
            LRI | RLI | FSI => {
                resolved[i] = forced.unwrap_or(class);
                let is_lost = level >= MAX_DEPTH || lost_isolates > 0 || lost_embeddings > 0;
                let right = match class {
                    // Finding this out takes long, and it makes no difference
                    // for those that are too deep.
                    FSI if is_lost => false,
                    FSI => first_strong(until_closed(&classes[i + 1..])) == Some(1),
                    class => class == RLI,
                };
                let next = up(right);
                if next <= MAX_DEPTH && lost_isolates == 0 && lost_embeddings == 0 {
                    isolates += 1;
                    stack.push(Entry {
                        level: next,
                        forced: None,
                        isolate: true,
                    });
                } else {
                    lost_isolates += 1;
                }
            }
            PDI => {
                if lost_isolates > 0 {
                    lost_isolates -= 1;
                } else if isolates > 0 {
                    lost_embeddings = 0;
                    while stack.pop().is_some_and(|entry| !entry.isolate) {}
                    isolates -= 1;
                }
                let (level, forced) = stack.last().map_or((base, None), |e| (e.level, e.forced));
                levels[i] = level;
                resolved[i] = forced.unwrap_or(class);
            }
            PDF => {
                if lost_isolates > 0 {
                } else if lost_embeddings > 0 {
                    lost_embeddings -= 1;
                } else if stack.len() > 1 && stack.last().is_some_and(|entry| !entry.isolate) {
                    stack.pop();
                }
            }
            B => levels[i] = base,
            BN => {}
            _ => resolved[i] = forced.unwrap_or(class),
        }
    }
}

/// The classes up to the end of the isolate that they start in.
fn until_closed(classes: &[BidiClass]) -> &[BidiClass] {
    let mut depth = 0u32;
    for (i, class) in classes.iter().enumerate() {
        match class {
            LRI | RLI | FSI => depth += 1,
            PDI if depth == 0 => return &classes[..i],
            PDI => depth -= 1,
            _ => {}
        }
    }
    classes
}

/// Collects characters that belong together: neighbours of the same level,
/// going on after an isolate where they were before it (rule X10).
fn sequences(classes: &[BidiClass], levels: &[u8]) -> Vec<Vec<usize>> {
    let mut sequences: Vec<Vec<usize>> = Vec::new();
    // The sequences that wait for the end of an isolate.
    let mut waiting: Vec<usize> = Vec::new();
    let mut current: Option<usize> = None;
    let mut last: Option<usize> = None;
    for i in (0..classes.len()).filter(|i| !is_removed(classes[*i])) {
        let continues =
            last.is_some_and(|last| levels[last] == levels[i] && !is_isolate(classes[last]));
        let mut sequence = current.filter(|_| continues);
        if classes[i] == PDI
            && let Some(index) = waiting.pop()
        {
            // An isolate that was too deep has no level of its own.
            let last = sequences[index].last().copied();
            if last.is_some_and(|last| levels[last] == levels[i]) {
                sequence = Some(index);
            }
        }
        let index = sequence.unwrap_or_else(|| {
            sequences.push(Vec::new());
            sequences.len() - 1
        });
        sequences[index].push(i);
        if is_isolate(classes[i]) {
            waiting.push(index);
        } else if classes[i] == B {
            waiting.clear();
        }
        current = Some(index);
        last = Some(i);
    }
    sequences
}

/// Decides about marks, numbers and what is around them (rules W1 to W7).
fn weak(classes: &mut [BidiClass], sequence: &[usize], before: BidiClass) {
    let mut last = before;
    let mut strong = before;
    for &i in sequence {
        if classes[i] == NSM {
            classes[i] = if is_isolate(last) || last == PDI {
                ON
            } else {
                last
            };
        }
        last = classes[i];
        match last {
            L | R | AL => strong = last,
            EN if strong == AL => classes[i] = AN,
            _ => {}
        }
    }
    for &i in sequence {
        if classes[i] == AL {
            classes[i] = R;
        }
    }
    for part in sequence.windows(3) {
        let [a, b, c] = [part[0], part[1], part[2]].map(|i| classes[i]);
        if a == c && ((matches!(b, ES | CS) && a == EN) || (b == CS && a == AN)) {
            classes[part[1]] = a;
        }
    }
    let mut i = 0;
    while i < sequence.len() {
        let end = (i..sequence.len()).find(|k| classes[sequence[*k]] != ET);
        let end = end.unwrap_or(sequence.len());
        if end > i {
            let number = |k: Option<&usize>| k.is_some_and(|k| classes[*k] == EN);
            let near = number(sequence.get(end)) || (i > 0 && number(sequence.get(i - 1)));
            for &k in &sequence[i..end] {
                classes[k] = if near { EN } else { ON };
            }
        }
        i = end + 1;
    }
    let mut strong = before;
    for &i in sequence {
        match classes[i] {
            ES | CS => classes[i] = ON,
            L | R => strong = classes[i],
            EN if strong == L => classes[i] = L,
            _ => {}
        }
    }
}

/// Gives everything else the direction of what is around it (rules N1, N2).
fn neutral(
    classes: &mut [BidiClass],
    sequence: &[usize],
    level: u8,
    before: BidiClass,
    after: BidiClass,
) {
    let is_neutral = |class: BidiClass| matches!(class, B | S | WS | ON | PDI) || is_isolate(class);
    let strong = |class: BidiClass| if class == L { L } else { R };
    let mut left = before;
    let mut i = 0;
    while i < sequence.len() {
        let class = classes[sequence[i]];
        if !is_neutral(class) {
            left = strong(class);
            i += 1;
            continue;
        }
        let end = (i..sequence.len()).find(|k| !is_neutral(classes[sequence[*k]]));
        let right = end.map_or(after, |k| strong(classes[sequence[k]]));
        let end = end.unwrap_or(sequence.len());
        for &k in &sequence[i..end] {
            classes[k] = if left == right {
                left
            } else {
                direction(level)
            };
        }
        i = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unicode::bidi_class;

    /// Capitals stand for Hebrew letters and `^` for Arabic digits.
    fn shown(text: &str, base: Option<u8>) -> String {
        let text: Vec<char> = text.chars().collect();
        let classes: Vec<BidiClass> = text
            .iter()
            .map(|c| match c {
                'A'..='Z' => R,
                '^' => AN,
                '>' => RLE,
                '<' => LRE,
                '=' => PDF,
                '[' => RLI,
                ']' => PDI,
                c => bidi_class(*c),
            })
            .collect();
        let (levels, base) = levels(&classes, base);
        order(&classes, &levels, base)
            .into_iter()
            .map(|i| text[i])
            .collect()
    }

    #[test]
    fn mixed_text() {
        assert_eq!(shown("one two", Some(0)), "one two");
        assert_eq!(shown("ABC", Some(0)), "CBA");
        assert_eq!(shown("a ABC DEF b.", Some(0)), "a FED CBA b.");
        assert_eq!(shown("ABC 12.5 DEF!", Some(0)), "FED 12.5 CBA!");
        assert_eq!(shown("ABC 12.5 DEF!", None), "!FED 12.5 CBA");
        assert_eq!(shown("ab CD", None), "ab DC");
        assert_eq!(shown("CD ab ", None), " ab DC");
        assert_eq!(shown("A ^,^ $5 B", None), "B $5 ^,^ A");
    }

    #[test]
    fn control_characters() {
        assert_eq!(shown("a >b C= d", Some(0)), "a >=C b d");
        assert_eq!(shown("a [b C] D", Some(0)), "a [C b] D");
        assert_eq!(shown("A [b] C", Some(0)), "C ]b[ A");
        // Nothing is closed, or opened.
        assert_eq!(shown("a ]=]= B", Some(0)), "a ]=]= B");
        assert_eq!(shown("[[[>>", None), "[[[>>");
        // Much too deep.
        let deep = ">".repeat(300) + "ab" + &"=".repeat(300);
        assert!(shown(&deep, Some(0)).contains("ab"));
        assert_eq!(shown("", None), "");
    }
}
