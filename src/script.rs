use std::borrow::Cow;

use crate::color::{Color, ColorSpace, Rgb};
use crate::embedded::{Decoder, EmbeddedFile, is_data};
use crate::events::Events;
use crate::number::{float, int};

/// A subtitle script.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Script {
    /// The settings from `[Script Info]`.
    pub info: ScriptInfo,
    /// The styles, in file order. [`Script::style`] finds one by name.
    pub styles: Vec<Style>,
    /// The events, in file order, comments included.
    pub events: Events,
    /// The files from `[Fonts]`.
    pub fonts: Vec<EmbeddedFile>,
    /// The files from `[Graphics]`.
    pub graphics: Vec<EmbeddedFile>,
    /// What could not be read.
    pub warnings: Vec<Warning>,
}

/// The settings from `[Script Info]`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptInfo {
    /// `PlayResX`, if it is above zero. See [`ScriptInfo::play_res`].
    pub play_res_x: Option<u32>,
    /// `PlayResY`, if it is above zero. See [`ScriptInfo::play_res`].
    pub play_res_y: Option<u32>,
    /// `LayoutResX` and `LayoutResY`, if both are above zero: the video size
    /// that the script was made for.
    pub layout_res: Option<(u32, u32)>,
    /// `WrapStyle`
    pub wrap_style: WrapStyle,
    /// `ScaledBorderAndShadow`: whether outlines, shadows and blur are in
    /// script pixels rather than video pixels. False when it is missing.
    pub scaled_border_and_shadow: bool,
    /// `Kerning`, if it is there.
    pub kerning: Option<bool>,
    /// Every `Key: value` line, those above included, in file order.
    pub headers: Vec<(String, String)>,
}

/// How long lines are broken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WrapStyle {
    /// 0: into lines of similar length, the upper ones longer.
    #[default]
    Even,
    /// 1: each line is filled before the next one starts.
    Greedy,
    /// 2: only where the text says so.
    None,
    /// 3: into lines of similar length, the lower ones longer.
    EvenLower,
}

/// The look of a line. Sizes are in script pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    /// The name that events refer to.
    pub name: String,
    /// The font family. A leading `@` asks for vertical text.
    pub font_name: String,
    /// The font size.
    pub font_size: f64,
    /// The colour of the letters.
    pub primary: Color,
    /// The colour of the letters before their karaoke syllable is reached.
    pub secondary: Color,
    /// The colour of the outline.
    pub outline_color: Color,
    /// The colour of the shadow.
    pub shadow_color: Color,
    /// The font weight, 400 is normal and 700 is bold.
    pub weight: u16,
    /// Whether the text is italic.
    pub italic: bool,
    /// Whether the text is underlined.
    pub underline: bool,
    /// Whether the text is struck out.
    pub strike_out: bool,
    /// Horizontal stretch, 1.0 is the normal size.
    pub scale_x: f64,
    /// Vertical stretch, 1.0 is the normal size.
    pub scale_y: f64,
    /// Extra space between letters.
    pub spacing: f64,
    /// Rotation in degrees.
    pub angle: f64,
    /// What is drawn around the text.
    pub border_style: BorderStyle,
    /// The width of the outline.
    pub outline: f64,
    /// The distance of the shadow.
    pub shadow: f64,
    /// The position on the screen, 1 to 9 as on a numeric keypad.
    pub alignment: u8,
    /// The distance from the left edge.
    pub margin_l: i32,
    /// The distance from the right edge.
    pub margin_r: i32,
    /// The distance from the top or bottom edge.
    pub margin_v: i32,
    /// The Windows character set number.
    pub encoding: i32,
}

/// What is drawn around the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BorderStyle {
    /// 1: an outline and a shadow.
    #[default]
    Outline,
    /// 3: a filled box behind each line.
    Box,
    /// 4: one filled box behind the whole event. An extension of libass.
    EventBox,
}

