use crate::color::Rgb;
use crate::drawing::{DrawCommand, Point, parse_drawing};
use crate::number::{float, hex, int};
use crate::script::{WrapStyle, legacy_alignment, weight};

/// How deep `\t` tags may be nested before the inner ones are ignored.
const MAX_DEPTH: u32 = 8;

/// A piece of an event's text, in reading order.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TextItem<'a> {
    /// Text to show as it is.
    Text(&'a str),
    /// `\N`: always starts a new line.
    HardBreak,
    /// `\n`: starts a new line with [`WrapStyle::None`], otherwise a space.
    SoftBreak,
    /// `\h`: a space that does not allow a line break.
    HardSpace,
    /// An override tag.
    Tag(Tag<'a>),
    /// Text that followed `\p` with a value above zero.
    Drawing {
        /// The value of `\p`: coordinates are divided by 2^(level - 1).
        level: u32,
        /// The shape.
        commands: Vec<DrawCommand>,
    },
}

/// An override tag.
///
/// `None` as a value means that the tag was written without one, or with one
/// that is not allowed: it goes back to what the style says.
///
/// Numbers are as they are written, even if they make no sense, such as a
/// width below zero. In a [`Tag::Transform`] everything between them and what
/// was there before counts.
///
/// [`Tag::Position`], [`Tag::Move`], [`Tag::Origin`], [`Tag::Fade`],
/// [`Tag::Clip`] and [`Tag::Alignment`] concern the whole event, wherever
/// they are written. The others affect the text after them.
#[derive(Clone, Debug, PartialEq)]
#[allow(missing_docs)] // the field names repeat the documentation of the variant
#[non_exhaustive]
pub enum Tag<'a> {
    /// `\b`: font weight, 400 is normal and 700 is bold.
    Bold(Option<u16>),
    /// `\i`
    Italic(Option<bool>),
    /// `\u`
    Underline(Option<bool>),
    /// `\s`
    StrikeOut(Option<bool>),
    /// `\bord`, `\xbord`, `\ybord`: outline width.
    Border { axis: Axis, width: Option<f64> },
    /// `\shad`, `\xshad`, `\yshad`: shadow distance. Only the last two can
    /// move it to the left or up with a value below zero.
    Shadow { axis: Axis, distance: Option<f64> },
    /// `\be`: number of passes of the simple edge blur, rounded.
    EdgeBlur(Option<f64>),
    /// `\blur`: strength of the Gaussian blur.
    Blur(Option<f64>),
    /// `\fn`
    FontName(Option<&'a str>),
    /// `\fs`
    FontSize(Option<FontSize>),
    /// `\fscx`, `\fscy`, and `\fsc` which resets both. 1.0 is the normal size.
    Scale { axis: Axis, factor: Option<f64> },
    /// `\fsp`: extra space between letters.
    Spacing(Option<f64>),
    /// `\frx`: degrees.
    RotateX(Option<f64>),
    /// `\fry`: degrees.
    RotateY(Option<f64>),
    /// `\frz` or `\fr`: degrees.
    RotateZ(Option<f64>),
    /// `\fax`
    ShearX(Option<f64>),
    /// `\fay`
    ShearY(Option<f64>),
    /// `\fe`: Windows character set number.
    Encoding(Option<i32>),
    /// `\c` and `\1c` to `\4c`
    Color { paint: Paint, color: Option<Rgb> },
    /// `\1a` to `\4a`, and `\alpha` where `paint` is `None` and means all four.
    /// 0 is opaque, 255 is invisible. Of larger numbers only the lowest 8 bits
    /// count.
    Alpha {
        paint: Option<Paint>,
        alpha: Option<i32>,
    },
    /// `\an`, or `\a` converted to it: 1 to 9 as on a numeric keypad.
    /// The first one in an event counts.
    Alignment(Option<u8>),
    /// `\k` and its relatives: how long the syllable lasts, in milliseconds.
    Karaoke { kind: KaraokeKind, duration: i32 },
    /// `\kt`: when the next syllable starts, in milliseconds from the event's start.
    KaraokeStart(i32),
    /// `\q`
    Wrap(Option<WrapStyle>),
    /// `\r`: back to the event's own style, or to the named one.
    Reset(Option<&'a str>),
    /// `\pos`
    Position(Point),
    /// `\move`: `time` is the start and end in milliseconds from the event's
    /// start. Without it the movement takes the whole event.
    Move {
        from: Point,
        to: Point,
        time: Option<(i32, i32)>,
    },
    /// `\org`: the point that rotations turn around.
    Origin(Point),
    /// `\fad(in,out)`: durations in milliseconds.
    FadeInOut { fade_in: i32, fade_out: i32 },
    /// `\fade` with seven values: three transparencies from 0 to 255, and
    /// four times in milliseconds from the event's start. If the first and
    /// last time are -1, the third counts back from the event's end.
    Fade { alpha: [i32; 3], time: [i32; 4] },
    /// `\clip`, or `\iclip` where `inverse` is true and the inside is hidden.
    Clip { inverse: bool, shape: ClipShape },
    /// `\t`: change gradually to the given tags. The times are in milliseconds
    /// from the event's start, and an `end` of zero means the event's end.
    Transform {
        start: i32,
        end: i32,
        accel: f64,
        tags: Vec<Tag<'a>>,
    },
    /// `\p`: above zero, the text that follows is a drawing.
    Drawing(u32),
    /// `\pbo`: moves drawings down by this much.
    BaselineOffset(f64),
}

/// Which direction a tag is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    /// Horizontal and vertical.
    Both,
    /// Horizontal only.
    X,
    /// Vertical only.
    Y,
}

/// Which part of the text a colour is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Paint {
    /// The letters.
    Primary,
    /// The letters before their karaoke syllable is reached.
    Secondary,
    /// The outline.
    Outline,
    /// The shadow.
    Shadow,
}

