use crate::color::{Color, Rgb};
use crate::drawing::{DrawCommand, Point};
use crate::path::Path;
use crate::script::{BorderStyle, Event, Script, Style, WrapStyle};
use crate::tags::{Axis, ClipShape, FontSize, KaraokeKind, Paint, Tag, TextItem, parse_text};

/// Stronger blur takes long and leaves nothing to see.
const MAX_BLUR: f64 = 100.0;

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
    /// The colour of the letters before their karaoke syllable is reached.
    pub(super) secondary: Color,
    pub(super) outline: Color,
    pub(super) shadow: Color,
    pub(super) border_style: BorderStyle,
    /// In script units, as are the two below.
    pub(super) border: Point,
    pub(super) shadow_offset: Point,
    pub(super) spacing: f64,
    pub(super) scale: Point,
    /// Degrees around the horizontal, vertical and depth axis.
    pub(super) rotation: [f64; 3],
    pub(super) shear: Point,
    pub(super) blur: f64,
    pub(super) edge_blur: u32,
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
            secondary: style.secondary,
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
            rotation: [0.0, 0.0, style.angle],
            shear: Point::default(),
            blur: 0.0,
            edge_blur: 0,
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

/// What karaoke tags say about the text after them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Karaoke {
    pub(super) kind: Option<KaraokeKind>,
    /// How long the syllable lasts, in milliseconds.
    pub(super) duration: i32,
    /// How much time passes before it, for syllables without any text.
    pub(super) skip: i32,
    /// Whether to count from the start of the event again.
    pub(super) restart: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Item {
    pub(super) symbol: Symbol,
    /// The index of the format.
    pub(super) format: usize,
    pub(super) karaoke: Karaoke,
}

/// A rectangle outside or inside of which nothing is drawn, in script units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Clip {
    pub(super) inverse: bool,
    pub(super) rect: [f64; 4],
}

/// The same with a drawing.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ShapeClip {
    pub(super) inverse: bool,
    pub(super) path: Path,
}

