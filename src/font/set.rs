use std::collections::HashMap;
use std::sync::Arc;

use super::Font;
use super::names::Called;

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
}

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
        let fonts = Font::load(data);
        let count = fonts.len();
        self.fonts.extend(fonts.into_iter().map(Arc::new));
        self.orders.clear();
        count
    }

    pub(crate) fn set_default(&mut self, name: &str) {
        self.default = name.to_lowercase();
        self.orders.clear();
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
    pub(crate) fn order(&mut self, wanted: Wanted) -> Arc<[usize]> {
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

    /// The first font that has a character, or simply the first one.
    pub(crate) fn find(&self, order: &[usize], c: char) -> Option<usize> {
        let mut order = order.iter().copied();
        let first = order.clone().next();
        order.find(|i| self.fonts[*i].glyph(c).is_some()).or(first)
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
