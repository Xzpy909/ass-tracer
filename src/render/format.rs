use crate::color::{Color, Rgb};
use crate::drawing::{DrawCommand, Point};
use crate::script::{BorderStyle, Event, Script, Style, WrapStyle};
use crate::tags::{Axis, ClipShape, FontSize, Paint, Tag, TextItem, parse_text};

/// Everything that decides how a letter looks.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Format {
    pub(super) font_name: String,
    pub(super) font_size: f64,
    pub(super) weight: u16,
    pub(super) italic: bool,
    pub(super) underline: bool,
    pub(super) strike_out: bool,
    pub(super) fill: Color,
    pub(super) outline: Color,
    pub(super) shadow: Color,
    pub(super) border_style: BorderStyle,
    /// In script units, as are the two below.
    pub(super) border: Point,
    pub(super) shadow_offset: Point,
    pub(super) spacing: f64,
    pub(super) scale: Point,
}

impl From<&Style> for Format {
    fn from(style: &Style) -> Self {
        let both = |v| Point { x: v, y: v };
        Self {
            font_name: style.font_name.clone(),
            font_size: style.font_size,
            weight: style.weight,
            italic: style.italic,
            underline: style.underline,
            strike_out: style.strike_out,
            fill: style.primary,
            outline: style.outline_color,
            shadow: style.shadow_color,
            border_style: style.border_style,
            border: both(style.outline),
            shadow_offset: both(style.shadow),
            spacing: style.spacing,
            scale: Point {
                x: style.scale_x,
                y: style.scale_y,
            },
        }
    }
}

/// A character or a drawing.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Symbol {
    Char(char),
    Drawing {
        commands: Vec<DrawCommand>,
        /// What the coordinates are multiplied with.
        scale: f64,
        baseline_offset: f64,
    },
}

/// A rectangle outside or inside of which nothing is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Clip {
    pub(super) inverse: bool,
    pub(super) rect: [i32; 4],
}

/// The text of an event at one moment, with all tags applied.
#[derive(Debug)]
pub(super) struct Content {
    pub(super) formats: Vec<Format>,
    /// Each symbol with the index of its format.
    pub(super) symbols: Vec<(Symbol, usize)>,
    pub(super) alignment: u8,
    pub(super) wrap: WrapStyle,
    pub(super) position: Option<Point>,
    pub(super) clip: Option<Clip>,
    /// 0 is fully visible, 255 is invisible.
    pub(super) fade: u8,
}

impl Content {
    pub(super) fn new(script: &Script, event: &Event, style: &Style, time: i64) -> Self {
        let mut state = State {
            script,
            style,
            format: Format::from(style),
            time: (time - event.start) as f64,
            duration: (event.end - event.start) as f64,
            alignment: None,
            fade: None,
            baseline_offset: 0.0,
            content: Self {
                formats: Vec::new(),
                symbols: Vec::new(),
                alignment: style.alignment,
                wrap: script.info.wrap_style,
                position: None,
                clip: None,
                fade: 0,
            },
        };
        for item in parse_text(&event.text) {
            state.item(item);
        }
        let mut content = state.content;
        content.alignment = state.alignment.unwrap_or(style.alignment);
        content.fade = state.fade.unwrap_or(0);
        content
    }
}

struct State<'a> {
    script: &'a Script,
    style: &'a Style,
    format: Format,
    /// Milliseconds since the start of the event, and its length.
    time: f64,
    duration: f64,
    alignment: Option<u8>,
    fade: Option<u8>,
    baseline_offset: f64,
    content: Content,
}