/// The value of `\fs`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FontSize {
    /// A size in script pixels. If it is not above zero, the one of the style
    /// is used.
    Absolute(f64),
    /// A signed value: the current size is multiplied by 1 + value / 10.
    Relative(f64),
}

/// How a karaoke syllable changes colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum KaraokeKind {
    /// `\k`: at once.
    Instant,
    /// `\kf` or `\K`: sweeping from left to right.
    Sweep,
    /// `\ko`: at once, and the outline appears only then.
    Outline,
}

/// The area of a `\clip`.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipShape {
    /// Left, top, right and bottom.
    Rect([i32; 4]),
    /// A drawing.
    Drawing {
        /// Coordinates are divided by 2^(level - 1). With a value below 1,
        /// nothing is left of the shape.
        level: i32,
        /// The shape.
        commands: Vec<DrawCommand>,
    },
}

/// Splits the text of an event into its parts.
///
/// A `{` that is never closed is ordinary text. `\{` and `\}` give the brace
/// itself. Inside braces, anything that is not a known tag is a comment.
pub fn parse_text(text: &str) -> Vec<TextItem<'_>> {
    let mut items = Vec::new();
    let mut tags = Vec::new();
    let mut level = 0;
    // Beyond the last closing brace no block can start.
    let blocks_end = text.rfind('}').unwrap_or(0);
    let mut pos = 0;
    // Start of the text that has not been added to `items` yet.
    let mut start = 0;
    while pos < text.len() {
        let rest = &text[pos..];
        if rest.starts_with('{') && pos < blocks_end {
            push_text(&text[start..pos], level, &mut items);
            let len = rest.find('}').unwrap_or(rest.len() - 1);
            parse_tags(&rest[1..len], 0, &mut tags);
            for tag in &tags {
                level = drawing_level(tag).unwrap_or(level);
            }
            items.extend(tags.drain(..).map(TextItem::Tag));
            pos += len + 1;
            start = pos;
            continue;
        }
        if level == 0 && rest.starts_with('\\') {
            let item = match rest.as_bytes().get(1) {
                Some(b'N') => Some(TextItem::HardBreak),
                Some(b'n') => Some(TextItem::SoftBreak),
                Some(b'h') => Some(TextItem::HardSpace),
                Some(b'{' | b'}') => Some(TextItem::Text(&rest[1..2])),
                _ => None,
            };
            if let Some(item) = item {
                push_text(&text[start..pos], level, &mut items);
                items.push(item);
                pos += 2;
                start = pos;
                continue;
            }
        }
        // Go on to the next character that could mean something.
        pos += 1;
        while pos < text.len() && !matches!(text.as_bytes()[pos], b'{' | b'\\') {
            pos += 1;
        }
    }
    push_text(&text[start..], level, &mut items);
    items
}