/// A line of text and when to show it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Event {
    /// Whether this is a `Comment`, which is never shown.
    pub comment: bool,
    /// The position in the original file. Among events of the same layer,
    /// the lower one is placed and drawn first.
    pub read_order: i32,
    /// Higher layers are drawn on top.
    pub layer: i32,
    /// When it appears, in milliseconds.
    pub start: i64,
    /// When it is gone, in milliseconds.
    pub end: i64,
    /// The name of the style. See [`Script::style`].
    pub style: String,
    /// The name of the speaker, not shown.
    pub name: String,
    /// Replaces the left margin of the style, unless it is zero.
    pub margin_l: i32,
    /// Replaces the right margin of the style, unless it is zero.
    pub margin_r: i32,
    /// Replaces the vertical margin of the style, unless it is zero.
    pub margin_v: i32,
    /// The effect as written. See [`Event::effect`].
    pub effect_text: String,
    /// The text with its override tags. See [`parse_text`](crate::parse_text).
    pub text: String,
}

/// A movement from the `Effect` field of an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// The text moves sideways on one line.
    Banner {
        /// Milliseconds per script pixel, at least 1.
        delay: i32,
        /// Whether it moves to the right.
        left_to_right: bool,
    },
    /// The text moves up or down.
    Scroll {
        /// Whether it moves up.
        up: bool,
        /// The upper edge of the visible area.
        top: i32,
        /// The lower edge of the visible area. If both edges are zero, the
        /// whole height is visible.
        bottom: i32,
        /// Milliseconds per script pixel, at least 1.
        delay: i32,
    },
}

/// Something in the script that could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Warning {
    /// The line, counted from 1.
    pub line: usize,
    /// The problem.
    pub kind: WarningKind,
}

/// The kind of problem in a [`Warning`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WarningKind {
    /// The file is not valid Unicode. Replacement characters were put in.
    /// Always reported for line 1.
    Encoding,
    /// A line that belongs to no known section or has no known keyword.
    UnknownLine,
    /// A `Format` line lacks a field that is needed. The usual order is used.
    BadFormat,
    /// An event was left out because a time is missing or not readable.
    BadTime,
}

const STYLE_FORMAT: &str = "Name,Fontname,Fontsize,PrimaryColour,SecondaryColour,OutlineColour,\
    BackColour,Bold,Italic,Underline,StrikeOut,ScaleX,ScaleY,Spacing,Angle,BorderStyle,Outline,\
    Shadow,Alignment,MarginL,MarginR,MarginV,Encoding";
const SSA_STYLE_FORMAT: &str = "Name,Fontname,Fontsize,PrimaryColour,SecondaryColour,\
    TertiaryColour,BackColour,Bold,Italic,BorderStyle,Outline,Shadow,Alignment,MarginL,MarginR,\
    MarginV,AlphaLevel,Encoding";
const EVENT_FORMAT: &str = "Layer,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text";
const SSA_EVENT_FORMAT: &str = "Marked,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text";
const MATROSKA_FORMAT: &str = "ReadOrder,Layer,Style,Name,MarginL,MarginR,MarginV,Effect,Text";

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Info,
    Styles,
    Events,
    Fonts,
    Graphics,
    Unknown,
}

impl Section {
    fn from_header(line: &str) -> Option<Self> {
        let name = line.strip_prefix('[')?.trim_end().strip_suffix(']')?;
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "script info" => Self::Info,
            "v4 styles" | "v4+ styles" => Self::Styles,
            "events" => Self::Events,
            "fonts" => Self::Fonts,
            "graphics" => Self::Graphics,
            _ => Self::Unknown,
        })
    }
}

impl Script {
    /// Reads a script in UTF-8, or in UTF-16 with a byte order mark.
    ///
    /// The header of a Matroska subtitle track (`CodecPrivate`) is read the
    /// same way; its events come from [`Event::from_matroska`].
    pub fn parse(data: &[u8]) -> Self {
        let (text, valid) = decode(data);
        let mut script = Self::parse_str(&text);
        if !valid {
            let kind = WarningKind::Encoding;
            script.warnings.insert(0, Warning { line: 1, kind });
        }
        script
    }

