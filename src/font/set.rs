use super::Font;

/// The fonts that can be used, and the rules for choosing between them.
#[derive(Debug, Default)]
pub(crate) struct FontSet {
    fonts: Vec<Font>,
    /// The family to use when the wanted one is missing, in lowercase.
    default: String,
}

impl FontSet {
    /// Adds all typefaces of a font file, and says how many there were.
    pub(crate) fn add(&mut self, data: &[u8]) -> usize {
        let fonts = Font::load(data);
        let count = fonts.len();
        self.fonts.extend(fonts);
        count
    }

    pub(crate) fn set_default(&mut self, name: &str) {
        self.default = name.to_lowercase();
    }

    pub(crate) fn get(&self, index: usize) -> &Font {
        &self.fonts[index]
    }

    /// Finds the font for a character. A smaller difference in weight and
    /// slant is better. Without any font by that name, the default family is
    /// next, and then all of them compete.
    ///
    /// If none has the character, the best one without it is taken.
    pub(crate) fn find(&self, name: &str, weight: u16, italic: bool, c: char) -> Option<usize> {
        let name = name.strip_prefix('@').unwrap_or(name).to_lowercase();
        let family = |font: &Font| font.families.contains(&name);
        let full_name = |font: &Font| font.full_names.contains(&name);
        let default = |font: &Font| font.families.contains(&self.default);
        let any = |_: &Font| true;
        let best = |allowed: &dyn Fn(&Font) -> bool, needs_glyph: bool| {
            let candidates = self
                .fonts
                .iter()
                .enumerate()
                .filter(|(_, font)| allowed(font) && (!needs_glyph || font.glyph(c).is_some()));
            candidates
                .min_by_key(|(_, font)| {
                    font.weight.abs_diff(weight) + 100 * u16::from(font.italic != italic)
                })
                .map(|(i, _)| i)
        };
        best(&family, true)
            .or_else(|| best(&full_name, true))
            .or_else(|| best(&default, true))
            .or_else(|| best(&any, true))
            .or_else(|| best(&family, false))
            .or_else(|| best(&full_name, false))
            .or_else(|| best(&default, false))
            .or_else(|| best(&any, false))
    }
}
