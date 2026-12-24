use crate::number::wrapping_u32;

/// A colour without transparency, as used by the `\c` family of tags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
}

/// A colour with transparency, as used by styles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color {
    /// Red, green and blue.
    pub rgb: Rgb,
    /// Transparency the way ASS counts it: 0 is opaque, 255 is invisible.
    pub alpha: u8,
}

impl Rgb {
    pub(crate) fn from_bgr(value: u32) -> Self {
        let [r, g, b, _] = value.to_le_bytes();
        Self { r, g, b }
    }

    /// Reads the value of a colour tag, which is always hexadecimal.
    pub(crate) fn parse_tag(s: &str) -> Self {
        Self::from_bgr(tag_hex(s))
    }
}

impl Color {
    /// Reads a colour from a style: hexadecimal after `&H` or `0x`, else decimal.
    pub(crate) fn parse_style(s: &str) -> Self {
        let s = s.trim_start();
        let prefix = s.get(..2).unwrap_or("");
        let value = if prefix.eq_ignore_ascii_case("&H") || prefix.eq_ignore_ascii_case("0x") {
            wrapping_u32(&s[2..], 16)
        } else if let Some(s) = s.strip_prefix('-') {
            wrapping_u32(s, 10).wrapping_neg()
        } else {
            wrapping_u32(s, 10)
        };
        Self {
            rgb: Rgb::from_bgr(value),
            alpha: value.to_le_bytes()[3],
        }
    }
}

/// Reads the value of an alpha tag.
pub(crate) fn parse_tag_alpha(s: &str) -> u8 {
    tag_hex(s).to_le_bytes()[0]
}

fn tag_hex(s: &str) -> u32 {
    wrapping_u32(s.trim_start_matches(['&', 'H', 'h', ' ']), 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_colors() {
        let expected = Color {
            rgb: Rgb { r: 3, g: 2, b: 1 },
            alpha: 0x80,
        };
        assert_eq!(Color::parse_style("&H80010203"), expected);
        assert_eq!(Color::parse_style(" &h80010203&"), expected);
        assert_eq!(Color::parse_style("0x80010203"), expected);
        assert_eq!(Color::parse_style("2147549699"), expected);
        assert_eq!(Color::parse_style("-2147417597"), expected);
        assert_eq!(Color::parse_style("é"), Color::default());
    }

    #[test]
    fn tag_colors() {
        let expected = Rgb { r: 3, g: 2, b: 1 };
        for s in ["&H010203&", "&H010203", "H010203&", "10203", "&&H10203&"] {
            assert_eq!(Rgb::parse_tag(s), expected, "{s}");
        }
        assert_eq!(parse_tag_alpha("&HFF&"), 255);
        assert_eq!(parse_tag_alpha("80"), 128);
    }
}
