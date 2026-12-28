//! What the tags of an event mean. They are read once, and then only what
//! changes over time is worked out for each moment.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use super::overrides::StyleOverrides;
use crate::blur::MAX_PASSES;
use crate::color::{Color, Rgb};
use crate::drawing::{DrawCommand, Point};
use crate::font::FontSet;
use crate::path::{Bounds, Path, Segment};
use crate::script::{BorderStyle, Effect, Event, Script, Style, StyleNames, WrapStyle};
use crate::tags::{Axis, ClipShape, FontSize, KaraokeKind, Paint, Tag, TextItem, parse_text};

/// Stronger blur takes long and leaves nothing to see.
const MAX_BLUR: f64 = 100.0;

/// How many letters and drawings an event can have. The rest of it is left
/// out: it would take too long.
const MAX_SYMBOLS: usize = 1 << 17;

/// Everything that decides how a letter looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Format {
    pub(super) look: Look,
    /// By [`Paint`].
    pub(super) colors: [Color; 4],
}

/// The look without its colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Look {
    /// The number of the font family.
    pub(super) family: usize,
    pub(super) font_size: f64,
    pub(super) weight: u16,
    pub(super) italic: bool,
    pub(super) underline: bool,
    pub(super) strike_out: bool,
    pub(super) border_style: BorderStyle,
    /// In script units, as are the two below.
    pub(super) border: Point,
    pub(super) shadow: Point,
    pub(super) spacing: f64,
    pub(super) scale: Point,
    /// Degrees around the horizontal, vertical and depth axis.
    pub(super) rotation: [f64; 3],
    pub(super) shear: Point,
    pub(super) blur: f64,
    pub(super) edge_blur: u32,
}

impl Format {
    fn new(style: &Style, fonts: &mut FontSet) -> Self {
        let both = |v| Point { x: v, y: v };
        Self {
            look: Look {
                family: fonts.family(&style.font_name),
                font_size: style.font_size,
                weight: style.weight,
                italic: style.italic,
                underline: style.underline,
                strike_out: style.strike_out,
                border_style: style.border_style,
                border: both(style.outline),
                shadow: both(style.shadow),
                spacing: style.spacing,
                scale: Point {
                    x: style.scale_x,
                    y: style.scale_y,
                },
                rotation: [0.0, 0.0, style.angle],
                shear: Point::default(),
                blur: 0.0,
                edge_blur: 0,
            },
            colors: [
                style.primary,
                style.secondary,
                style.outline_color,
                style.shadow_color,
            ],
        }
    }

    pub(super) fn color(&self, paint: Paint) -> Color {
        self.colors[paint as usize]
    }
}

/// A shape in the text.
#[derive(Debug)]
pub(super) struct Drawing {
    /// The same shape always has the same number.
    pub(super) number: u32,
    pub(super) path: Path,
    /// Around all points as they are written, also those that the shape does
    /// not touch.
    pub(super) bounds: Bounds,
    /// About how long all lines are together, horizontally and vertically.
    pub(super) length: Point,
}

/// All shapes that are in use.
#[derive(Debug, Default)]
pub(super) struct Drawings {
    known: HashMap<Vec<u64>, Arc<Drawing>>,
    count: u32,
    /// How many there may be before the unused ones are thrown away.
    limit: usize,
}

impl Drawings {
    fn add(&mut self, commands: &[DrawCommand]) -> Arc<Drawing> {
        let path = Path::from_drawing(commands);
        let points = commands.iter().flat_map(DrawCommand::points);
        let bounds = Bounds::around(points.copied()).unwrap_or_default();
        let mut key = Vec::with_capacity(4 * path.segments.len());
        let corners = [Segment::Move(bounds.min), Segment::Move(bounds.max)];
        for segment in path.segments.iter().chain(&corners) {
            let (kind, points): (u64, &[Point]) = match segment {
                Segment::Move(p) => (0, &[*p]),
                Segment::Line(p) => (1, &[*p]),
                Segment::Quad(a, p) => (2, &[*a, *p]),
                Segment::Curve(a, b, p) => (3, &[*a, *b, *p]),
            };
            key.push(kind);
            key.extend(points.iter().flat_map(|p| [p.x.to_bits(), p.y.to_bits()]));
        }
        if self.known.len() > self.limit {
            self.known
                .retain(|_, drawing| Arc::strong_count(drawing) > 1);
            self.limit = 2 * self.known.len() + 256;
        }
        let drawing = self.known.entry(key).or_insert_with(|| {
            self.count = self.count.wrapping_add(1);
            Arc::new(Drawing {
                number: self.count,
                length: path.length(),
                path,
                bounds,
            })
        });
        Arc::clone(drawing)
    }
}