    /// Reads a script that is already text, for instance after converting it
    /// from an old character set.
    pub fn parse_str(text: &str) -> Self {
        let mut parser = Parser::default();
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for (i, line) in lines(text).enumerate() {
            if let Err(kind) = parser.line(line) {
                parser.script.warnings.push(Warning { line: i + 1, kind });
            }
        }
        parser.finish_file();
        let mut script = parser.script;
        script.info = ScriptInfo::from_headers(script.info.headers);
        script
    }

    /// Finds the style that an event refers to.
    ///
    /// When several share the name, the last one counts. An unknown name gives
    /// the style called `Default`, or without one a built-in style.
    pub fn style(&self, name: &str) -> Cow<'_, Style> {
        self.named_style(name)
            .or_else(|| self.named_style("Default"))
            .map_or_else(|| Cow::Owned(Style::default()), Cow::Borrowed)
    }

    /// Finds a style by name, as [`Script::style`] but without a fallback.
    ///
    /// This is what `\r` needs: with an unknown name it goes back to the
    /// event's own style.
    pub fn named_style(&self, name: &str) -> Option<&Style> {
        let name = style_name(name);
        self.styles.iter().rev().find(|style| style.name == name)
    }
}

impl ScriptInfo {
    /// The size of the area that all positions in the script refer to.
    ///
    /// If only one side is given, the other follows from a 4:3 picture, except
    /// that 1280 and 1024 belong together. Without either it is 384 by 288.
    pub fn play_res(&self) -> (u32, u32) {
        let scale = |v: u32, by: u32, to: u32| {
            u32::try_from(u64::from(v) * u64::from(by) / u64::from(to))
                .unwrap_or(u32::MAX)
                .max(1)
        };
        match (self.play_res_x, self.play_res_y) {
            (Some(x), Some(y)) => (x, y),
            (Some(1280), None) => (1280, 1024),
            (Some(x), None) => (x, scale(x, 3, 4)),
            (None, Some(1024)) => (1280, 1024),
            (None, Some(y)) => (scale(y, 4, 3), y),
            (None, None) => (384, 288),
        }
    }

    /// The colour space from `YCbCr Matrix`. It is that of BT.601 if the header
    /// is missing. If there is none, colours are used as they are.
    ///
    /// This is not the colour space of the video. For that one, see
    /// [`Renderer::set_color_space`](crate::Renderer::set_color_space).
    pub fn color_space(&self) -> Option<ColorSpace> {
        let header = self.header("YCbCr Matrix").map_or("", str::trim);
        ColorSpace::parse(if header.is_empty() { "TV.601" } else { header })
    }

    /// The value of a header, by its name in any case. The last one counts.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .rev()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Fills in the other fields from the headers.
    fn from_headers(headers: Vec<(String, String)>) -> Self {
        let info = Self {
            headers,
            ..Self::default()
        };
        let size = |name| {
            info.header(name)
                .and_then(|v| u32::try_from(int(v)).ok())
                .filter(|v| *v > 0)
        };
        let flag = |name| {
            info.header(name)
                .map(|v| v.get(..3).is_some_and(|v| v.eq_ignore_ascii_case("yes")) || int(v) > 0)
        };
        Self {
            play_res_x: size("PlayResX"),
            play_res_y: size("PlayResY"),
            layout_res: size("LayoutResX").zip(size("LayoutResY")),
            wrap_style: info
                .header("WrapStyle")
                .and_then(|v| WrapStyle::from_number(int(v)))
                .unwrap_or_default(),
            scaled_border_and_shadow: flag("ScaledBorderAndShadow").unwrap_or(false),
            kerning: flag("Kerning"),
            headers: info.headers,
        }
    }
}

impl WrapStyle {
    pub(crate) fn from_number(value: i32) -> Option<Self> {
        Some(match value {
            0 => Self::Even,
            1 => Self::Greedy,
            2 => Self::None,
            3 => Self::EvenLower,
            _ => return None,
        })
    }
}

