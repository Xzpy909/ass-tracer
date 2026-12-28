//! What viewers want instead of what a script says.

use crate::color::Color;
use crate::script::{BorderStyle, Style};

/// What viewers want instead of what the styles of a script say.
///
/// This is only for ordinary subtitles. Those that the script puts into an
/// exact place, such as translations of signs, do not change. Tags in the text
/// still count.
///
/// Font sizes, outlines, shadows and spacing are the same in all scripts: they
/// are for a screen that is 288 units high.
///
/// [`StyleOverrides::default`] changes nothing, so begin with that:
///
/// ```
/// use ass_tracer::{Renderer, StyleOverrides};
///
/// let mut overrides = StyleOverrides::default();
/// overrides.size = 1.5;
/// overrides.font_name = Some("Moonforge Sans".to_owned());
///
/// let mut renderer = Renderer::new(1920, 1080);
/// renderer.set_overrides(overrides);
/// ```
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct StyleOverrides {
    /// By how much everything is larger, 1.0 is the normal size.
    pub size: f64,
    /// By how much text at the bottom is higher up, from 0.0 to 1.0, which is
    /// at the top. While the controls of a player are visible, their height
    /// divided by that of the picture keeps text above them.
    pub raised: f64,
    /// The font family.
    pub font_name: Option<String>,
    /// The font size.
    pub font_size: Option<f64>,
    /// The colour of the letters.
    pub primary: Option<Color>,
    /// The colour of the letters before their karaoke syllable is reached.
    pub secondary: Option<Color>,
    /// The colour of the outline.
    pub outline_color: Option<Color>,
    /// The colour of the shadow.
    pub shadow_color: Option<Color>,
    /// The font weight, 400 is normal and 700 is bold.
    pub weight: Option<u16>,
    /// Whether the text is italic.
    pub italic: Option<bool>,
    /// Whether the text is underlined.
    pub underline: Option<bool>,
    /// Whether the text is struck out.
    pub strike_out: Option<bool>,
    /// Horizontal stretch, 1.0 is the normal size.
    pub scale_x: Option<f64>,
    /// Vertical stretch, 1.0 is the normal size.
    pub scale_y: Option<f64>,
    /// Extra space between letters.
    pub spacing: Option<f64>,
    /// What is drawn around the text.
    pub border_style: Option<BorderStyle>,
    /// The width of the outline.
    pub outline: Option<f64>,
    /// The distance of the shadow.
    pub shadow: Option<f64>,
    /// The position on the screen, 1 to 9 as on a numeric keypad.
    pub alignment: Option<u8>,
    /// The distance from the left edge, in units of the script.
    pub margin_l: Option<i32>,
    /// The distance from the right edge.
    pub margin_r: Option<i32>,
    /// The distance from the top or bottom edge.
    pub margin_v: Option<i32>,
}

impl Default for StyleOverrides {
    /// Changes nothing.
    fn default() -> Self {
        Self {
            size: 1.0,
            raised: 0.0,
            font_name: None,
            font_size: None,
            primary: None,
            secondary: None,
            outline_color: None,
            shadow_color: None,
            weight: None,
            italic: None,
            underline: None,
            strike_out: None,
            scale_x: None,
            scale_y: None,
            spacing: None,
            border_style: None,
            outline: None,
            shadow: None,
            alignment: None,
            margin_l: None,
            margin_r: None,
            margin_v: None,
        }
    }
}

impl StyleOverrides {
    /// By how much everything is larger, if that makes sense.
    pub(super) fn factor(&self) -> f64 {
        if self.size > 0.0 {
            self.size.min(1000.0)
        } else {
            1.0
        }
    }

    /// Changes a style of a script whose screen has this height.
    pub(super) fn apply(&self, style: &mut Style, play_y: f64) {
        fn set<T: Clone>(old: &mut T, new: &Option<T>) {
            if let Some(new) = new {
                old.clone_from(new);
            }
        }
        // The same rules as for the styles themselves.
        let not_negative = |v: f64| v.max(0.0);
        let size = |v: Option<f64>| v.map(|v| not_negative(v) * play_y / 288.0);
        set(&mut style.font_name, &self.font_name);
        set(&mut style.font_size, &size(self.font_size));
        set(&mut style.primary, &self.primary);
        set(&mut style.secondary, &self.secondary);
        set(&mut style.outline_color, &self.outline_color);
        set(&mut style.shadow_color, &self.shadow_color);
        set(&mut style.weight, &self.weight);
        set(&mut style.italic, &self.italic);
        set(&mut style.underline, &self.underline);
        set(&mut style.strike_out, &self.strike_out);
        set(&mut style.scale_x, &self.scale_x.map(not_negative));
        set(&mut style.scale_y, &self.scale_y.map(not_negative));
        set(
            &mut style.spacing,
            &self.spacing.map(|v| v * play_y / 288.0),
        );
        set(&mut style.border_style, &self.border_style);
        set(&mut style.outline, &size(self.outline));
        set(&mut style.shadow, &size(self.shadow));
        let alignment = self.alignment.filter(|v| (1..=9).contains(v));
        set(&mut style.alignment, &alignment);
        set(&mut style.margin_l, &self.margin_l);
        set(&mut style.margin_r, &self.margin_r);
        set(&mut style.margin_v, &self.margin_v);
    }
}