/// A character or a drawing.
#[derive(Clone, Debug)]
pub(super) enum Symbol {
    Char(char),
    Drawing {
        shape: Arc<Drawing>,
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

/// A rectangle outside or inside of which nothing is drawn, in script units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Clip {
    pub(super) inverse: bool,
    pub(super) rect: [f64; 4],
}

/// The same with a drawing.
#[derive(Clone, Debug)]
pub(super) struct ShapeClip {
    pub(super) inverse: bool,
    pub(super) path: Path,
    /// About how long all lines are together, horizontally and vertically.
    pub(super) length: Point,
    pub(super) bounds: Option<Bounds>,
}

/// The text of an event with all tags understood.
#[derive(Debug)]
pub(super) struct Program {
    pub(super) symbols: Vec<Symbol>,
    /// For each symbol. This is empty if there are no karaoke tags.
    pub(super) karaoke: Vec<Karaoke>,
    pub(super) alignment: u8,
    pub(super) wrap: WrapStyle,
    /// The point that rotations turn around.
    pub(super) origin: Option<Point>,
    pub(super) shape_clip: Option<ShapeClip>,
    /// The left, right and vertical distance from the edges.
    pub(super) margins: [i32; 3],
    /// Whether it may be moved to avoid other events.
    pub(super) movable: bool,
    /// Whether the script says exactly where it should be.
    pub(super) is_placed: bool,
    /// Whether the letters decide in which direction the text goes, all
    /// formatting aside.
    pub(super) whole_text: bool,
    pub(super) effect: Option<Effect>,
    steps: Vec<Step>,
    ramps: Vec<Ramp>,
    /// The look of the style, and then those that `\r` goes back to.
    starts: Vec<Format>,
    movement: Option<Movement>,
    fade: Option<Fade>,
    clips: Vec<(Clip, Option<usize>)>,
    /// The size of the area that positions refer to.
    screen: Point,
    duration: f64,
}

/// What an event looks like at a moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Moment {
    /// The formats of the text, each with the symbol before which it ends.
    pub(super) formats: Vec<(Format, usize)>,
    pub(super) position: Option<Point>,
    pub(super) clip: Option<Clip>,
    /// 0 is fully visible, 255 is invisible. See [`faded`].
    pub(super) fade: i32,
    /// By how much the box behind the whole event is larger, and its colour.
    pub(super) event_box: Option<(Point, Color)>,
}

#[derive(Clone, Copy, Debug)]
enum Step {
    /// The symbols before this one have the look that is there by now.
    Symbols(usize),
    /// The look changes, gradually if there is a ramp.
    Change(Change, Option<usize>),
}

/// The times of a `\t`.
#[derive(Clone, Copy, Debug)]
struct Ramp {
    start: f64,
    end: f64,
    accel: f64,
}

#[derive(Clone, Copy, Debug)]
enum Change {
    /// Everything at once, to one of the prepared looks.
    Everything(usize),
    Family(usize),
    Weight(u16),
    Italic(bool),
    Underline(bool),
    StrikeOut(bool),
    /// To this font size. Instead of nothing, it is the last one.
    FontSize(f64, f64),
    /// By this many tenths of the font size. The last one is the same.
    GrowFont(f64, f64),
    /// To the first value, but not below the last one.
    Number(Number, f64, f64),
    EdgeBlur(f64),
    Rgb(Paint, Rgb),
    Alpha(Paint, u32),
}

/// The parts of a look that can change gradually.
#[derive(Clone, Copy, Debug)]
enum Number {
    BorderX,
    BorderY,
    ShadowX,
    ShadowY,
    Spacing,
    ScaleX,
    ScaleY,
    /// Around the horizontal, vertical or depth axis.
    Rotation(usize),
    ShearX,
    ShearY,
    Blur,
}

#[derive(Clone, Copy, Debug)]
enum Movement {
    None(Point),
    Between { points: [Point; 2], times: [f64; 2] },
}

#[derive(Clone, Copy, Debug)]
struct Fade {
    alpha: [i32; 3],
    time: [f64; 4],
}