impl State<'_> {
    fn item(&mut self, item: TextItem) {
        match item {
            TextItem::Text(text) => {
                for c in text.chars() {
                    self.push(Symbol::Char(if c == '\t' { ' ' } else { c }));
                }
            }
            TextItem::HardBreak => self.push(Symbol::Char('\n')),
            TextItem::SoftBreak => {
                let breaks = self.content.wrap == WrapStyle::None;
                self.push(Symbol::Char(if breaks { '\n' } else { ' ' }));
            }
            TextItem::HardSpace => self.push(Symbol::Char('\u{a0}')),
            TextItem::Drawing { level, commands } => self.push(Symbol::Drawing {
                commands,
                scale: 0.5f64.powi(level.min(64) as i32 - 1),
                baseline_offset: self.baseline_offset,
            }),
            TextItem::Tag(tag) => self.tag(&tag),
        }
    }

    fn push(&mut self, symbol: Symbol) {
        let formats = &mut self.content.formats;
        if formats.last() != Some(&self.format) {
            formats.push(self.format.clone());
        }
        self.content.symbols.push((symbol, formats.len() - 1));
    }

    fn tag(&mut self, tag: &Tag) {
        let (style, format) = (self.style, &mut self.format);
        let set = |point: &mut Point, axis: Axis, value: Point| {
            if axis != Axis::Y {
                point.x = value.x;
            }
            if axis != Axis::X {
                point.y = value.y;
            }
        };
        let both = |v: f64| Point { x: v, y: v };
        match *tag {
            Tag::Bold(weight) => format.weight = weight.unwrap_or(style.weight),
            Tag::Italic(on) => format.italic = on.unwrap_or(style.italic),
            Tag::Underline(on) => format.underline = on.unwrap_or(style.underline),
            Tag::StrikeOut(on) => format.strike_out = on.unwrap_or(style.strike_out),
            Tag::Border { axis, width } => {
                set(
                    &mut format.border,
                    axis,
                    both(width.unwrap_or(style.outline)),
                );
            }
            Tag::Shadow { axis, distance } => {
                let distance = both(distance.unwrap_or(style.shadow));
                set(&mut format.shadow_offset, axis, distance);
            }
            Tag::FontName(name) => {
                name.unwrap_or(&style.font_name)
                    .clone_into(&mut format.font_name);
            }
            Tag::FontSize(size) => {
                let size = match size {
                    Some(FontSize::Absolute(size)) => size,
                    Some(FontSize::Relative(by)) => format.font_size * (1.0 + by / 10.0),
                    None => 0.0,
                };
                format.font_size = if size > 0.0 { size } else { style.font_size };
            }
            Tag::Scale { axis, factor } => {
                let original = Point {
                    x: style.scale_x,
                    y: style.scale_y,
                };
                set(&mut format.scale, axis, factor.map_or(original, both));
            }
            Tag::Spacing(spacing) => format.spacing = spacing.unwrap_or(style.spacing),
            Tag::Color { paint, color } => {
                if let Some((target, original)) = color_of(format, style, paint) {
                    target.rgb = color.unwrap_or(original.rgb);
                }
            }
            Tag::Alpha { paint, alpha } => {
                let all = [Paint::Primary, Paint::Outline, Paint::Shadow];
                for each in all.into_iter().filter(|p| paint.is_none_or(|q| q == *p)) {
                    if let Some((target, original)) = color_of(format, style, each) {
                        target.alpha = alpha.unwrap_or(original.alpha);
                    }
                }
            }
            Tag::Reset(name) => {
                let named = name.and_then(|name| self.script.named_style(name));
                *format = Format::from(named.unwrap_or(style));
            }
            Tag::Wrap(wrap) => {
                self.content.wrap = wrap.unwrap_or(self.script.info.wrap_style);
            }
            Tag::BaselineOffset(offset) => self.baseline_offset = offset,
            // For these, the first one in the event counts.
            Tag::Alignment(alignment) => {
                self.alignment
                    .get_or_insert(alignment.unwrap_or(style.alignment));
            }
            Tag::Position(p) => {
                self.content.position.get_or_insert(p);
            }
            Tag::Move { from, to, time } => {
                let (start, end) = time.map_or((0.0, self.duration), |(start, end)| {
                    (f64::from(start), f64::from(end))
                });
                let t = progress(self.time, start, end);
                self.content.position.get_or_insert(Point {
                    x: from.x + (to.x - from.x) * t,
                    y: from.y + (to.y - from.y) * t,
                });
            }
            Tag::FadeInOut { fade_in, fade_out } => {
                let (fade_in, fade_out) = (f64::from(fade_in), f64::from(fade_out));
                let times = [0.0, fade_in, self.duration - fade_out, self.duration];
                let fade = fade(self.time, [255, 0, 255], times);
                self.fade.get_or_insert(fade);
            }
            Tag::Fade { alpha, time } => {
                self.fade
                    .get_or_insert(fade(self.time, alpha, time.map(f64::from)));
            }
            Tag::Clip {
                inverse,
                shape: ClipShape::Rect(rect),
            } => self.content.clip = Some(Clip { inverse, rect }),
            // Not drawn yet.
            _ => {}
        }
    }
}