fn push_text<'a>(text: &'a str, level: u32, items: &mut Vec<TextItem<'a>>) {
    if level > 0 {
        let commands = parse_drawing(text);
        if !commands.is_empty() {
            items.push(TextItem::Drawing { level, commands });
        }
    } else if !text.is_empty() {
        items.push(TextItem::Text(text));
    }
}

/// The value of the last `\p` in a tag, which also works inside `\t`.
fn drawing_level(tag: &Tag) -> Option<u32> {
    match tag {
        Tag::Drawing(level) => Some(*level),
        Tag::Transform { tags, .. } => tags.iter().rev().find_map(drawing_level),
        _ => None,
    }
}

/// Every known tag. A name comes before any shorter name that it starts with.
const NAMES: [&str; 54] = [
    "xbord", "ybord", "xshad", "yshad", "iclip", "alpha", "blur", "bord", "shad", "clip", "move",
    "fade", "fscx", "fscy", "fad", "fax", "fay", "fsc", "fsp", "frx", "fry", "frz", "pos", "pbo",
    "org", "1c", "2c", "3c", "4c", "1a", "2a", "3a", "4a", "an", "be", "fs", "fr", "fn", "fe",
    "kt", "kf", "ko", "a", "b", "c", "i", "k", "K", "p", "q", "r", "s", "t", "u",
];

/// Reads the inside of a pair of braces, or of a `\t`.
fn parse_tags<'a>(mut s: &'a str, depth: u32, out: &mut Vec<Tag<'a>>) {
    while let Some(start) = s.find('\\') {
        s = s[start + 1..].trim_start_matches(SPACES);
        let end = s.find(['(', '\\']).unwrap_or(s.len());
        let head = &s[..end];
        s = &s[end..];
        let mut args = Args::default();
        if let Some(inside) = s.strip_prefix('(') {
            (args, s) = Args::parse(inside);
        }
        if let Some(name) = NAMES.iter().find(|name| head.starts_with(**name)) {
            out.extend(parse_tag(name, &head[name.len()..], args, depth));
        }
    }
}

/// The values of a tag, without the empty ones.
#[derive(Default)]
struct Args<'a> {
    values: Vec<&'a str>,
    /// Whether the last value holds tags.
    has_tags: bool,
}

/// Spaces as they are skipped between tags and values.
const SPACES: [char; 2] = [' ', '\t'];

impl<'a> Args<'a> {
    /// Reads what follows an opening parenthesis. Returns the rest as well.
    ///
    /// The first closing parenthesis ends it, even if others were opened in
    /// between. That is why `\t(\clip(0,0,9,9)\fs20)` changes the size at once.
    fn parse(mut s: &'a str) -> (Self, &'a str) {
        let mut args = Self::default();
        loop {
            s = s.trim_start_matches(SPACES);
            let end = s.find([',', '\\', ')']).unwrap_or(s.len());
            if s[end..].starts_with(',') {
                args.push(&s[..end]);
                s = &s[end + 1..];
                continue;
            }
            args.has_tags = s[end..].starts_with('\\');
            let end = s.find(')').unwrap_or(s.len());
            args.push(&s[..end]);
            return (args, s.get(end + 1..).unwrap_or(""));
        }
    }

    /// Adds a value, which may still have spaces in front.
    fn push(&mut self, value: &'a str) {
        let value = value.trim_end_matches(SPACES);
        if !value.is_empty() {
            self.values.push(value);
        }
    }

    fn first(&self) -> Option<&'a str> {
        self.values.first().copied()
    }

    fn float(&self) -> Option<f64> {
        self.first().map(float)
    }

    fn int(&self) -> Option<i32> {
        self.first().map(int)
    }

    fn flag(&self) -> Option<bool> {
        match self.int()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    fn point(&self, index: usize) -> Point {
        Point {
            x: float(self.values[index]),
            y: float(self.values[index + 1]),
        }
    }
}