impl Default for Style {
    /// The style that is used when a script has none.
    fn default() -> Self {
        let rgb = |r, g, b| Color {
            rgb: Rgb { r, g, b },
            alpha: 0,
        };
        Self {
            name: "Default".to_owned(),
            font_name: "Arial".to_owned(),
            font_size: 18.0,
            primary: rgb(255, 255, 255),
            secondary: rgb(255, 255, 0),
            outline_color: rgb(0, 0, 0),
            shadow_color: Color {
                alpha: 128,
                ..Color::default()
            },
            weight: 700,
            italic: false,
            underline: false,
            strike_out: false,
            scale_x: 1.0,
            scale_y: 1.0,
            spacing: 0.0,
            angle: 0.0,
            border_style: BorderStyle::Outline,
            outline: 2.0,
            shadow: 3.0,
            alignment: 2,
            margin_l: 20,
            margin_r: 20,
            margin_v: 20,
            encoding: 1,
        }
    }
}

impl Style {
    fn parse(format: &[String], values: &str, ssa: bool) -> Self {
        let mut style = Self::default();
        for (field, value) in format.iter().zip(values.split(',')) {
            let value = value.trim();
            let size = || float(value).max(0.0);
            let flag = || int(value) != 0;
            match field.as_str() {
                "name" => style.name = style_name(value).to_owned(),
                "fontname" => style.font_name = value.to_owned(),
                "fontsize" => style.font_size = size(),
                "primarycolour" => style.primary = Color::parse_style(value),
                "secondarycolour" => style.secondary = Color::parse_style(value),
                "outlinecolour" => style.outline_color = Color::parse_style(value),
                "backcolour" => style.shadow_color = Color::parse_style(value),
                "bold" => style.weight = weight(int(value)),
                "italic" => style.italic = flag(),
                "underline" => style.underline = flag(),
                "strikeout" => style.strike_out = flag(),
                "scalex" => style.scale_x = size() / 100.0,
                "scaley" => style.scale_y = size() / 100.0,
                "spacing" => style.spacing = float(value),
                "angle" => style.angle = float(value),
                "borderstyle" => {
                    style.border_style = match int(value) {
                        3 => BorderStyle::Box,
                        4 => BorderStyle::EventBox,
                        _ => BorderStyle::Outline,
                    }
                }
                "outline" => style.outline = size(),
                "shadow" => style.shadow = size(),
                "alignment" => {
                    style.alignment = match int(value) {
                        v if ssa && v != 0 => legacy_alignment(v),
                        v @ 1..=9 => v as u8,
                        _ => 2,
                    }
                }
                "marginl" => style.margin_l = int(value),
                "marginr" => style.margin_r = int(value),
                "marginv" => style.margin_v = int(value),
                "encoding" => style.encoding = int(value),
                _ => {}
            }
        }
        if ssa {
            // SSA has one colour for both, and its shadows are half transparent.
            style.outline_color = style.shadow_color;
            style.shadow_color.alpha = 128;
        }
        style
    }
}

impl Event {
    /// Reads one packet of a Matroska subtitle track, which holds everything
    /// about the event except its time. The times are in milliseconds.
    ///
    /// A player may see the same packet again after seeking.
    /// [`Event::read_order`] is unique in the track and tells them apart.
    /// Returns `None` if the packet has too few fields.
    pub fn from_matroska(data: &[u8], start: i64, duration: i64) -> Option<Self> {
        let text = String::from_utf8_lossy(data);
        let text = text.trim_end_matches(['\0', '\r', '\n']);
        let format = split_format(MATROSKA_FORMAT);
        if text.split(',').take(format.len()).count() < format.len() {
            return None;
        }
        Some(Self {
            start,
            end: start.saturating_add(duration.max(0)),
            ..Self::parse(&format, text).0
        })
    }

    /// Reads the fields, and says whether both times were readable.
    fn parse(format: &[String], values: &str) -> (Self, bool) {
        let mut event = Self::default();
        let (mut start, mut end) = (None, None);
        for (field, raw) in format.iter().zip(values.splitn(format.len(), ',')) {
            let value = raw.trim();
            match field.as_str() {
                "readorder" => event.read_order = int(value),
                "layer" => event.layer = int(value),
                "start" => start = parse_time(value),
                "end" => end = parse_time(value),
                "style" => event.style = value.to_owned(),
                "name" => event.name = value.to_owned(),
                "marginl" => event.margin_l = int(value),
                "marginr" => event.margin_r = int(value),
                "marginv" => event.margin_v = int(value),
                "effect" => event.effect_text = value.to_owned(),
                // Spaces around the text can be there on purpose.
                "text" => event.text = raw.to_owned(),
                _ => {}
            }
        }
        event.start = start.unwrap_or(0);
        event.end = end.unwrap_or(0);
        (event, start.is_some() && end.is_some())
    }

