//! Reading and drawing ASS (Advanced SubStation Alpha) and older SSA subtitles.
//!
//! [`Script::parse`] reads a whole file, or the header that Matroska stores
//! for a subtitle track. [`Event::from_matroska`] reads one Matroska packet.
//! [`Renderer`] draws the events of a moment:
//!
//! ```no_run
//! use ass_tracer::{Renderer, Script};
//!
//! let script = Script::parse(&std::fs::read("subtitles.ass")?);
//! let mut renderer = Renderer::new(1920, 1080);
//! renderer.add_script_fonts(&script);
//! renderer.add_font(&std::fs::read("fallback.ttf")?);
//!
//! // 12.5 seconds into the video. There is nothing to do if it looks the same
//! // as before.
//! if let Some(area) = renderer.update(&script, 12_500) {
//!     let picture = renderer.picture();
//!     println!("{} rows of {} are new", area.height, picture.height);
//! }
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! Subtitles found in the wild are often a little broken, so nothing here
//! fails: what cannot be understood is skipped, and [`Script::warnings`] says
//! which lines were affected.
//!
//! [`parse_text`] splits the text of an event into plain text, line breaks,
//! override tags and drawings, for those who want to know what is in it:
//!
//! ```
//! use ass_tracer::{Script, Tag, TextItem, parse_text};
//!
//! let script = Script::parse(
//!     b"[Events]\nDialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,{\\an8}Hello\n",
//! );
//! let event = &script.events[0];
//! assert_eq!((event.start, event.end), (1000, 2500));
//! assert_eq!(
//!     parse_text(&event.text),
//!     [TextItem::Tag(Tag::Alignment(Some(8))), TextItem::Text("Hello")],
//! );
//! ```
//!
//! # What can be added later
//!
//! New versions can add tags, warnings and settings without breaking apps.
//! That is why the compiler asks for a `_` arm when you `match` on types such
//! as [`Tag`], and why types such as [`StyleOverrides`], [`Margins`], [`Event`]
//! and [`Style`] cannot be written out field by field. Make one with `default()`
//! and change its fields:
//!
//! ```
//! use ass_tracer::StyleOverrides;
//!
//! let mut overrides = StyleOverrides::default();
//! overrides.raised = 0.1;
//! ```

mod blur;
mod buffer;
mod color;
mod drawing;
mod embedded;
mod events;
mod font;
mod number;
mod path;
mod raster;
mod render;
mod script;
mod tags;
mod unicode;

pub use color::{Color, ColorMatrix, ColorSpace, Rgb};
pub use drawing::{DrawCommand, Point, parse_drawing};
pub use embedded::EmbeddedFile;
pub use events::Events;
pub use render::{Frame, Layer, Margins, Mask, Rect, Renderer, StyleOverrides};
pub use script::{
    BorderStyle, Effect, Event, Script, ScriptInfo, Style, Warning, WarningKind, WrapStyle,
};
pub use tags::{Axis, ClipShape, FontSize, KaraokeKind, Paint, Tag, TextItem, parse_text};