/// The colour that a tag changes, and what the style says about it.
fn color_of<'a>(
    format: &'a mut Format,
    style: &Style,
    paint: Paint,
) -> Option<(&'a mut Color, Color)> {
    match paint {
        Paint::Primary => Some((&mut format.fill, style.primary)),
        Paint::Outline => Some((&mut format.outline, style.outline_color)),
        Paint::Shadow => Some((&mut format.shadow, style.shadow_color)),
        // Only karaoke shows it.
        Paint::Secondary => None,
    }
}

/// How far a time is between two others, from 0 to 1.
fn progress(time: f64, start: f64, end: f64) -> f64 {
    if time <= start {
        0.0
    } else if time >= end {
        1.0
    } else {
        (time - start) / (end - start)
    }
}

/// Goes from the first transparency to the second and on to the third.
fn fade(now: f64, alpha: [i32; 3], time: [f64; 4]) -> u8 {
    let [first, second, third] = alpha.map(f64::from);
    let value = if now < time[0] {
        first
    } else if now < time[1] {
        first + (second - first) * progress(now, time[0], time[1])
    } else if now < time[2] {
        second
    } else if now < time[3] {
        second + (third - second) * progress(now, time[2], time[3])
    } else {
        third
    };
    // The cast keeps the value between 0 and 255.
    value as u8
}

/// Makes a colour more transparent.
pub(super) fn faded(color: Color, fade: u8) -> (Rgb, u8) {
    let visible = u32::from(255 - color.alpha) * u32::from(255 - fade);
    (color.rgb, ((visible + 127) / 255) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fades() {
        let at = |now| fade(now, [255, 0, 100], [100.0, 200.0, 300.0, 400.0]);
        let values = [0.0, 100.0, 150.0, 200.0, 299.0, 350.0, 400.0, 900.0].map(at);
        assert_eq!(values, [255, 255, 127, 0, 0, 50, 100, 100]);
    }

    fn content(text: &str, time: i64) -> Content {
        let event = Event {
            end: 1000,
            text: text.to_owned(),
            ..Event::default()
        };
        Content::new(&Script::default(), &event, &Style::default(), time)
    }

    #[test]
    fn tags_change_what_follows() {
        let content = content(r"a{\fs30}b{\fs+5\bord1\xbord4}c{\r}d", 0);
        let sizes: Vec<_> = content
            .symbols
            .iter()
            .map(|(_, format)| {
                let format = &content.formats[*format];
                (format.font_size, format.border.x, format.border.y)
            })
            .collect();
        assert_eq!(
            sizes,
            [
                (18.0, 2.0, 2.0),
                (30.0, 2.0, 2.0),
                (45.0, 4.0, 1.0),
                (18.0, 2.0, 2.0)
            ]
        );
    }

    #[test]
    fn first_position_and_alignment_count() {
        let content = content(r"{\an7\an3\move(0,0,100,50)\pos(9,9)}a", 500);
        assert_eq!(content.alignment, 7);
        assert_eq!(content.position, Some(Point { x: 50.0, y: 25.0 }));
    }
}