fn parse_tag<'a>(name: &str, inline: &'a str, mut args: Args<'a>, depth: u32) -> Option<Tag<'a>> {
    // These only take values in parentheses.
    match name {
        "pos" | "org" => {
            if args.values.len() != 2 {
                return None;
            }
            let point = args.point(0);
            return Some(if name == "pos" {
                Tag::Position(point)
            } else {
                Tag::Origin(point)
            });
        }
        "move" => {
            let time = match args.values[..] {
                [_, _, _, _] => None,
                [_, _, _, _, a, b] => time_span(int(a), int(b)),
                _ => return None,
            };
            return Some(Tag::Move {
                from: args.point(0),
                to: args.point(2),
                time,
            });
        }
        "fad" | "fade" => {
            let v: Vec<i32> = args.values.iter().map(|v| int(v)).collect();
            return match v[..] {
                [fade_in, fade_out] => Some(Tag::FadeInOut { fade_in, fade_out }),
                [a1, a2, a3, t1, t2, t3, t4] => Some(Tag::Fade {
                    alpha: [a1, a2, a3],
                    time: [t1, t2, t3, t4],
                }),
                _ => None,
            };
        }
        "clip" | "iclip" => {
            let shape = match args.values[..] {
                [a, b, c, d] => ClipShape::Rect([int(a), int(b), int(c), int(d)]),
                [drawing] => ClipShape::Drawing {
                    level: 1,
                    commands: parse_drawing(drawing),
                },
                [level, drawing] => ClipShape::Drawing {
                    level: int(level),
                    commands: parse_drawing(drawing),
                },
                _ => return None,
            };
            return Some(Tag::Clip {
                inverse: name == "iclip",
                shape,
            });
        }
        "t" => {
            let body = args.values.pop().filter(|_| args.has_tags);
            let (start, end, accel) = match args.values[..] {
                [accel] => (0, 0, float(accel)),
                // Only here the times can have an exponent.
                [a, b] => (float(a) as i32, float(b) as i32, 1.0),
                [a, b, accel] => (int(a), int(b), float(accel)),
                _ => (0, 0, 1.0),
            };
            let mut tags = Vec::new();
            if let Some(body) = body
                && args.values.len() <= 3
                && depth < MAX_DEPTH
            {
                parse_tags(body, depth + 1, &mut tags);
            }
            // Even without any tags, it can have an influence on the place.
            return Some(Tag::Transform {
                start,
                end,
                accel,
                tags,
            });
        }
        _ => {}
    }

    // The others take one value, with or without parentheses.
    args.push(inline);
    let axis = match name.as_bytes() {
        [b'x', ..] | [.., b'x'] => Axis::X,
        [b'y', ..] | [.., b'y'] => Axis::Y,
        _ => Axis::Both,
    };
    let paint = match name.as_bytes()[0] {
        b'2' => Paint::Secondary,
        b'3' => Paint::Outline,
        b'4' => Paint::Shadow,
        _ => Paint::Primary,
    };
    let karaoke = |kind, default| Tag::Karaoke {
        kind,
        duration: args.float().map_or(default, centiseconds),
    };
    Some(match name {
        "b" => Tag::Bold(
            args.int()
                .filter(|v| matches!(v, 0 | 1 | 100..))
                .map(weight),
        ),
        "i" => Tag::Italic(args.flag()),
        "u" => Tag::Underline(args.flag()),
        "s" => Tag::StrikeOut(args.flag()),
        "bord" | "xbord" | "ybord" => Tag::Border {
            axis,
            width: args.float(),
        },
        "shad" | "xshad" | "yshad" => Tag::Shadow {
            axis,
            distance: args.float(),
        },
        "be" => Tag::EdgeBlur(args.float()),
        "blur" => Tag::Blur(args.float()),
        "fn" => {
            let name = args.first().filter(|name| *name != "0");
            Tag::FontName(name.map(|name| name.trim_start_matches(SPACES)))
        }
        "fs" => Tag::FontSize(args.first().map(|s| {
            // With spaces in front it is not relative.
            if s.starts_with(['+', '-']) {
                FontSize::Relative(float(s))
            } else {
                FontSize::Absolute(float(s))
            }
        })),
        "fsc" => Tag::Scale { axis, factor: None },
        "fscx" | "fscy" => Tag::Scale {
            axis,
            factor: args.float().map(|v| v / 100.0),
        },
        "fsp" => Tag::Spacing(args.float()),
        "frx" => Tag::RotateX(args.float()),
        "fry" => Tag::RotateY(args.float()),
        "frz" | "fr" => Tag::RotateZ(args.float()),
        "fax" => Tag::ShearX(args.float()),
        "fay" => Tag::ShearY(args.float()),
        "fe" => Tag::Encoding(args.int()),
        "c" | "1c" | "2c" | "3c" | "4c" => Tag::Color {
            paint,
            color: args.first().map(Rgb::parse_tag),
        },
        "alpha" | "1a" | "2a" | "3a" | "4a" => Tag::Alpha {
            paint: (name != "alpha").then_some(paint),
            alpha: args.first().map(hex),
        },
        "an" => Tag::Alignment(
            args.int()
                .and_then(|v| u8::try_from(v).ok())
                .filter(|v| (1..=9).contains(v)),
        ),
        "a" => Tag::Alignment(match args.int() {
            // Not real values. The original program shows them like 5.
            Some(4 | 8) => Some(7),
            Some(v @ 1..=11) => Some(legacy_alignment(v)),
            _ => None,
        }),
        "k" => karaoke(KaraokeKind::Instant, 1000),
        "K" | "kf" => karaoke(KaraokeKind::Sweep, 1000),
        "ko" => karaoke(KaraokeKind::Outline, 1000),
        "kt" => Tag::KaraokeStart(args.float().map_or(0, centiseconds)),
        "q" => Tag::Wrap(args.int().and_then(WrapStyle::from_number)),
        "r" => Tag::Reset(args.first()),
        "p" => Tag::Drawing(args.int().unwrap_or(0).max(0).unsigned_abs()),
        "pbo" => Tag::BaselineOffset(args.float().unwrap_or(0.0)),
        _ => return None,
    })
}