impl Look {
    fn number(&mut self, number: Number) -> &mut f64 {
        match number {
            Number::BorderX => &mut self.border.x,
            Number::BorderY => &mut self.border.y,
            Number::ShadowX => &mut self.shadow.x,
            Number::ShadowY => &mut self.shadow.y,
            Number::Spacing => &mut self.spacing,
            Number::ScaleX => &mut self.scale.x,
            Number::ScaleY => &mut self.scale.y,
            Number::Rotation(axis) => &mut self.rotation[axis],
            Number::ShearX => &mut self.shear.x,
            Number::ShearY => &mut self.shear.y,
            Number::Blur => &mut self.blur,
        }
    }
}

impl Program {
    pub(super) fn new(
        script: &Script,
        names: &StyleNames,
        event: &Event,
        overrides: &StyleOverrides,
        fonts: &mut FontSet,
        drawings: &mut Drawings,
    ) -> Self {
        let (width, height) = script.info.play_res();
        let margin = |own: i32, style: i32| if own == 0 { style } else { own };
        let effect = event.effect();
        let items = parse_text(&event.text);
        let is_placed = effect.is_some() || items.iter().any(places);
        // Viewers can only change those that do not have an exact place.
        let overrides = (!is_placed).then_some(overrides);
        let mut style = names.style(script, &event.style).into_owned();
        if let Some(overrides) = overrides {
            overrides.apply(&mut style, f64::from(height));
        }
        let mut reader = Reader {
            script,
            names,
            resets: HashMap::new(),
            own_style: &style,
            style: Cow::Borrowed(&style),
            start: 0,
            overrides,
            fonts,
            drawings,
            alignment: None,
            baseline_offset: 0.0,
            karaoke: Karaoke::default(),
            has_karaoke: false,
            program: Self {
                symbols: Vec::new(),
                karaoke: Vec::new(),
                alignment: style.alignment,
                wrap: script.info.wrap_style,
                origin: None,
                shape_clip: None,
                margins: [0; 3],
                movable: effect.is_none(),
                is_placed,
                whole_text: style.encoding == -1,
                effect,
                steps: Vec::new(),
                ramps: Vec::new(),
                starts: Vec::new(),
                movement: None,
                fade: None,
                clips: Vec::new(),
                screen: Point {
                    x: f64::from(width),
                    y: f64::from(height),
                },
                duration: (event.end - event.start) as f64,
            },
        };
        let start = Format::new(&style, reader.fonts);
        reader.program.starts.push(start);
        for item in items {
            if reader.program.symbols.len() >= MAX_SYMBOLS {
                break;
            }
            reader.item(item);
        }
        let mut program = reader.program;
        program.alignment = reader.alignment.unwrap_or(style.alignment);
        // Those of the style that was used last count.
        program.margins = [
            margin(event.margin_l, reader.style.margin_l),
            margin(event.margin_r, reader.style.margin_r),
            margin(event.margin_v, reader.style.margin_v),
        ];
        if !reader.has_karaoke {
            program.karaoke.clear();
        }
        if matches!(effect, Some(Effect::Banner { .. })) {
            program.wrap = WrapStyle::None;
        }
        program
    }

    /// Whether the event looks the same all the time.
    pub(super) fn is_still(&self) -> bool {
        self.ramps.is_empty()
            && self.karaoke.is_empty()
            && self.effect.is_none()
            && self.fade.is_none()
            && !matches!(self.movement, Some(Movement::Between { .. }))
    }

    /// Finds out what it looks like. The time counts from its start.
    pub(super) fn at(&self, time: f64, moment: &mut Moment) {
        let amount = |ramp: Option<usize>| {
            ramp.map_or(1.0, |ramp| {
                let Ramp { start, end, accel } = self.ramps[ramp];
                // Before the start nothing happens, even if the end is earlier.
                if time < start {
                    0.0
                } else if time >= end {
                    1.0
                } else {
                    progress(time, start, end).powf(accel).min(1e6)
                }
            })
        };
        let formats = &mut moment.formats;
        formats.clear();
        let mut format = self.starts[0];
        for step in &self.steps {
            match *step {
                Step::Change(change, ramp) => self.change(&mut format, change, amount(ramp)),
                Step::Symbols(end) => match formats.last_mut() {
                    Some((last, last_end)) if *last == format => *last_end = end,
                    _ => formats.push((format, end)),
                },
            }
        }

        moment.event_box = (format.look.border_style == BorderStyle::EventBox)
            .then(|| (format.look.shadow, format.color(Paint::Shadow)));
        moment.position = self.movement.map(|movement| match movement {
            Movement::None(p) => p,
            Movement::Between {
                points: [from, to],
                times: [start, end],
            } => {
                let t = progress(time, start, end);
                Point {
                    x: from.x + (to.x - from.x) * t,
                    y: from.y + (to.y - from.y) * t,
                }
            }
        });
        moment.fade = self
            .fade
            .map_or(0, |Fade { alpha, time: times }| fade(time, alpha, times));
        moment.clip = None;
        for (clip, ramp) in &self.clips {
            let screen = [0.0, 0.0, self.screen.x, self.screen.y];
            let old = moment.clip.map_or(screen, |clip| clip.rect);
            let amount = amount(*ramp);
            // It moves in whole steps.
            moment.clip = Some(Clip {
                inverse: clip.inverse,
                rect: std::array::from_fn(|i| mix(old[i], clip.rect[i], amount).trunc()),
            });
        }
    }

