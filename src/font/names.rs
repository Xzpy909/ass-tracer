//! What fonts are called.

use super::reader::{slice, u16_at};

/// Limits for broken or hostile fonts. Windows only uses names of up to 63
/// characters.
const MAX_RECORDS: u16 = 4096;
const MAX_LENGTH: usize = 256;
/// How many names are read, and how many different ones of a kind are kept.
const MAX_READ: usize = 300;
const MAX_KEPT: usize = 100;

/// The names of a font in lowercase.
#[derive(Clone, Debug, Default)]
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
        for (platform, id, name) in all(table, |id| matches!(id, 1 | 4 | 6 | 16)) {
            let list = match (platform, id) {
                (3, 1) => &mut names.families,
                (3, 4) => &mut names.full,
                (_, 6) => &mut names.postscript,
                (_, 1 | 16) => &mut names.other_families,
                _ => &mut names.others,
            };
            add(list, &name);
        }
        if names.families.is_empty() {
            names.families = std::mem::take(&mut names.other_families);
        }
        names
    }

    /// About how many bytes it takes to read them from a table and to store
    /// them.
    pub(super) fn size(&self, table: &[u8]) -> usize {
        let count = usize::from(u16_at(table, 2).unwrap_or(0)).min(MAX_READ);
        let lists = [
            &self.families,
            &self.full,
            &self.postscript,
            &self.other_families,
            &self.others,
        ];
        let names = lists.into_iter().flatten();
        16 * count + names.map(|name| 32 + name.len()).sum::<usize>()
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
        let mut styles = Vec::new();
        let new = all(table, |id| [style, postscript].contains(&Some(id)));
        for (_, id, name) in new.take(MAX_KEPT) {
            if Some(id) == style {
                add(&mut styles, &name);
            } else {
                add(&mut self.postscript, &name);
            }
        }
        let full = self.families.iter().flat_map(|family| {
            let full = move |style| format!("{family} {style}");
            styles.iter().map(full)
        });
        for name in full.take(MAX_KEPT) {
            add(&mut self.full, &name);
        }
    }

    /// The names of the family as the font writes them.
    pub(super) fn families(&self, table: &[u8]) -> Vec<String> {
        let names = all(table, |id| matches!(id, 1 | 16)).map(|(.., name)| name);
        names
            .filter(|name| self.families.contains(&name.to_lowercase()))
            .collect()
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

/// Adds a name to a list in lowercase if it is not there yet.
fn add(names: &mut Vec<String>, name: &str) {
    let name = name.to_lowercase();
    if names.len() < MAX_KEPT && !names.contains(&name) {
        names.push(name);
    }
}

/// Goes through the names of the wanted kinds in a table: the platform, the
/// number of the kind, and the name.
fn all(table: &[u8], is_wanted: impl Fn(u16) -> bool) -> impl Iterator<Item = (u16, u16, String)> {
    let count = u16_at(table, 2).unwrap_or(0).min(MAX_RECORDS);
    let storage = usize::from(u16_at(table, 4).unwrap_or(0));
    let records = (0..usize::from(count)).map_while(move |i| slice(table, 6 + 12 * i, 12));
    let records = records.map(|record| [0, 6, 8, 10].map(|i| u16_at(record, i).unwrap_or(0)));
    let wanted = records.filter(move |[_, id, ..]| is_wanted(*id));
    wanted
        .take(MAX_READ)
        .filter_map(move |[platform, id, length, offset]| {
            let length = usize::from(length).min(MAX_LENGTH);
            let bytes = slice(table, storage + usize::from(offset), length)?;
            Some((platform, id, decode(bytes, platform)?))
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
        let table = names(&[(1, 1, "Calypso"), (1, 1, "Calypsö")]);
        let names = Names::read(&table);
        assert_eq!(names.families, ["calypso"]);
        assert_eq!(names.families(&table), ["Calypso"]);
        assert_eq!(names.meaning("calypso", false), Called::Family);
    }

    #[test]
    fn families_as_the_font_writes_them() {
        let table = names(&[
            (3, 1, "Moonforge Semi"),
            (3, 1, "Mondschmiede Ä"),
            (3, 4, "Moonforge Semi Bold"),
            (3, 16, "Moonforge"),
            (1, 1, "Moonforge Mac"),
        ]);
        // Only those that scripts should use.
        let families = Names::read(&table).families(&table);
        assert_eq!(families, ["Moonforge Semi", "Mondschmiede Ä"]);
    }

    #[test]
    fn too_many_names() {
        let many: Vec<String> = (0..2000).map(|i| format!("Moonforge {i}")).collect();
        let many: Vec<_> = many.iter().map(|name| (3, 1, name.as_str())).collect();
        let table = names(&many);
        let mut names = Names::read(&table);
        assert_eq!(names.families.len(), MAX_KEPT);
        // Each of these styles could belong to each of the families.
        names.add_form(&table, Some(1), None, false);
        assert_eq!(names.full.len(), MAX_KEPT);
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
