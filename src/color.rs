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

/// How a video stores its colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColorSpace {
    /// How brightness and colour are calculated from red, green and blue.
    pub matrix: ColorMatrix,
    /// Whether all numbers from 0 to 255 are in use. Most videos only have
    /// brightness from 16 to 235.
    pub full_range: bool,
}

/// The standards for calculating brightness from red, green and blue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorMatrix {
    /// ITU-R BT.601, for videos of a low resolution.
    Bt601,
    /// ITU-R BT.709, for videos of a high resolution.
    Bt709,
    /// SMPTE 240M, an early standard for a high resolution.
    Smpte240m,
    /// The one of the FCC for analogue television.
    Fcc,
    /// ITU-R BT.2020, for videos of an even higher resolution.
    Bt2020,
}

/// Brings colours from one colour space to another without looking at what
/// that does to them.
///
/// The first renderer for subtitles painted right into the video, but always
/// calculated as if that were in BT.601. So colours came out a little
/// different in others, and scripts were made to look right with that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Conversion {
    script: ColorSpace,
    video: ColorSpace,
}

impl Conversion {
    /// Nothing if there is nothing to change.
    pub(crate) fn new(script: Option<ColorSpace>, video: Option<ColorSpace>) -> Option<Self> {
        let (script, video) = script.zip(video)?;
        (script != video).then_some(Self { script, video })
    }

    pub(crate) fn apply(&self, color: Rgb) -> Rgb {
        let stored = self.script.store([color.r, color.g, color.b]);
        let [r, g, b] = self.video.show(stored);
        Rgb { r, g, b }
    }
}

impl ColorSpace {
    /// Reads the value of the header `YCbCr Matrix`.
    pub(crate) fn parse(s: &str) -> Option<Self> {
        let (range, matrix) = s.split_once('.')?;
        let full_range = match range.to_ascii_lowercase().as_str() {
            "tv" => false,
            "pc" => true,
            _ => return None,
        };
        let matrix = match matrix.to_ascii_lowercase().as_str() {
            "601" => ColorMatrix::Bt601,
            "709" => ColorMatrix::Bt709,
            "240m" => ColorMatrix::Smpte240m,
            "fcc" => ColorMatrix::Fcc,
            "2020" => ColorMatrix::Bt2020,
            _ => return None,
        };
        Some(Self { matrix, full_range })
    }

    /// How much red and blue count for the brightness.
    fn weights(self) -> (f64, f64) {
        match self.matrix {
            ColorMatrix::Bt601 => (0.299, 0.114),
            ColorMatrix::Bt709 => (0.2126, 0.0722),
            ColorMatrix::Smpte240m => (0.212, 0.087),
            ColorMatrix::Fcc => (0.3, 0.11),
            ColorMatrix::Bt2020 => (0.2627, 0.0593),
        }
    }

    /// The lowest brightness, and the size of the range for brightness and for
    /// colour.
    fn range(self) -> (f64, f64, f64) {
        if self.full_range {
            (0.0, 255.0, 255.0)
        } else {
            (16.0, 219.0, 224.0)
        }
    }

    /// The numbers that a video has for red, green and blue.
    fn store(self, color: [u8; 3]) -> [u8; 3] {
        let ((red, blue), (low, range, range_c)) = (self.weights(), self.range());
        let [r, g, b] = color.map(|v| f64::from(v) / 255.0);
        let y = red * r + (1.0 - red - blue) * g + blue * b;
        let cb = (b - y) / (2.0 - 2.0 * blue);
        let cr = (r - y) / (2.0 - 2.0 * red);
        [low + y * range, 128.0 + cb * range_c, 128.0 + cr * range_c].map(|v| v.round() as u8)
    }

    /// The opposite.
    fn show(self, [y, cb, cr]: [u8; 3]) -> [u8; 3] {
        let ((red, blue), (low, range, range_c)) = (self.weights(), self.range());
        let y = (f64::from(y) - low) / range;
        let [cb, cr] = [cb, cr].map(|v| (f64::from(v) - 128.0) / range_c);
        let r = y + cr * (2.0 - 2.0 * red);
        let b = y + cb * (2.0 - 2.0 * blue);
        let g = (y - red * r - blue * b) / (1.0 - red - blue);
        [r, g, b].map(|v| (v * 255.0).round() as u8)
    }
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
    fn color_spaces() {
        let space = |s: &str| ColorSpace::parse(s);
        assert_eq!(space("None"), None);
        assert_eq!(space("TV.602"), None);
        assert_eq!(
            space("pc.240M"),
            Some(ColorSpace {
                matrix: ColorMatrix::Smpte240m,
                full_range: true,
            })
        );
        let convert = |from: &str, to: &str, color: [u8; 3]| {
            let conversion = Conversion::new(space(from), space(to)).unwrap();
            let [r, g, b] = color;
            let Rgb { r, g, b } = conversion.apply(Rgb { r, g, b });
            [r, g, b]
        };
        assert_eq!(space("TV.601").unwrap().store([255, 0, 0]), [81, 90, 240]);
        assert_eq!(space("TV.709").unwrap().store([0, 255, 0]), [173, 42, 26]);
        // Red becomes darker and gets some orange, greys stay.
        assert_eq!(convert("TV.601", "TV.709", [255, 0, 0]), [255, 24, 0]);
        assert_eq!(convert("TV.601", "TV.709", [128; 3]), [128; 3]);
        assert_eq!(convert("TV.601", "PC.601", [255; 3]), [235; 3]);
        assert_eq!(Conversion::new(None, space("TV.709")), None);
        assert_eq!(Conversion::new(space("TV.601"), None), None);
        assert_eq!(Conversion::new(space("TV.709"), space("tv.709")), None);
        for matrix in ["601", "709", "240m", "fcc", "2020"] {
            for range in ["tv", "pc"] {
                let space = space(&format!("{range}.{matrix}")).unwrap();
                for color in [[0; 3], [255; 3], [200, 100, 50], [3, 250, 120]] {
                    let back = space.show(space.store(color));
                    let is_close = |(a, b): (&u8, &u8)| a.abs_diff(*b) <= 2;
                    assert!(back.iter().zip(&color).all(is_close), "{color:?}: {back:?}");
                }
            }
        }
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