    /// The movement asked for by the `Effect` field, if there is one.
    pub fn effect(&self) -> Option<Effect> {
        let mut parts = self.effect_text.split(';').map(str::trim);
        let name = parts.next()?.to_ascii_lowercase();
        let mut next = || parts.next().map(int);
        match name.as_str() {
            "banner" => Some(Effect::Banner {
                delay: next()?.max(1),
                left_to_right: next().unwrap_or(0) != 0,
            }),
            "scroll up" | "scroll down" => {
                let (a, b) = (next()?, next()?);
                Some(Effect::Scroll {
                    up: name == "scroll up",
                    top: a.min(b),
                    bottom: a.max(b),
                    delay: next()?.max(1),
                })
            }
            _ => None,
        }
    }
}

/// Goes through a script line by line.
struct Parser {
    script: Script,
    section: Section,
    ssa: bool,
    style_format: Option<Vec<String>>,
    event_format: Option<Vec<String>>,
    file: Option<Decoder>,
}

impl Default for Parser {
    fn default() -> Self {
        Self {
            script: Script::default(),
            section: Section::Unknown,
            ssa: false,
            style_format: None,
            event_format: None,
            file: None,
        }
    }
}

impl Parser {
    fn line(&mut self, line: &str) -> Result<(), WarningKind> {
        let line = line.trim_start();
        let in_files = matches!(self.section, Section::Fonts | Section::Graphics);
        // Encoded data can look like the header of a section, but only like
        // one that nobody knows.
        if let Some(section) = Section::from_header(line)
            && !(in_files && section == Section::Unknown && is_data(line.trim_end()))
        {
            self.finish_file();
            self.section = section;
            if section == Section::Styles {
                self.ssa = !line.contains('+');
            }
            return Ok(());
        }
        if in_files {
            self.file_line(line);
            return Ok(());
        }
        if line.trim_end().is_empty() || line.starts_with([';', '!']) {
            return Ok(());
        }
        match self.section {
            Section::Unknown => Ok(()),
            Section::Info => self.info_line(line),
            Section::Styles => self.style_line(line),
            Section::Events => self.event_line(line),
            Section::Fonts | Section::Graphics => unreachable!("handled above"),
        }
    }

    fn info_line(&mut self, line: &str) -> Result<(), WarningKind> {
        let (key, value) = line.split_once(':').ok_or(WarningKind::UnknownLine)?;
        let (key, value) = (key.trim(), value.trim());
        if key.eq_ignore_ascii_case("ScriptType") {
            self.ssa = value.eq_ignore_ascii_case("v4.00");
        }
        let headers = &mut self.script.info.headers;
        headers.push((key.to_owned(), value.to_owned()));
        Ok(())
    }

    fn style_line(&mut self, line: &str) -> Result<(), WarningKind> {
        let (key, value) = keyword(line)?;
        match key.as_str() {
            "format" => {
                let format = split_format(value);
                if !format.iter().any(|field| field == "name") {
                    self.style_format = None;
                    return Err(WarningKind::BadFormat);
                }
                self.style_format = Some(format);
            }
            "style" => {
                let ssa = self.ssa;
                let format = self.style_format.get_or_insert_with(|| {
                    split_format(if ssa { SSA_STYLE_FORMAT } else { STYLE_FORMAT })
                });
                let style = Style::parse(format, value, ssa);
                self.script.styles.push(style);
            }
            _ => return Err(WarningKind::UnknownLine),
        }
        Ok(())
    }