/// Converts to milliseconds. The cast saturates.
fn centiseconds(value: f64) -> i32 {
    (value * 10.0) as i32
}

/// Puts two times in order. If none is above zero, it is as if they were not
/// given.
fn time_span(a: i32, b: i32) -> Option<(i32, i32)> {
    (a > 0 || b > 0).then_some((a.min(b), a.max(b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tags of a block, given without the braces.
    fn tags(s: &str) -> Vec<Tag<'_>> {
        let mut out = Vec::new();
        parse_tags(s, 0, &mut out);
        out
    }

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    #[test]
    fn no_name_hides_a_longer_one() {
        for (i, short) in NAMES.iter().enumerate() {
            for long in &NAMES[i + 1..] {
                assert!(!long.starts_with(short), "{short} hides {long}");
            }
        }
    }

    #[test]
    fn every_name_gives_a_tag() {
        for name in NAMES {
            let text = match name {
                "pos" | "org" | "fad" | "fade" => format!("\\{name}(1,2)"),
                "move" | "clip" | "iclip" => format!("\\{name}(1,2,3,4)"),
                "t" => "\\t(\\fs20)".to_owned(),
                _ => format!("\\{name}1"),
            };
            assert_eq!(tags(&text).len(), 1, "{text}");
        }
    }

    #[test]
    fn simple_values() {
        assert_eq!(
            tags(r"\b1\b0\b900\b5\i1\u0\s\i7"),
            [
                Tag::Bold(Some(700)),
                Tag::Bold(Some(400)),
                Tag::Bold(Some(900)),
                Tag::Bold(None),
                Tag::Italic(Some(true)),
                Tag::Underline(Some(false)),
                Tag::StrikeOut(None),
                Tag::Italic(None),
            ]
        );
        assert_eq!(
            tags(r"\fs40\fs+5\fs-2\fs0\fs\fs(12)\fscx150\fsc\fsp-1.5"),
            [
                Tag::FontSize(Some(FontSize::Absolute(40.0))),
                Tag::FontSize(Some(FontSize::Relative(5.0))),
                Tag::FontSize(Some(FontSize::Relative(-2.0))),
                Tag::FontSize(Some(FontSize::Absolute(0.0))),
                Tag::FontSize(None),
                Tag::FontSize(Some(FontSize::Absolute(12.0))),
                Tag::Scale {
                    axis: Axis::X,
                    factor: Some(1.5)
                },
                Tag::Scale {
                    axis: Axis::Both,
                    factor: None
                },
                Tag::Spacing(Some(-1.5)),
            ]
        );
        assert_eq!(
            tags(r"\fnMoonforge Sans\fn\fn0\rWhiplash\r"),
            [
                Tag::FontName(Some("Moonforge Sans")),
                Tag::FontName(None),
                Tag::FontName(None),
                Tag::Reset(Some("Whiplash")),
                Tag::Reset(None),
            ]
        );
        assert_eq!(
            tags(r"\bord-1\xbord2\yshad-3\shad-3\be2\blur0.6"),
            [
                Tag::Border {
                    axis: Axis::Both,
                    width: Some(-1.0)
                },
                Tag::Border {
                    axis: Axis::X,
                    width: Some(2.0)
                },
                Tag::Shadow {
                    axis: Axis::Y,
                    distance: Some(-3.0)
                },
                Tag::Shadow {
                    axis: Axis::Both,
                    distance: Some(-3.0)
                },
                Tag::EdgeBlur(Some(2.0)),
                Tag::Blur(Some(0.6)),
            ]
        );
    }

    #[test]
    fn colors_and_alphas() {
        assert_eq!(
            tags(r"\c&H0000FF&\3c&HFF0000&\4c\alpha&H80&\2aFF\1a1FF"),
            [
                Tag::Color {
                    paint: Paint::Primary,
                    color: Some(Rgb { r: 255, g: 0, b: 0 })
                },
                Tag::Color {
                    paint: Paint::Outline,
                    color: Some(Rgb { r: 0, g: 0, b: 255 })
                },
                Tag::Color {
                    paint: Paint::Shadow,
                    color: None
                },
                Tag::Alpha {
                    paint: None,
                    alpha: Some(128)
                },
                Tag::Alpha {
                    paint: Some(Paint::Secondary),
                    alpha: Some(255)
                },
                Tag::Alpha {
                    paint: Some(Paint::Primary),
                    alpha: Some(511)
                },
            ]
        );
    }

    #[test]
    fn alignment() {
        assert_eq!(
            tags(r"\an8\an0\an10\a2\a6\a10\a4\a0\a11\a12"),
            [8, 0, 0, 2, 8, 5, 7, 0, 6, 0].map(|v| Tag::Alignment((v != 0).then_some(v)))
        );
    }

    #[test]
    fn karaoke() {
        let k = |kind, duration| Tag::Karaoke { kind, duration };
        assert_eq!(
            tags(r"\k50\K25\kf12.5\ko10\k\kt100"),
            [
                k(KaraokeKind::Instant, 500),
                k(KaraokeKind::Sweep, 250),
                k(KaraokeKind::Sweep, 125),
                k(KaraokeKind::Outline, 100),
                k(KaraokeKind::Instant, 1000),
                Tag::KaraokeStart(1000),
            ]
        );
    }

    #[test]
    fn positions() {
        assert_eq!(
            tags(
                r"\pos(10.5, -20)\pos(1)\pos1,2\org(3,4)\move(1,2,3,4)\move(1,2,3,4,500,100)\move(1,2,3,4,0,0)"
            ),
            [
                Tag::Position(p(10.5, -20.0)),
                Tag::Origin(p(3.0, 4.0)),
                Tag::Move {
                    from: p(1.0, 2.0),
                    to: p(3.0, 4.0),
                    time: None
                },
                Tag::Move {
                    from: p(1.0, 2.0),
                    to: p(3.0, 4.0),
                    time: Some((100, 500))
                },
                Tag::Move {
                    from: p(1.0, 2.0),
                    to: p(3.0, 4.0),
                    time: None
                },
            ]
        );
    }

    #[test]
    fn fades() {
        let short = Tag::FadeInOut {
            fade_in: 200,
            fade_out: 300,
        };
        let long = Tag::Fade {
            alpha: [255, 0, 128],
            time: [0, 100, 900, 1000],
        };
        assert_eq!(
            tags(r"\fad(200,300)\fade(200,300)\fade(255,0,128,0,100,900,1000)\fad(1)"),
            [short.clone(), short, long]
        );
    }

    #[test]
    fn clips() {
        let commands = vec![
            DrawCommand::Move(p(0.0, 0.0)),
            DrawCommand::Line(p(8.0, 8.0)),
        ];
        assert_eq!(
            tags(r"\clip(1,2,3,4)\iclip(m 0 0 l 8 8)\clip(3,m 0 0 l 8 8)"),
            [
                Tag::Clip {
                    inverse: false,
                    shape: ClipShape::Rect([1, 2, 3, 4])
                },
                Tag::Clip {
                    inverse: true,
                    shape: ClipShape::Drawing {
                        level: 1,
                        commands: commands.clone()
                    }
                },
                Tag::Clip {
                    inverse: false,
                    shape: ClipShape::Drawing { level: 3, commands }
                },
            ]
        );
    }

    #[test]
    fn transforms() {
        let t = |start, end, accel| Tag::Transform {
            start,
            end,
            accel,
            tags: vec![Tag::RotateZ(Some(90.0)), Tag::ShearX(Some(1.0))],
        };
        assert_eq!(
            tags(
                r"\t(\frz90\fax1)\t(2,\fr90\fax1)\t(100,200,\frz90\fax1)\t(100,200,0.5,\frz90\fax1"
            ),
            [
                t(0, 0, 1.0),
                t(0, 0, 2.0),
                t(100, 200, 1.0),
                t(100, 200, 0.5),
            ]
        );
        let nothing = Tag::Transform {
            start: 0,
            end: 0,
            accel: 1.0,
            tags: Vec::new(),
        };
        assert_eq!(tags(r"\t(1,2)\t\t()"), [(); 3].map(|()| nothing.clone()));
    }

    #[test]
    fn spaces_and_strange_numbers() {
        assert_eq!(
            tags(r"\ fs 40\fs +5\fn Moonforge \r Whiplash\t(1e2,3e2,\i 1 )\clip( -3 , )"),
            [
                Tag::FontSize(Some(FontSize::Absolute(40.0))),
                Tag::FontSize(Some(FontSize::Absolute(5.0))),
                Tag::FontName(Some("Moonforge")),
                Tag::Reset(Some(" Whiplash")),
                Tag::Transform {
                    start: 100,
                    end: 300,
                    accel: 1.0,
                    tags: vec![Tag::Italic(Some(true))]
                },
                Tag::Clip {
                    inverse: false,
                    shape: ClipShape::Drawing {
                        level: 1,
                        commands: Vec::new()
                    }
                },
            ]
        );
    }

    #[test]
    fn first_parenthesis_ends_a_transform() {
        assert_eq!(
            tags(r"\t(\clip(0,0,9,9)\i1)"),
            [
                Tag::Transform {
                    start: 0,
                    end: 0,
                    accel: 1.0,
                    tags: vec![Tag::Clip {
                        inverse: false,
                        shape: ClipShape::Rect([0, 0, 9, 9])
                    }],
                },
                Tag::Italic(Some(true)),
            ]
        );
    }

    #[test]
    fn text_items() {
        assert_eq!(
            parse_text(r"One\NTwo\nThree\hFour\xFive {a comment}six{\i1 note}"),
            [
                TextItem::Text("One"),
                TextItem::HardBreak,
                TextItem::Text("Two"),
                TextItem::SoftBreak,
                TextItem::Text("Three"),
                TextItem::HardSpace,
                TextItem::Text(r"Four\xFive "),
                TextItem::Text("six"),
                TextItem::Tag(Tag::Italic(Some(true))),
            ]
        );
    }

    #[test]
    fn braces() {
        assert_eq!(parse_text("a {b"), [TextItem::Text("a {b")]);
        assert_eq!(parse_text("a} b\\"), [TextItem::Text("a} b\\")]);
        assert_eq!(
            parse_text(r"\{a\}"),
            [
                TextItem::Text("{"),
                TextItem::Text("a"),
                TextItem::Text("}")
            ]
        );
    }

    #[test]
    fn drawings() {
        let square = |level| TextItem::Drawing {
            level,
            commands: vec![
                DrawCommand::Move(p(0.0, 0.0)),
                DrawCommand::Line(p(8.0, 0.0)),
            ],
        };
        assert_eq!(
            parse_text(r"{\p2}m 0 0 l 8 0{\p0}text{\t(\p1)}m 0 0 l 8 0"),
            [
                TextItem::Tag(Tag::Drawing(2)),
                square(2),
                TextItem::Tag(Tag::Drawing(0)),
                TextItem::Text("text"),
                TextItem::Tag(Tag::Transform {
                    start: 0,
                    end: 0,
                    accel: 1.0,
                    tags: vec![Tag::Drawing(1)]
                }),
                square(1),
            ]
        );
    }

    #[test]
    fn hostile_text_is_quick() {
        parse_text(&"{".repeat(1_000_000));
        parse_text(&"\\".repeat(1_000_000));
        parse_text(&format!("{{{}}}", r"\t(".repeat(300_000)));
        parse_text(&format!("{{{}}}", r"\t(\clip(".repeat(100_000)));
    }
}
