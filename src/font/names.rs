//! What fonts are called.

use super::reader::{slice, u16_at};

/// Limits for broken or hostile fonts.
const MAX_NAMES: u16 = 4096;
const MAX_LENGTH: usize = 1024;

/// The names of a font in lowercase.
#[derive(Debug, Default)]
pub(super) struct Names {
    /// The family, and the font itself, as Windows knows them.
    families: Vec<String>,
    full: Vec<String>,
    postscript: Vec<String>,
    /// Names that Windows does not look at.
    other_families: Vec<String>,
    others: Vec<String>,
}

/// What a name means to a font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Called {
    /// Its family.
    Family,
    /// The font itself.
    Exactly,
    /// It is a name of the font or its family that is not meant for this.
    Loosely,
    No,
}

impl Names {
    pub(super) fn read(table: &[u8]) -> Self {
        let mut names = Self::default();
        for (platform, id, name) in all(table) {
            let list = match (platform, id) {
                (3, 1) => &mut names.families,
                (3, 4) => &mut names.full,
                (_, 6) => &mut names.postscript,
                (_, 1 | 16) => &mut names.other_families,
                (_, 4) => &mut names.others,
                _ => continue,
            };
            add(list, name());
        }
        if names.families.is_empty() {
            names.families = std::mem::take(&mut names.other_families);
        }
        names
    }

    /// Changes the names to those of a form of a variable font. They come from
    /// the numbers of the names for its style and for PostScript.
    pub(super) fn add_form(
        &mut self,
        table: &[u8],
        style: Option<u16>,
        postscript: Option<u16>,
        is_usual: bool,
    ) {
        self.families.append(&mut self.other_families);
        if !is_usual {
            self.full.clear();
            self.postscript.clear();
            self.others.clear();
        }
        for (_, id, name) in all(table) {
            if Some(id) == style {
                let Some(style) = name() else {
                    continue;
                };
                for family in &self.families {
                    add(&mut self.full, Some(format!("{family} {style}")));
                }
            } else if Some(id) == postscript {
                add(&mut self.postscript, name());
            }
        }
    }

    /// What a name in lowercase means to this font. Those with PostScript
    /// outlines have another name that tells them apart.
    pub(super) fn meaning(&self, name: &str, is_postscript: bool) -> Called {
        let is_in = |names: &[String]| names.iter().any(|other| other == name);
        let [right, wrong] = if is_postscript {
            [&self.postscript, &self.full]
        } else {
            [&self.full, &self.postscript]
        };
        if is_in(&self.families) {
            Called::Family
        } else if is_in(right) {
            Called::Exactly
        } else if is_in(wrong) || is_in(&self.others) || is_in(&self.other_families) {
            Called::Loosely
        } else {
            Called::No
        }
    }
}

/// Adds a name to a list if it is not there yet.
fn add(names: &mut Vec<String>, name: Option<String>) {
    if let Some(name) = name
        && !names.contains(&name)
    {
        names.push(name);
    }
}

/// Goes through all names in a table: the platform, what kind of name it is,
/// and a function that reads it.
fn all(table: &[u8]) -> impl Iterator<Item = (u16, u16, impl Fn() -> Option<String>)> {
    let count = u16_at(table, 2).unwrap_or(0).min(MAX_NAMES);
    let storage = usize::from(u16_at(table, 4).unwrap_or(0));
    (0..usize::from(count)).map_while(move |i| {
        let record = slice(table, 6 + 12 * i, 12)?;
        let field = |i: usize| u16_at(record, 2 * i).unwrap_or(0);
        let platform = field(0);
        let length = usize::from(field(4)).min(MAX_LENGTH);
        let start = storage + usize::from(field(5));
        let name = move || Some(decode(slice(table, start, length)?, platform)?.to_lowercase());
        Some((platform, field(3), name))
    })
}

fn decode(bytes: &[u8], platform: u16) -> Option<String> {
    if platform == 1 {
        // Old Macintosh text, of which only ASCII is certain.
        let text = String::from_utf8(bytes.to_vec()).ok();
        return text.filter(|text| text.is_ascii());
    }
    let units = bytes.as_chunks::<2>().0.iter();
    let units = units.map(|unit| u16::from_be_bytes(*unit));
    char::decode_utf16(units).collect::<Result<_, _>>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::sample::names;

    #[test]
    fn what_names_mean() {
        let table = names(&[
            (3, 1, "Moonforge Semi"),
            (3, 4, "Moonforge Semi Bold"),
            (3, 6, "Moonforge-SemiBold"),
            (3, 16, "Moonforge"),
            (1, 4, "Moonforge Mac"),
        ]);
        let names = Names::read(&table);
        let meaning = |name: &str| {
            let name = name.to_lowercase();
            [false, true].map(|is_postscript| names.meaning(&name, is_postscript))
        };
        assert_eq!(meaning("moonforge semi"), [Called::Family; 2]);
        // It depends on the outlines which name is the right one.
        let (right, wrong) = (Called::Exactly, Called::Loosely);
        assert_eq!(meaning("Moonforge Semi Bold"), [right, wrong]);
        assert_eq!(meaning("Moonforge-SemiBold"), [wrong, right]);
        assert_eq!(meaning("Moonforge"), [wrong; 2]);
        assert_eq!(meaning("Moonforge Mac"), [wrong; 2]);
        assert_eq!(meaning("Calypso"), [Called::No; 2]);
    }

    #[test]
    fn without_names_for_windows() {
        let names = Names::read(&names(&[(1, 1, "Calypso"), (1, 1, "Calypsö")]));
        assert_eq!(names.families, ["calypso"]);
        assert_eq!(names.meaning("calypso", false), Called::Family);
    }

    #[test]
    fn forms_have_their_own_names() {
        let table = names(&[
            (3, 1, "Moonforge"),
            (3, 4, "Moonforge Regular"),
            (3, 256, "Heavy"),
            (3, 257, "Moonforge-Heavy"),
        ]);
        let mut usual = Names::read(&table);
        usual.add_form(&table, None, None, true);
        assert_eq!(usual.full, ["moonforge regular"]);
        let mut heavy = Names::read(&table);
        heavy.add_form(&table, Some(256), Some(257), false);
        assert_eq!(heavy.families, ["moonforge"]);
        assert_eq!(heavy.full, ["moonforge heavy"]);
        assert_eq!(heavy.postscript, ["moonforge-heavy"]);
    }
}