/// The text of an event at one moment, with all tags applied.
#[derive(Debug)]
pub(super) struct Content {
    pub(super) formats: Vec<Format>,
    pub(super) items: Vec<Item>,
    pub(super) alignment: u8,
    pub(super) wrap: WrapStyle,
    pub(super) position: Option<Point>,
    /// The point that rotations turn around.
    pub(super) origin: Option<Point>,
    /// Whether it may be moved to avoid other events.
    pub(super) movable: bool,
    pub(super) clip: Option<Clip>,
    pub(super) shape_clip: Option<ShapeClip>,
    /// 0 is fully visible, 255 is invisible.
    pub(super) fade: u8,
    /// Whether the letters decide in which direction the text goes, all
    /// formatting aside.
    pub(super) whole_text: bool,
    pub(super) kerning: bool,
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
            karaoke: Karaoke::default(),
            content: Self {
                formats: Vec::new(),
                items: Vec::new(),
                alignment: style.alignment,
                wrap: script.info.wrap_style,
                position: None,
                origin: None,
                movable: true,
                clip: None,
                shape_clip: None,
                fade: 0,
                whole_text: style.encoding == -1,
                kerning: script.info.kerning.unwrap_or(false),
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
    /// Goes to the next symbol.
    karaoke: Karaoke,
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
                scale: drawing_scale(level),
                baseline_offset: self.baseline_offset,
            }),
            TextItem::Tag(tag) => self.tag(&tag, 1.0),
        }
    }

    fn push(&mut self, symbol: Symbol) {
        let formats = &mut self.content.formats;
        if formats.last() != Some(&self.format) {
            formats.push(self.format.clone());
        }
        self.content.items.push(Item {
            symbol,
            format: formats.len() - 1,
            karaoke: std::mem::take(&mut self.karaoke),
        });
    }

    /// Applies a tag. Inside `\t`, `amount` goes from 0 to 1, and what can
    /// change gradually is only changed by that much.
    fn tag(&mut self, tag: &Tag, amount: f64) {
        let (style, format) = (self.style, &mut self.format);
        let mix = |old: f64, new: f64| old + (new - old) * amount;
        let on = |axis: Axis, x: &mut f64, y: &mut f64, change: &dyn Fn(f64) -> f64| {
            if axis != Axis::Y {
                *x = change(*x);
            }
            if axis != Axis::X {
                *y = change(*y);
            }
        };
        match *tag {
            Tag::Bold(weight) => format.weight = weight.unwrap_or(style.weight),
            Tag::Italic(on) => format.italic = on.unwrap_or(style.italic),
            Tag::Underline(on) => format.underline = on.unwrap_or(style.underline),
            Tag::StrikeOut(on) => format.strike_out = on.unwrap_or(style.strike_out),
            Tag::Border { axis, width } => {
                let Point { x, y } = &mut format.border;
                on(axis, x, y, &|v| width.map_or(style.outline, |w| mix(v, w)));
            }
            Tag::Shadow { axis, distance } => {
                let Point { x, y } = &mut format.shadow_offset;
                on(axis, x, y, &|v| {
                    distance.map_or(style.shadow, |d| mix(v, d))
                });
            }
            Tag::EdgeBlur(passes) => {
                let old = f64::from(format.edge_blur);
                format.edge_blur = passes.map_or(0, |new| (mix(old, new.into()) + 0.5) as u32);
            }
            Tag::Blur(blur) => {
                format.blur = blur.map_or(0.0, |new| mix(format.blur, new).min(MAX_BLUR));
            }
            Tag::FontName(name) => {
                name.unwrap_or(&style.font_name)
                    .clone_into(&mut format.font_name);
            }
            Tag::FontSize(size) => {
                let old = format.font_size;
                let size = match size {
                    Some(FontSize::Absolute(size)) => mix(old, size),
                    Some(FontSize::Relative(by)) => old * (1.0 + amount * by / 10.0),
                    None => 0.0,
                };
                format.font_size = if size > 0.0 { size } else { style.font_size };
            }
            Tag::Scale { axis, factor } => {
                let Point { x, y } = &mut format.scale;
                if let Some(factor) = factor {
                    on(axis, x, y, &|v| mix(v, factor));
                } else {
                    on(axis, x, &mut 0.0, &|_| style.scale_x);
                    on(axis, &mut 0.0, y, &|_| style.scale_y);
                }
            }
            Tag::Spacing(spacing) => {
                format.spacing = spacing.map_or(style.spacing, |v| mix(format.spacing, v));
            }
            Tag::RotateX(angle) => {
                format.rotation[0] = angle.map_or(0.0, |v| mix(format.rotation[0], v));
            }
            Tag::RotateY(angle) => {
                format.rotation[1] = angle.map_or(0.0, |v| mix(format.rotation[1], v));
            }
            Tag::RotateZ(angle) => {
                format.rotation[2] = angle.map_or(style.angle, |v| mix(format.rotation[2], v));
            }
            Tag::ShearX(shear) => {
                format.shear.x = shear.map_or(0.0, |v| mix(format.shear.x, v));
            }
            Tag::ShearY(shear) => {
                format.shear.y = shear.map_or(0.0, |v| mix(format.shear.y, v));
            }
            Tag::Color { paint, color } => {
                let (target, original) = color_of(format, style, paint);
                let old = target.rgb;
                target.rgb = color.map_or(original.rgb, |new| Rgb {
                    r: mix(old.r.into(), new.r.into()) as u8,
                    g: mix(old.g.into(), new.g.into()) as u8,
                    b: mix(old.b.into(), new.b.into()) as u8,
                });
            }
            Tag::Alpha { paint, alpha } => {
                let all = [
                    Paint::Primary,
                    Paint::Secondary,
                    Paint::Outline,
                    Paint::Shadow,
                ];
                for each in all.into_iter().filter(|p| paint.is_none_or(|q| q == *p)) {
                    let (target, original) = color_of(format, style, each);
                    let old = f64::from(target.alpha);
                    target.alpha = alpha.map_or(original.alpha, |new| mix(old, new.into()) as u8);
                }
            }
            Tag::Transform {
                start,
                end,
                accel,
                ref tags,
            } => {
                self.content.movable = false;
                let end = if end == 0 {
                    self.duration
                } else {
                    f64::from(end)
                };
                // Before the start nothing happens, even if the end is earlier.
                let amount = if self.time < f64::from(start) {
                    0.0
                } else if self.time >= end {
                    1.0
                } else {
                    progress(self.time, start.into(), end).powf(accel).min(1e6)
                };
                for tag in tags {
                    self.tag(tag, amount);
                }
            }
            Tag::Karaoke { kind, duration } => {
                self.karaoke = Karaoke {
                    kind: Some(kind),
                    duration,
                    skip: self.karaoke.skip.saturating_add(self.karaoke.duration),
                    restart: self.karaoke.restart,
                };
            }
            Tag::KaraokeStart(time) => {
                self.karaoke.duration = 0;
                self.karaoke.skip = time;
                self.karaoke.restart = true;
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
                self.content.movable = false;
                self.content.position.get_or_insert(p);
            }
            Tag::Origin(p) => {
                self.content.movable = false;
                self.content.origin.get_or_insert(p);
            }
            Tag::Move { from, to, time } => {
                self.content.movable = false;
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
                let mut time = time.map(f64::from);
                if time[0] == -1.0 && time[3] == -1.0 {
                    time = [0.0, time[1], self.duration - time[2], self.duration];
                }
                self.fade.get_or_insert(fade(self.time, alpha, time));
            }
            Tag::Clip {
                inverse,
                shape: ClipShape::Rect(rect),
            } => {
                let (width, height) = self.script.info.play_res();
                let screen = [0.0, 0.0, f64::from(width), f64::from(height)];
                let old = self.content.clip.map_or(screen, |clip| clip.rect);
                let rect = std::array::from_fn(|i| mix(old[i], f64::from(rect[i])));
                self.content.clip = Some(Clip { inverse, rect });
            }
            Tag::Clip {
                inverse,
                shape:
                    ClipShape::Drawing {
                        level,
                        ref commands,
                    },
            } => {
                let scale = drawing_scale(level);
                let scale = Point { x: scale, y: scale };
                self.content.shape_clip.get_or_insert_with(|| ShapeClip {
                    inverse,
                    path: Path::from_drawing(commands).placed(scale, Point::default()),
                });
            }
            Tag::Encoding(encoding) => {
                self.content.whole_text = encoding.unwrap_or(self.style.encoding) == -1;
            }
            // This has already been dealt with when the text was split.
            Tag::Drawing(_) => {}
        }
    }
}