    /// Changes a look by a part of what was asked for, from 0 to 1.
    fn change(&self, format: &mut Format, change: Change, amount: f64) {
        let Format { look, colors } = format;
        match change {
            Change::Everything(start) => *format = self.starts[start],
            Change::Family(family) => look.family = family,
            Change::Weight(weight) => look.weight = weight,
            Change::Italic(on) => look.italic = on,
            Change::Underline(on) => look.underline = on,
            Change::StrikeOut(on) => look.strike_out = on,
            Change::FontSize(size, original) => {
                look.font_size = size_or(mix(look.font_size, size, amount), original);
            }
            Change::GrowFont(by, original) => {
                let size = look.font_size * (1.0 + amount * by / 10.0);
                look.font_size = size_or(size, original);
            }
            Change::Number(number, new, least) => {
                let value = look.number(number);
                *value = mix(*value, new, amount).max(least);
                look.blur = look.blur.min(MAX_BLUR);
            }
            Change::EdgeBlur(passes) => {
                let passes = mix(look.edge_blur.into(), passes, amount);
                look.edge_blur = ((passes + 0.5) as u32).min(MAX_PASSES);
            }
            Change::Rgb(paint, new) => {
                let old = &mut colors[paint as usize].rgb;
                let mix = |old: u8, new: u8| mix(old.into(), new.into(), amount) as u8;
                *old = Rgb {
                    r: mix(old.r, new.r),
                    g: mix(old.g, new.g),
                    b: mix(old.b, new.b),
                };
            }
            Change::Alpha(paint, new) => {
                let old = &mut colors[paint as usize].alpha;
                let value = mix((*old).into(), new.into(), amount);
                // Only the lowest bits are left, or nothing at all.
                let is_large = value > i32::MAX.into();
                *old = if is_large { 0 } else { value as i32 as u8 };
            }
        }
    }
}

/// A font size, or another one if it makes no sense. That includes what is not
/// a number.
fn size_or(size: f64, original: f64) -> f64 {
    if size > 0.0 { size } else { original }
}

/// Goes through the text of an event.
struct Reader<'a> {
    script: &'a Script,
    names: &'a StyleNames,
    /// The styles that `\r` went to, and their places among the starts of the
    /// program.
    resets: HashMap<String, usize>,
    own_style: &'a Style,
    /// The style that tags without a value go back to, and its place among
    /// the starts of the program.
    style: Cow<'a, Style>,
    start: usize,
    overrides: Option<&'a StyleOverrides>,
    fonts: &'a mut FontSet,
    drawings: &'a mut Drawings,
    alignment: Option<u8>,
    baseline_offset: f64,
    /// Goes to the next symbol.
    karaoke: Karaoke,
    has_karaoke: bool,
    program: Program,
}

