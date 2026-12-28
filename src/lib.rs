//! Reading and drawing ASS (Advanced SubStation Alpha) and older SSA subtitles.
//!
//! [`Script::parse`] reads a whole file, or the header that Matroska stores
//! for a subtitle track. [`Event::from_matroska`] reads one Matroska packet.
//! [`parse_text`] splits the text of an event into plain text, line breaks,
//! override tags and drawings. [`Renderer`] draws the events of a moment.
//!
//! Subtitles found in the wild are often a little broken, so nothing here
//! fails: what cannot be understood is skipped, and [`Script::warnings`] says
//! which lines were affected.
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
