use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::names::Called;
use super::{Font, Reading};

/// The fonts that can be used, and the rules for choosing between them.
#[derive(Debug, Default)]
pub(crate) struct FontSet {
    fonts: Vec<Arc<Font>>,
    /// The family to use when the wanted one is missing, in lowercase.
    default: String,
    /// The names that were asked for, in lowercase, and whether text in them
    /// is vertical.
    families: Vec<(String, bool)>,
    /// The numbers of those.
    numbers: HashMap<String, usize>,
    /// The order in which to try the fonts, for each kind that was wanted.
    orders: HashMap<Wanted, Arc<[usize]>>,
    /// How much of new files may still be looked at or stored, apart from
    /// what each brings with it.
    room: Room,
    reading: Arc<Reading>,
}

/// A number of bytes.
#[derive(Debug)]
struct Room(usize);

impl Default for Room {
    fn default() -> Self {
        Self(1 << 26)
    }
}

/// How much a file may take up, compared to its size. Files with many typefaces
/// that share everything else would be a lot larger in memory.
const GROWTH: usize = 16;

/// How many numbers of fonts are remembered for all kinds that were wanted.
const MAX_ORDERS: usize = 1 << 22;

/// About how many nanoseconds it takes to find out how well a font fits, and
/// whether it has a character.
const COMPARE: usize = 300;
const LOOK: usize = 30;

/// About how many nanoseconds it takes to read a point of an outline.
const POINT: usize = 100;

/// What a font should be like.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Wanted {
    /// A number from [`FontSet::family`].
    pub(crate) family: usize,
    pub(crate) weight: u16,
    pub(crate) italic: bool,
}

impl FontSet {
    /// Adds all typefaces of a font file, and says how many there were.
    pub(crate) fn add(&mut self, data: &[u8]) -> usize {
        let mut room = self.room.0.saturating_add(GROWTH * data.len());
        let fonts = Font::load(data, &mut room, &self.reading);
        // What was not needed is not for others.
        self.room.0 = self.room.0.min(room);
        let count = fonts.len();
        self.fonts.extend(fonts.into_iter().map(Arc::new));
        self.orders.clear();
        count
    }

    /// Starts with a new picture. Reading outlines may take about this many
    /// nanoseconds.
    pub(crate) fn start_picture(&mut self, limit: usize) {
        if self.reading.start(limit.div_ceil(POINT)) {
            self.reading.forget(&self.fonts);
        }
    }

    /// The names of all families, each of them once.
    pub(crate) fn names(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let names = self.fonts.iter().flat_map(|font| font.families());
        names.filter(|name| seen.insert(name.clone())).collect()
    }

    /// Returns whether it was another one before.
    pub(crate) fn set_default(&mut self, name: &str) -> bool {
        let name = name.to_lowercase();
        let is_new = name != self.default;
        if is_new {
            self.default = name;
            self.orders.clear();
        }
        is_new
    }

    pub(crate) fn get(&self, index: usize) -> &Arc<Font> {
        &self.fonts[index]
    }

    /// The number that stands for the name of a font family.
    pub(crate) fn family(&mut self, name: &str) -> usize {
        if let Some(number) = self.numbers.get(name) {
            return *number;
        }
        let number = self.families.len();
        let family = name.strip_prefix('@');
        let lowercase = family.unwrap_or(name).to_lowercase();
        self.families.push((lowercase, family.is_some()));
        self.numbers.insert(name.to_owned(), number);
        number
    }

    /// Whether text in a family is vertical. In scripts, its name starts with
    /// an at sign then.
    pub(crate) fn is_vertical(&self, family: usize) -> bool {
        self.families[family].1
    }

    /// The order in which to try the fonts: those of the family by how well
    /// they fit, then those that have a similar name, then the default
    /// family, and then all others.
    ///
    /// If none has a character, the first one is taken without it.
    ///
    /// `left` is about how many nanoseconds it may take, and gets lower. If
    /// that is not enough, there are no fonts.
    pub(crate) fn order(&mut self, wanted: Wanted, left: &mut usize) -> Arc<[usize]> {
        if !self.orders.contains_key(&wanted) {
            let rest = left.checked_sub(COMPARE * self.fonts.len());
            *left = rest.unwrap_or(0);
            if rest.is_none() {
                return Arc::default();
            }
            if (self.orders.len() + 1) * self.fonts.len() > MAX_ORDERS {
                self.orders.clear();
            }
        }
        let order = self.orders.entry(wanted).or_insert_with(|| {
            let (name, _) = &self.families[wanted.family];
            let mut order: Vec<usize> = (0..self.fonts.len()).collect();
            order.sort_by_cached_key(|i| {
                let font = &self.fonts[*i];
                let difference = font.difference(wanted);
                let rank = |name: &str| match font.names.meaning(name, font.is_postscript()) {
                    Called::Family => Some((0, difference)),
                    // Whoever names one font wants no other.
                    Called::Exactly => Some((0, 0)),
                    Called::Loosely => Some((1, difference)),
                    Called::No => None,
                };
                let other = || rank(&self.default).map(|(step, by)| (step + 2, by));
                rank(name).or_else(other).unwrap_or((4, difference))
            });
            order.into()
        });
        Arc::clone(order)
    }