impl Reader<'_> {
    fn item(&mut self, item: TextItem) {
        match item {
            TextItem::Text(text) => {
                let room = MAX_SYMBOLS - self.program.symbols.len();
                for c in text.chars().take(room) {
                    self.push(Symbol::Char(if c == '\t' { ' ' } else { c }));
                }
            }
            TextItem::HardBreak => self.push(Symbol::Char('\n')),
            TextItem::SoftBreak => {
                let breaks = self.program.wrap == WrapStyle::None;
                self.push(Symbol::Char(if breaks { '\n' } else { ' ' }));
            }
            TextItem::HardSpace => self.push(Symbol::Char('\u{a0}')),
            TextItem::Drawing { level, commands } => {
                let shape = self.drawings.add(&commands);
                self.push(Symbol::Drawing {
                    shape,
                    scale: drawing_scale(level as i32),
                    baseline_offset: self.baseline_offset,
                });
            }
            TextItem::Tag(tag) => self.tag(&tag, None),
        }
    }

    fn push(&mut self, symbol: Symbol) {
        let Program {
            symbols,
            karaoke,
            steps,
            ..
        } = &mut self.program;
        symbols.push(symbol);
        karaoke.push(std::mem::take(&mut self.karaoke));
        match steps.last_mut() {
            Some(Step::Symbols(end)) => *end = symbols.len(),
            _ => steps.push(Step::Symbols(symbols.len())),
        }
    }

    /// Notes what a tag does. Inside of `\t`, there is a ramp.
    fn tag(&mut self, tag: &Tag, ramp: Option<usize>) {
        let style = &*self.style;
        let program = &mut self.program;
        let steps = &mut program.steps;
        let mut change = |change: Change| steps.push(Step::Change(change, ramp));
        // What goes back to the style does so at once.
        let number = |value: Option<f64>, original: f64, number: Number| {
            let least = match (number, tag) {
                (Number::BorderX | Number::BorderY, _) => 0.0,
                (Number::ScaleX | Number::ScaleY | Number::Blur, _) => 0.0,
                (_, Tag::Shadow { axis, .. }) if *axis == Axis::Both => 0.0,
                _ => f64::MIN,
            };
            let ramp = ramp.filter(|_| value.is_some());
            Step::Change(
                Change::Number(number, value.unwrap_or(original), least),
                ramp,
            )
        };
        match *tag {
            Tag::Bold(weight) => change(Change::Weight(weight.unwrap_or(style.weight))),
            Tag::Italic(on) => change(Change::Italic(on.unwrap_or(style.italic))),
            Tag::Underline(on) => change(Change::Underline(on.unwrap_or(style.underline))),
            Tag::StrikeOut(on) => change(Change::StrikeOut(on.unwrap_or(style.strike_out))),
            Tag::Border { axis, width } => {
                let numbers = on(axis, Number::BorderX, Number::BorderY);
                steps.extend(numbers.map(|n| number(width, style.outline, n)));
            }
            Tag::Shadow { axis, distance } => {
                let numbers = on(axis, Number::ShadowX, Number::ShadowY);
                steps.extend(numbers.map(|n| number(distance, style.shadow, n)));
            }
            Tag::EdgeBlur(Some(passes)) => change(Change::EdgeBlur(passes)),
            Tag::EdgeBlur(None) => steps.push(Step::Change(Change::EdgeBlur(0.0), None)),
            Tag::Blur(blur) => steps.push(number(blur, 0.0, Number::Blur)),
            Tag::FontName(name) => {
                let family = self.fonts.family(name.unwrap_or(&style.font_name));
                change(Change::Family(family));
            }
            Tag::FontSize(size) => {
                let original = style.font_size;
                let (change, ramp) = match size {
                    Some(FontSize::Absolute(size)) => (Change::FontSize(size, original), ramp),
                    Some(FontSize::Relative(by)) => (Change::GrowFont(by, original), ramp),
                    None => (Change::FontSize(original, original), None),
                };
                steps.push(Step::Change(change, ramp));
            }
            Tag::Scale { axis, factor } => {
                if axis != Axis::Y {
                    steps.push(number(factor, style.scale_x, Number::ScaleX));
                }
                if axis != Axis::X {
                    steps.push(number(factor, style.scale_y, Number::ScaleY));
                }
            }
            Tag::Spacing(v) => steps.push(number(v, style.spacing, Number::Spacing)),
            Tag::RotateX(v) => steps.push(number(v, 0.0, Number::Rotation(0))),
            Tag::RotateY(v) => steps.push(number(v, 0.0, Number::Rotation(1))),
            Tag::RotateZ(v) => steps.push(number(v, style.angle, Number::Rotation(2))),
            Tag::ShearX(v) => steps.push(number(v, 0.0, Number::ShearX)),
            Tag::ShearY(v) => steps.push(number(v, 0.0, Number::ShearY)),
            Tag::Color { paint, color } => {
                let original = program.starts[self.start].color(paint).rgb;
                let ramp = ramp.filter(|_| color.is_some());
                let change = Change::Rgb(paint, color.unwrap_or(original));
                steps.push(Step::Change(change, ramp));
            }
            Tag::Alpha { paint, alpha } => {
                let all = [
                    Paint::Primary,
                    Paint::Secondary,
                    Paint::Outline,
                    Paint::Shadow,
                ];
                let ramp = ramp.filter(|_| alpha.is_some());
                for each in all.into_iter().filter(|p| paint.is_none_or(|q| q == *p)) {
                    let original = program.starts[self.start].color(each).alpha;
                    let alpha = alpha.map_or(original.into(), |alpha| alpha as u32);
                    let change = Change::Alpha(each, alpha);
                    steps.push(Step::Change(change, ramp));
                }
            }
            Tag::Transform {
                start,
                end,
                accel,
                ref tags,
            } => {
                program.movable = false;
                if tags.is_empty() {
                    return;
                }
                let end = if end == 0 {
                    program.duration
                } else {
                    f64::from(end)
                };
                program.ramps.push(Ramp {
                    start: f64::from(start),
                    end,
                    accel,
                });
                let ramp = program.ramps.len() - 1;
                for tag in tags {
                    self.tag(tag, Some(ramp));
                }
            }
            Tag::Karaoke { kind, duration } => {
                self.has_karaoke = true;
                self.karaoke = Karaoke {
                    kind: Some(kind),
                    duration,
                    skip: self.karaoke.skip.saturating_add(self.karaoke.duration),
                    restart: self.karaoke.restart,
                };
            }
            Tag::KaraokeStart(time) => {
                self.has_karaoke = true;
                self.karaoke.duration = 0;
                self.karaoke.skip = time;
                self.karaoke.restart = true;
            }
            Tag::Reset(name) => {
                let named = name.and_then(|name| {
                    let style = self.names.named_style(self.script, name)?;
                    Some((name, style))
                });
                match named {
                    Some((name, mut named)) => {
                        if let Some(overrides) = self.overrides {
                            overrides.apply(named.to_mut(), program.screen.y);
                        }
                        self.start = match self.resets.get(name) {
                            Some(start) => *start,
                            None => {
                                program.starts.push(Format::new(&named, self.fonts));
                                let start = program.starts.len() - 1;
                                self.resets.insert(name.to_owned(), start);
                                start
                            }
                        };
                        self.style = named;
                    }
                    None => {
                        self.start = 0;
                        self.style = Cow::Borrowed(self.own_style);
                    }
                }
                program.whole_text = self.style.encoding == -1;
                change(Change::Everything(self.start));
            }
            Tag::Wrap(wrap) => {
                program.wrap = wrap.unwrap_or(self.script.info.wrap_style);
            }
            Tag::BaselineOffset(offset) => self.baseline_offset = offset,
            // For these, the first one in the event counts.
            Tag::Alignment(alignment) => {
                let alignment = alignment.unwrap_or(style.alignment);
                self.alignment.get_or_insert(alignment);
            }
            Tag::Position(p) => {
                program.movable = false;
                program.movement.get_or_insert(Movement::None(p));
            }
            Tag::Origin(p) => {
                program.movable = false;
                program.origin.get_or_insert(p);
            }
            Tag::Move { from, to, time } => {
                program.movable = false;
                let (start, end) = time.map_or((0.0, program.duration), |(start, end)| {
                    (f64::from(start), f64::from(end))
                });
                program.movement.get_or_insert(Movement::Between {
                    points: [from, to],
                    times: [start, end],
                });
            }
            Tag::FadeInOut { fade_in, fade_out } => {
                let (fade_in, fade_out) = (f64::from(fade_in), f64::from(fade_out));
                program.fade.get_or_insert(Fade {
                    alpha: [255, 0, 255],
                    time: [0.0, fade_in, program.duration - fade_out, program.duration],
                });
            }
            Tag::Fade { alpha, time } => {
                let mut time = time.map(f64::from);
                if time[0] == -1.0 && time[3] == -1.0 {
                    time = [0.0, time[1], program.duration - time[2], program.duration];
                }
                program.fade.get_or_insert(Fade { alpha, time });
            }
            Tag::Clip {
                inverse,
                shape: ClipShape::Rect(rect),
            } => {
                let rect = rect.map(f64::from);
                program.clips.push((Clip { inverse, rect }, ramp));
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
                program.shape_clip.get_or_insert_with(|| {
                    let path = Path::from_drawing(commands).placed(scale, Point::default());
                    ShapeClip {
                        inverse,
                        length: path.length(),
                        bounds: path.bounds(),
                        path,
                    }
                });
            }
            Tag::Encoding(encoding) => {
                program.whole_text = encoding.unwrap_or(style.encoding) == -1;
            }
            // This has already been dealt with when the text was split.
            Tag::Drawing(_) => {}
        }
    }
}

