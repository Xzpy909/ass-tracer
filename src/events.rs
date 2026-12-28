//! The events of a script, and how to find those of a moment.

use std::fmt;
use std::ops::{Deref, DerefMut};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::script::Event;

/// For this many events there is a note about when the last of them ends.
const GROUP: usize = 64;

/// The events of a script, in file order.
///
/// They can be used and changed like a `Vec`. In addition, [`Events::at`]
/// finds those of a moment without looking at all of them.
#[derive(Clone, Default)]
pub struct Events {
    list: Vec<Event>,
    /// Lists with the same number have the same events. Zero is for an empty
    /// one.
    version: u64,
    index: OnceLock<Index>,
}

/// Events by the time at which they start. Those that are never shown are left
/// out.
#[derive(Clone, Debug, Default)]
struct Index {
    spans: Vec<Span>,
    /// When the last event of each group ends.
    ends: Vec<i64>,
}

#[derive(Clone, Copy, Debug)]
struct Span {
    start: i64,
    end: i64,
    /// The place in the list.
    event: usize,
}

impl Events {
    /// The events that are visible at a time in milliseconds, in file order.
    pub fn at(&self, time: i64) -> impl Iterator<Item = &Event> {
        self.numbers_at(time).into_iter().map(|i| &self.list[i])
    }

    /// Adds an event at the end.
    pub fn push(&mut self, event: Event) {
        // This is worth more than a change of the list, because players get
        // events one after another while they play.
        self.version = next_version();
        let follows = self
            .index
            .get_mut()
            .is_none_or(|index| index.push(self.list.len(), &event));
        if !follows {
            self.index = OnceLock::new();
        }
        self.list.push(event);
    }

    /// The places in the list of the events that are visible at a time.
    pub(crate) fn numbers_at(&self, time: i64) -> Vec<usize> {
        let index = self.index.get_or_init(|| Index::new(&self.list));
        let mut found = index.at(time);
        found.sort_unstable();
        found
    }

    /// Lists with the same number have the same events.
    pub(crate) fn version(&self) -> u64 {
        self.version
    }
}

fn next_version() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

impl Span {
    /// Nothing for those that are never shown.
    fn new(number: usize, event: &Event) -> Option<Self> {
        let is_shown = !event.comment && event.start < event.end;
        is_shown.then_some(Self {
            start: event.start,
            end: event.end,
            event: number,
        })
    }
}

impl Index {
    fn new(list: &[Event]) -> Self {
        let spans = list.iter().enumerate();
        let mut spans: Vec<Span> = spans.filter_map(|(i, event)| Span::new(i, event)).collect();
        spans.sort_by_key(|span| span.start);
        let ends = spans.chunks(GROUP).filter_map(|group| {
            let ends = group.iter().map(|span| span.end);
            ends.max()
        });
        Self {
            ends: ends.collect(),
            spans,
        }
    }

    /// Adds an event if it does not start before the others.
    fn push(&mut self, number: usize, event: &Event) -> bool {
        let Some(span) = Span::new(number, event) else {
            return true;
        };
        if self
            .spans
            .last()
            .is_some_and(|last| last.start > span.start)
        {
            return false;
        }
        match self.ends.last_mut() {
            Some(end) if !self.spans.len().is_multiple_of(GROUP) => *end = span.end.max(*end),
            _ => self.ends.push(span.end),
        }
        self.spans.push(span);
        true
    }

    fn at(&self, time: i64) -> Vec<usize> {
        let count = self.spans.partition_point(|span| span.start <= time);
        let groups = self.spans[..count].chunks(GROUP).zip(&self.ends);
        groups
            .filter(|(_, end)| **end > time)
            .flat_map(|(spans, _)| spans.iter().filter(|span| span.end > time))
            .map(|span| span.event)
            .collect()
    }
}

impl Deref for Events {
    type Target = Vec<Event>;

    fn deref(&self) -> &Self::Target {
        &self.list
    }
}

impl DerefMut for Events {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.version = next_version();
        self.index = OnceLock::new();
        &mut self.list
    }
}

impl From<Vec<Event>> for Events {
    fn from(list: Vec<Event>) -> Self {
        Self {
            list,
            version: next_version(),
            index: OnceLock::new(),
        }
    }
}

impl From<Events> for Vec<Event> {
    fn from(events: Events) -> Self {
        events.list
    }
}

impl FromIterator<Event> for Events {
    fn from_iter<I: IntoIterator<Item = Event>>(events: I) -> Self {
        Vec::from_iter(events).into()
    }
}

impl IntoIterator for Events {
    type Item = Event;
    type IntoIter = std::vec::IntoIter<Event>;

    fn into_iter(self) -> Self::IntoIter {
        self.list.into_iter()
    }
}

impl<'a> IntoIterator for &'a Events {
    type Item = &'a Event;
    type IntoIter = std::slice::Iter<'a, Event>;

    fn into_iter(self) -> Self::IntoIter {
        self.list.iter()
    }
}

impl<'a> IntoIterator for &'a mut Events {
    type Item = &'a mut Event;
    type IntoIter = std::slice::IterMut<'a, Event>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl PartialEq for Events {
    fn eq(&self, other: &Self) -> bool {
        self.version == other.version || self.list == other.list
    }
}

impl Eq for Events {}

impl fmt::Debug for Events {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.list.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(start: i64, end: i64) -> Event {
        Event {
            start,
            end,
            ..Event::default()
        }
    }

    /// Looks at all events one by one.
    fn slowly(events: &Events, time: i64) -> Vec<usize> {
        let is_visible = |event: &Event| !event.comment && event.start <= time && time < event.end;
        let events = events.iter().enumerate();
        let visible = events.filter(|(_, event)| is_visible(event));
        visible.map(|(i, _)| i).collect()
    }

    #[test]
    fn events_of_a_moment() {
        let mut random = 7u64;
        let mut number = |limit: u64| {
            random = random.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
            ((random >> 33) % limit) as i64
        };
        let mut events = Events::default();
        assert_eq!(events.at(0).count(), 0);
        for i in 0..1000 {
            // Some follow each other, some do not, and some are never shown.
            let start = if i % 100 < 90 { i * 10 } else { number(10_000) };
            let mut event = event(start, start + number(300) - 20);
            event.comment = number(10) == 0;
            events.push(event);
            if i % 50 == 0 {
                let time = i * 10;
                assert_eq!(events.numbers_at(time), slowly(&events, time));
            }
        }
        events[10].end = 9000;
        for time in (-10..10_500).step_by(35) {
            assert_eq!(events.numbers_at(time), slowly(&events, time), "{time}");
        }
        let first = events.at(105).next();
        assert_eq!(first, slowly(&events, 105).first().map(|i| &events[*i]));
    }

    #[test]
    fn versions() {
        let mut events = Events::from(vec![event(0, 10)]);
        let copy = events.clone();
        assert_eq!(copy.version(), events.version());
        assert_eq!(copy, events);
        events.push(event(5, 20));
        assert_ne!(copy.version(), events.version());
        assert_ne!(copy, events);
        let version = events.version();
        events[1].start = 6;
        assert_ne!(events.version(), version);
        // The same list can have another number.
        assert_eq!(events, vec![event(0, 10), event(6, 20)].into());
        assert_eq!(events.at(6).count(), 2);
        assert_eq!(events.at(5).count(), 1);
        for event in &mut events {
            event.end = 7;
        }
        assert_eq!(events.at(7).count(), 0);
        assert_eq!(Events::default().version(), Events::default().version());
    }
}