    fn event_line(&mut self, line: &str) -> Result<(), WarningKind> {
        let (key, value) = keyword(line)?;
        match key.as_str() {
            "format" => {
                let format = split_format(value);
                if !["start", "end", "text"]
                    .iter()
                    .all(|needed| format.iter().any(|field| field == needed))
                {
                    self.event_format = None;
                    return Err(WarningKind::BadFormat);
                }
                self.event_format = Some(format);
            }
            "dialogue" | "comment" => {
                let ssa = self.ssa;
                let format = self.event_format.get_or_insert_with(|| {
                    split_format(if ssa { SSA_EVENT_FORMAT } else { EVENT_FORMAT })
                });
                let (mut event, timed) = Event::parse(format, value);
                if !timed {
                    return Err(WarningKind::BadTime);
                }
                event.comment = key == "comment";
                event.read_order = i32::try_from(self.script.events.len()).unwrap_or(i32::MAX);
                self.script.events.push(event);
            }
            // Known, but no renderer does anything with them.
            "picture" | "sound" | "movie" | "command" => {}
            _ => return Err(WarningKind::UnknownLine),
        }
        Ok(())
    }

    fn file_line(&mut self, line: &str) {
        let line = line.trim_end();
        let name = line
            .split_once(':')
            .filter(|(key, _)| matches!(*key, "fontname" | "filename"));
        if let Some((_, name)) = name {
            self.finish_file();
            self.file = Some(Decoder::new(name.trim()));
        } else if let Some(file) = &mut self.file {
            file.push_line(line);
        }
    }

    /// Stores what was collected when a file, a section or the script ends.
    fn finish_file(&mut self) {
        if let Some(file) = self.file.take() {
            let files = if self.section == Section::Fonts {
                &mut self.script.fonts
            } else {
                &mut self.script.graphics
            };
            files.push(file.finish());
        }
    }
}

/// Splits `Keyword: value`.
fn keyword(line: &str) -> Result<(String, &str), WarningKind> {
    let (key, value) = line.split_once(':').ok_or(WarningKind::UnknownLine)?;
    Ok((key.trim().to_ascii_lowercase(), value))
}

/// Splits a `Format` line into lowercase names with a single spelling each.
fn split_format(line: &str) -> Vec<String> {
    line.split(',')
        .map(|field| {
            let field = field.trim().to_ascii_lowercase();
            match field.as_str() {
                "actor" => "name".to_owned(),
                _ if field.ends_with("color") => field.replace("color", "colour"),
                _ => field,
            }
        })
        .collect()
}

/// A leading `*` comes from old versions of the original program, and
/// `Default` is the only name whose case does not matter.
fn style_name(name: &str) -> &str {
    let name = name.trim().trim_start_matches('*');
    if name.eq_ignore_ascii_case("Default") {
        "Default"
    } else {
        name
    }
}

/// Converts the value of a bold field or tag to a font weight.
pub(crate) fn weight(value: i32) -> u16 {
    match value {
        0 => 400,
        100..=1000 => value as u16,
        1001.. => 1000,
        _ => 700,
    }
}

/// Converts an alignment from SSA to the numeric keypad: the lowest two bits
/// are left, centre and right, 4 is the top and 8 the middle.
pub(crate) fn legacy_alignment(value: i32) -> u8 {
    let column = match value & 3 {
        // Not a real value. The original program shows it like 5.
        0 => return 7,
        column => column as u8,
    };
    match value & 12 {
        0 => column,
        4 => column + 6,
        _ => column + 3,
    }
}

/// Reads `h:mm:ss.cc` as milliseconds.
///
/// One or two decimals are hundredths of a second, as other renderers read
/// them. Three or more are taken as a decimal fraction.
fn parse_time(s: &str) -> Option<i64> {
    let (negative, s) = match s.strip_prefix('-') {
        Some(s) => (true, s),
        None => (false, s),
    };
    let mut parts = s.splitn(3, ':').map(str::trim);
    let (hours, minutes, seconds) = (parts.next()?, parts.next()?, parts.next()?);
    let (seconds, fraction) = seconds.split_once(['.', ':']).unwrap_or((seconds, ""));
    // Ten digits are far beyond any real time and cannot overflow below.
    let number = |s: &str| {
        let valid = (1..=10).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
        valid.then(|| s.parse::<i64>().ok()).flatten()
    };
    let millis = match fraction.len() {
        0 => 0,
        1 | 2 => number(fraction)? * 10,
        _ => number(fraction.get(..3)?)?,
    };
    let time = ((number(hours)? * 60 + number(minutes)?) * 60 + number(seconds)?) * 1000 + millis;
    Some(if negative { -time } else { time })
}