/// Whether a tag means that the event has an exact place.
fn places(item: &TextItem) -> bool {
    fn is_exact(tag: &Tag) -> bool {
        match tag {
            Tag::Position(_)
            | Tag::Move { .. }
            | Tag::Origin(_)
            | Tag::Clip { .. }
            | Tag::Drawing(_)
            | Tag::BaselineOffset(_) => true,
            Tag::Transform { tags, .. } => tags.iter().any(is_exact),
            _ => false,
        }
    }
    matches!(item, TextItem::Tag(tag) if is_exact(tag))
}

/// The parts that a tag is about.
fn on(axis: Axis, x: Number, y: Number) -> impl Iterator<Item = Number> {
    let x = (axis != Axis::Y).then_some(x);
    let y = (axis != Axis::X).then_some(y);
    x.into_iter().chain(y)
}

/// Goes from one number to another by a part of the way.
fn mix(old: f64, new: f64, amount: f64) -> f64 {
    if amount == 1.0 {
        new
    } else {
        old + (new - old) * amount
    }
}

/// What the coordinates of a drawing are multiplied with.
fn drawing_scale(level: i32) -> f64 {
    let divisor = 1i32.wrapping_shl(level.wrapping_sub(1) as u32);
    if divisor > 0 {
        f64::from(divisor).recip()
    } else {
        0.0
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
fn fade(now: f64, alpha: [i32; 3], time: [f64; 4]) -> i32 {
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
    value as i32
}

/// Makes a colour more transparent. Below zero nothing happens, and numbers
/// that are too large start again from zero.
pub(super) fn faded(alpha: u8, fade: i32) -> u8 {
    let (alpha, fade) = (u64::from(alpha), fade.max(0) as u64);
    (alpha + fade - (alpha * fade + 127) / 255) as u8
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

    fn program_in(script: &Script, text: &str) -> Program {
        let event = Event {
            end: 1000,
            text: text.to_owned(),
            ..Event::default()
        };
        let mut fonts = FontSet::default();
        Program::new(
            script,
            &StyleNames::new(&script.styles),
            &event,
            &StyleOverrides::default(),
            &mut fonts,
            &mut Drawings::default(),
        )
    }

    fn program(text: &str) -> Program {
        program_in(&Script::default(), text)
    }

    fn moment(text: &str, time: f64) -> Moment {
        let mut moment = Moment::default();
        program(text).at(time, &mut moment);
        moment
    }

    #[test]
    fn tags_change_what_follows() {
        let moment = moment(r"a{\fs30}b{\fs+5\bord1\xbord4}c{\r}d", 0.0);
        let sizes = moment.formats.iter().map(|(format, end)| {
            let look = &format.look;
            (*end, look.font_size, look.border.x, look.border.y)
        });
        assert_eq!(
            sizes.collect::<Vec<_>>(),
            [
                (1, 18.0, 2.0, 2.0),
                (2, 30.0, 2.0, 2.0),
                (3, 45.0, 4.0, 1.0),
                (4, 18.0, 2.0, 2.0)
            ]
        );
    }

    #[test]
    fn styles_in_the_middle() {
        let script = Script::parse(
            b"[V4+ Styles]\nFormat: Name, Outline, MarginL, MarginR, MarginV\n\
            Style: Default,1,2,3,4\nStyle: Sign,5,6,7,8\n",
        );
        // Tags without a value go back to the style before them. Without the
        // exact name of a style, it is the one of the event.
        let program = program_in(
            &script,
            r"a{\rSign}b{\bord2}c{\bord}d{\rsign}e{\bord3\bord}f",
        );
        let mut moment = Moment::default();
        program.at(0.0, &mut moment);
        let widths = moment
            .formats
            .iter()
            .map(|(f, end)| (*end, f.look.border.x));
        let widths: Vec<_> = widths.collect();
        assert_eq!(widths, [(1, 1.0), (2, 5.0), (3, 2.0), (4, 5.0), (6, 1.0)]);
        // The last one says how far the text is from the edges.
        assert_eq!(program.margins, [2, 3, 4]);
        assert_eq!(program_in(&script, r"a{\r}b{\rSign}c").margins, [6, 7, 8]);
    }

    #[test]
    fn first_position_and_alignment_count() {
        let text = r"{\an7\an3\move(0,0,100,50)\pos(9,9)}a";
        assert_eq!(program(text).alignment, 7);
        let position = moment(text, 500.0).position;
        assert_eq!(position, Some(Point { x: 50.0, y: 25.0 }));
    }

    #[test]
    fn gradual_changes() {
        let format = |text: &str, time| moment(text, time).formats[0].0;
        let look = |text: &str, time| format(text, time).look;
        let text = r"{\fs20\t(200,600,\fs60\bord10\frz90\1c&H000000&)}a";
        assert_eq!(look(text, 100.0).font_size, 20.0);
        assert_eq!(look(text, 300.0).font_size, 30.0);
        assert_eq!(look(text, 300.0).border.x, 4.0);
        assert_eq!(look(text, 400.0).rotation[2], 45.0);
        assert_eq!(format(text, 400.0).color(Paint::Primary).rgb.r, 127);
        assert_eq!(look(text, 700.0).font_size, 60.0);
        // Without times it lasts as long as the event, and it can speed up.
        assert_eq!(look(r"{\frx0\t(2,\frx100)}a", 500.0).rotation[0], 25.0);
        assert_eq!(look(r"{\t(500,0,\frx100)}a", 750.0).rotation[0], 50.0);
        // What cannot change gradually changes at once.
        assert!(look(r"{\t(500,600,\i1)}a", 0.0).italic);
        assert_eq!(look(r"{\bord9\t(500,600,\bord)}a", 0.0).border.x, 2.0);
        // Later ones start from where the earlier ones are.
        let two = r"{\t(0,400,\blur4)\t(500,900,\blur0)}a";
        assert_eq!(look(two, 200.0).blur, 2.0);
        assert_eq!(look(two, 700.0).blur, 2.0);
        assert!(!program(text).movable);
        assert!(!program(r"{\t}a").movable);
    }

    #[test]
    fn values_that_make_no_sense() {
        let format = |text: &str| moment(text, 500.0).formats[0].0;
        // Only the lowest 8 bits of an alpha value count: this is half of 511.
        let alpha = |text| format(text).color(Paint::Primary).alpha;
        assert_eq!(alpha(r"{\t(\1a&H1FF&)}a"), 255);
        assert_eq!(alpha(r"{\t(\1a&H3FF&)}a"), 255);
        assert_eq!(alpha(r"{\t(\1a&H300&)}a"), 128);
        assert_eq!(alpha(r"{\1a&H180&}a"), 128);
        // What is too small is only cut off after the change.
        let look = |text| format(text).look;
        assert_eq!(look(r"{\bord8\t(\bord-4)}a").border.x, 2.0);
        assert_eq!(look(r"{\bord8\t(\bord-9)}a").border.x, 0.0);
        assert_eq!(look(r"{\shad8\t(\xshad-9)}a").shadow.x, -0.5);
        assert_eq!(look(r"{\be1\t(\be4)}a").edge_blur, 3);
        assert_eq!(look(r"{\fs0}a").font_size, 18.0);
        assert_eq!(look(r"{\fs30\fs-20}a").font_size, 18.0);
    }

    #[test]
    fn karaoke_goes_to_the_next_letter() {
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
        let karaoke = program(r"{\k10\k20}ab{\kt50\kf30}c").karaoke;
        assert_eq!(karaoke, [first, Karaoke::default(), last]);
    }

    #[test]
    fn clips_move_from_the_whole_screen() {
        let clip = moment(r"{\t(\clip(100,100,184,188))}a", 500.0).clip;
        assert_eq!(clip.unwrap().rect, [50.0, 50.0, 284.0, 238.0]);
        // The edges are always between two pixels of the script.
        let clip = moment(r"{\t(\clip(99,99,185,189))}a", 500.0).clip;
        assert_eq!(clip.unwrap().rect, [49.0, 49.0, 284.0, 238.0]);
    }

    #[test]
    fn events_that_stand_still() {
        assert!(program(r"{\pos(1,2)\fs30\clip(1,2,3,4)}a").is_still());
        for tag in [r"\t(\fs30)", r"\move(1,2,3,4)", r"\fad(1,2)", r"\k5"] {
            assert!(!program(&format!("{{{tag}}}a")).is_still(), "{tag}");
        }
    }

    #[test]
    fn equal_drawings_are_shared() {
        let mut drawings = Drawings::default();
        let mut add = |text: &str| drawings.add(&crate::drawing::parse_drawing(text));
        let first = add("m 0 0 l 5 0 5 5");
        assert_eq!(first.number, add("m 0 0 l 5 0 5 5").number);
        assert_ne!(first.number, add("m 0 0 l 5 0 5 6").number);
        // The pen makes this one wider.
        assert_ne!(first.number, add("m 0 0 l 5 0 5 5 m 9 0").number);
    }
}