    /// The first font that has a character, or simply the first one. `left` is
    /// about how many nanoseconds it may take, and gets lower.
    pub(crate) fn find(&self, order: &[usize], c: char, left: &mut usize) -> Option<usize> {
        let most = left.div_ceil(LOOK);
        let mut tried = order.iter().copied().take(most).enumerate();
        let found = tried.find(|(_, i)| self.fonts[*i].glyph(c).is_some());
        let count = found.map_or(order.len(), |(place, _)| place);
        *left = left.saturating_sub(LOOK * count);
        found.map(|(_, i)| i).or(order.first().copied())
    }
}

impl Font {
    /// How badly it fits, in the units of the original renderer.
    fn difference(&self, wanted: Wanted) -> u16 {
        let slant = match (self.is_italic, wanted.italic) {
            (false, true) => 1,
            (true, false) => 4,
            _ => 0,
        };
        // Making a font bolder does not help as much as a bold font.
        let bolder = if self.bolder(wanted.weight) > 0.0 {
            120
        } else {
            0
        };
        let weight = self.weight.saturating_add(bolder);
        let difference = 73 * u32::from(weight.abs_diff(wanted.weight)) / 256;
        slant + difference as u16
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::sample::{Sample, names, words};

    /// Adds a font that has some characters. Its number is what comes back.
    fn add(set: &mut FontSet, chars: &str, family: &str, weight: i32, is_italic: bool) -> usize {
        let mut os2 = vec![0; 78];
        os2[4..6].copy_from_slice(&words(&[weight]));
        let style = i32::from(is_italic) | i32::from(weight >= 700) << 5;
        os2[62..64].copy_from_slice(&words(&[style]));
        os2[74..78].copy_from_slice(&words(&[800, 200]));
        let full = format!("{family} {weight}");
        let font = Sample::new(chars)
            .with(b"OS/2", os2)
            .with(b"name", names(&[(3, 1, family), (3, 4, &full)]));
        assert_eq!(set.add(&font.data()), 1);
        set.fonts.len() - 1
    }

    fn first(set: &mut FontSet, name: &str, weight: u16, italic: bool) -> usize {
        let family = set.family(name);
        let wanted = Wanted {
            family,
            weight,
            italic,
        };
        set.order(wanted, &mut { usize::MAX })[0]
    }

    #[test]
    fn the_font_that_fits_best() {
        let mut set = FontSet::default();
        let light = add(&mut set, "a", "Moonforge", 300, false);
        let normal = add(&mut set, "a", "Moonforge", 400, false);
        let italic = add(&mut set, "a", "Moonforge", 400, true);
        let bold = add(&mut set, "a", "Moonforge", 700, false);
        let other = add(&mut set, "a", "Calypso", 400, false);
        assert_eq!(first(&mut set, "Moonforge", 400, false), normal);
        assert_eq!(first(&mut set, "MOONFORGE", 400, true), italic);
        assert_eq!(first(&mut set, "Moonforge", 700, false), bold);
        assert_eq!(first(&mut set, "Moonforge", 100, false), light);
        assert_eq!(first(&mut set, "Calypso", 700, true), other);
        // The name of a single font leaves no choice.
        assert_eq!(first(&mut set, "Moonforge 300", 900, true), light);
        // The weight matters more than the slope.
        assert_eq!(first(&mut set, "Moonforge", 700, true), bold);
        assert_eq!(set.names(), ["Moonforge", "Calypso"]);
    }

    #[test]
    fn other_fonts_help_out() {
        let mut set = FontSet::default();
        let first_one = add(&mut set, "ab", "Moonforge", 400, false);
        let second = add(&mut set, "ac", "Calypso", 400, false);
        assert_eq!(first(&mut set, "Whiplash", 400, false), first_one);
        set.set_default("calypso");
        assert_eq!(first(&mut set, "Whiplash", 400, false), second);
        // Characters come from the first font that has them.
        let wanted = Wanted {
            family: set.family("Whiplash"),
            weight: 400,
            italic: false,
        };
        let mut left = usize::MAX;
        let order = set.order(wanted, &mut left);
        let found = ['a', 'b', 'c', 'd'].map(|c| set.find(&order, c, &mut left));
        assert_eq!(found, [second, first_one, second, second].map(Some));
        assert_eq!(set.find(&[], 'a', &mut left), None);
    }

    #[test]
    fn vertical_text_has_a_sign() {
        let mut set = FontSet::default();
        let font = add(&mut set, "a", "Moonforge", 400, false);
        let [normal, vertical] = ["Moonforge", "@Moonforge"].map(|name| set.family(name));
        assert!(!set.is_vertical(normal) && set.is_vertical(vertical));
        assert_eq!(first(&mut set, "@Moonforge", 400, false), font);
    }
}