/// Splits at any kind of line ending.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n')
        .flat_map(|line| line.strip_suffix('\r').unwrap_or(line).split('\r'))
}

/// Converts to text, and says whether that worked without loss.
fn decode(data: &[u8]) -> (Cow<'_, str>, bool) {
    let utf16 = |data: &[u8], read: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| read([b[0], b[1]]))
            .collect();
        match String::from_utf16(&units) {
            Ok(text) => (Cow::Owned(text), data.len().is_multiple_of(2)),
            Err(_) => (Cow::Owned(String::from_utf16_lossy(&units)), false),
        }
    };
    match data {
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => {
            let text = String::from_utf8_lossy(data);
            let valid = matches!(text, Cow::Borrowed(_));
            (text, valid)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(parse_time("0:00:01.50"), Some(1500));
        assert_eq!(parse_time("1:02:03.04"), Some(3_723_040));
        assert_eq!(parse_time("100:00:00.00"), Some(360_000_000));
        assert_eq!(parse_time("0:00:01.5"), Some(1050));
        assert_eq!(parse_time("0:00:01.234"), Some(1234));
        assert_eq!(parse_time("0:00:01"), Some(1000));
        assert_eq!(parse_time("0:00:01:50"), Some(1500));
        assert_eq!(parse_time("-0:00:01.00"), Some(-1000));
        assert!(parse_time("9999999999:9999999999:9999999999.99").is_some());
        for bad in ["", "0:01", "a:00:00.00", "0:00:01.é", "0:00:01.x5", "::"] {
            assert_eq!(parse_time(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn alignments() {
        let converted = [1, 2, 3, 5, 6, 7, 9, 10, 11, 4, 8].map(legacy_alignment);
        assert_eq!(converted, [1, 2, 3, 7, 8, 9, 4, 5, 6, 7, 7]);
    }

    #[test]
    fn line_endings() {
        let all: Vec<_> = lines("a\r\nb\nc\rd\r\n").collect();
        assert_eq!(all, ["a", "b", "c", "d", ""]);
    }

    #[test]
    fn play_res() {
        let size = |x, y| {
            ScriptInfo {
                play_res_x: x,
                play_res_y: y,
                ..ScriptInfo::default()
            }
            .play_res()
        };
        assert_eq!(size(None, None), (384, 288));
        assert_eq!(size(Some(640), None), (640, 480));
        assert_eq!(size(None, Some(480)), (640, 480));
        assert_eq!(size(None, Some(1024)), (1280, 1024));
        assert_eq!(size(Some(1280), None), (1280, 1024));
        assert_eq!(size(Some(1920), Some(1080)), (1920, 1080));
        assert_eq!(size(Some(1), None), (1, 1));
        assert_eq!(size(None, Some(u32::MAX)), (u32::MAX, u32::MAX));
    }

    #[test]
    fn effects() {
        let effect = |s: &str| {
            Event {
                effect_text: s.to_owned(),
                ..Event::default()
            }
            .effect()
        };
        assert_eq!(
            effect("Banner;20;1"),
            Some(Effect::Banner {
                delay: 20,
                left_to_right: true
            })
        );
        assert_eq!(
            effect("Banner;0"),
            Some(Effect::Banner {
                delay: 1,
                left_to_right: false
            })
        );
        assert_eq!(
            effect("Scroll up;200;100;30"),
            Some(Effect::Scroll {
                up: true,
                top: 100,
                bottom: 200,
                delay: 30
            })
        );
        for none in ["", "Karaoke", "Banner", "Scroll down;1;2"] {
            assert_eq!(effect(none), None, "{none}");
        }
    }
}