/// What the coordinates of a drawing are multiplied with.
fn drawing_scale(level: u32) -> f64 {
    0.5f64.powi(level.min(64) as i32 - 1)
}

/// The colour that a tag changes, and what the style says about it.
fn color_of<'a>(format: &'a mut Format, style: &Style, paint: Paint) -> (&'a mut Color, Color) {
    match paint {
        Paint::Primary => (&mut format.fill, style.primary),
        Paint::Secondary => (&mut format.secondary, style.secondary),
        Paint::Outline => (&mut format.outline, style.outline_color),
        Paint::Shadow => (&mut format.shadow, style.shadow_color),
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
            .items
            .iter()
            .map(|item| {
                let format = &content.formats[item.format];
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

    #[test]
    fn gradual_changes() {
        let format = |text: &str, time| content(text, time).formats[0].clone();
        let text = r"{\fs20\t(200,600,\fs60\bord10\frz90\1c&H000000&)}a";
        assert_eq!(format(text, 100).font_size, 20.0);
        assert_eq!(format(text, 300).font_size, 30.0);
        assert_eq!(format(text, 300).border.x, 4.0);
        assert_eq!(format(text, 400).rotation[2], 45.0);
        assert_eq!(format(text, 400).fill.rgb.r, 127);
        assert_eq!(format(text, 700).font_size, 60.0);
        // Without times it lasts as long as the event, and it can speed up.
        assert_eq!(format(r"{\frx0\t(2,\frx100)}a", 500).rotation[0], 25.0);
        assert_eq!(format(r"{\t(500,0,\frx100)}a", 750).rotation[0], 50.0);
        // What cannot change gradually changes at once.
        assert!(format(r"{\t(500,600,\i1)}a", 0).italic);
        // Later ones start from where the earlier ones are.
        let two = r"{\t(0,400,\blur4)\t(500,900,\blur0)}a";
        assert_eq!(format(two, 200).blur, 2.0);
        assert_eq!(format(two, 700).blur, 2.0);
        assert!(!content(text, 0).movable);
    }

    #[test]
    fn karaoke_goes_to_the_next_letter() {
        let content = content(r"{\k10\k20}ab{\kt50\kf30}c", 0);
        let karaoke: Vec<_> = content.items.iter().map(|item| item.karaoke).collect();
        let first = Karaoke {
            kind: Some(KaraokeKind::Instant),
            duration: 200,
            skip: 100,
            restart: false,
        };
        let last = Karaoke {
            kind: Some(KaraokeKind::Sweep),
            duration: 300,
            skip: 500,
            restart: true,
        };
        assert_eq!(karaoke, [first, Karaoke::default(), last]);
    }

    #[test]
    fn clips_move_from_the_whole_screen() {
        let clip = content(r"{\t(\clip(100,100,184,188))}a", 500).clip.unwrap();
        assert_eq!(clip.rect, [50.0, 50.0, 284.0, 238.0]);
    }
}
