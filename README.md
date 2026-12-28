<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/ass-tracer-logo-dark.svg">
    <img src="assets/ass-tracer-logo-light.svg" alt="ass-tracer" width="480">
  </picture>
</p>

# ass-tracer

A library in Rust for ASS (Advanced SubStation Alpha) subtitles, with no dependencies and no unsafe code.

It reads subtitles and draws them as a picture to lay over the video. They look as in libass, and are drawn faster.

- **Files:** styles, timings, override tags, drawings, embedded fonts, Matroska packets, older SSA files, and files with the usual mistakes
- **Effects:** outlines, shadows, boxes, blur, rotation in all directions, slant, clipping with rectangles and drawings, movement, fades, `\t`, karaoke, `Banner` and `Scroll`
- **Fonts:** its own reading of TrueType and OpenType fonts, also of variable ones
- **Languages:** text from right to left, connected Arabic letters, scripts whose letters change places such as Devanagari, accents in their places, ligatures, kerning, vertical text
- **Players:** black bars, cropped videos, pixels that are not square, the colour matrix of the video, and wishes of viewers such as larger letters

## Use

```
cargo add ass-tracer
```

This needs Rust 1.88 or newer. The version in this repository comes with `cargo add --git https://github.com/Xzpy909/ass-tracer`.

```rust
use ass_tracer::{Renderer, Script};

let script = Script::parse(&std::fs::read("subtitles.ass")?);
let mut renderer = Renderer::new(1920, 1080);
renderer.add_script_fonts(&script);
renderer.add_font(&std::fs::read("fallback.ttf")?);

// For each picture of the video, here 12.5 seconds after its start:
if let Some(area) = renderer.update(&script, 12_500) {
    // Premultiplied RGBA. Only this area is different from the last time.
    let picture = renderer.picture();
}
```

Keep the renderer from picture to picture, because it remembers what it has drawn.

- `update` changes the picture from the last time, which is the fastest way to get a whole picture.
- `layers` returns masks with a place and a colour, for apps that paint with a graphics card. Most masks stay the same while something moves or fades, and have a number by which they are known, so each has to be uploaded only once.
- `render` makes a new picture each time.

Fonts are never loaded from the system: the app decides which ones to add, and `font_families` says what they are called. A letter that is missing in its font is taken from another one.

For a subtitle track in a Matroska file, give `CodecPrivate` to `Script::parse`. Then add what `Event::from_matroska` makes of each packet to `script.events`.

Players can say more about the video and its viewers, also while text is visible:

- `set_size` when the window changes
- `set_margins` if there are black bars, or if a part of the video is cut off
- `set_video_size` for the size at which the video is stored, and `set_color_space` for how it stores colours
- `set_overrides` for viewers who want other letters or colours, and to keep text above the controls of the player
- `set_limit` for how long the drawing of an event may take, so that a mistake in a script does not stop the video

Settings begin with their defaults. For example, this keeps text above controls that cover the lowest tenth of the picture:

```rust
let mut overrides = StyleOverrides::default();
overrides.raised = 0.1;
renderer.set_overrides(overrides);
```

`Margins`, `Style` and `Event` are made in the same way, so that new versions can add fields without breaking apps. For the same reason, a `match` on a `Tag` or a `WarningKind` needs a `_` arm.

The examples show what the parser makes of a file, draw one picture, and paint subtitles into a video with FFmpeg:

```
cargo run --example dump subtitles.ass
cargo run --release --example render subtitles.ass 12500 1920 1080 fonts/ picture.ppm
cargo run --release --example burn video.mkv subtitles.ass fonts/ output.mkv
```

## Speed

Milliseconds for a picture of 1920 by 1080 with a single thread, on average over two seconds of animation, all on one computer. libass 0.17.5 only finds out what there is to paint, so the first two columns are what can be compared. The other two are with painting it.

| | ass-tracer | libass | with painting | libass |
|---|---:|---:|---:|---:|
| Line that moves | 0.11 | 0.21 | 0.28 | 0.48 |
| Line that grows and turns | 0.69 | 1.10 | 1.11 | 1.81 |
| Large title that whirls | 0.66 | 0.99 | 1.35 | 2.17 |
| Blur that grows | 0.17 | 0.34 | 0.44 | 0.62 |
| Karaoke | 0.02 | 0.07 | 0.05 | 0.31 |
| 43 letters that dance | 0.50 | 0.78 | 0.80 | 1.25 |
| 200 particles | 0.10 | 0.28 | 0.43 | 0.64 |
| Sign that follows the camera | 1.87 | 2.64 | 2.41 | 3.48 |
| Script with 50,000 lines | 0.01 | 0.22 | 0.03 | 0.22 |

Several threads are used if there is enough to draw. `benches/speed.rs` has all scenes, and says how to run them.

## Comparing with libass

libass (ISC license) is the reference for how subtitles should look. Its source was read to learn the rules it follows, but no code was copied.

This is different for HarfBuzz, which libass uses to put letters together: large parts of `src/font/shape` are its code, rewritten in Rust, and the tables for old Arabic fonts are taken from it. [NOTICE](NOTICE) says which parts.

`tools/compare.sh` builds libass, draws the scripts in `tests/scripts` with both, says how much the pictures differ, and measures the speed. This happens on GitHub after each push. For other scripts there is the example `compare`.

A few things are different on purpose. Files with mistakes are understood more often, and letters are never replaced by empty boxes if any font has them.

What does not work:

- Fonts that only have a list of letters from before Unicode, such as Shift-JIS or Big5. Old symbol and Arabic fonts do work.
- Ligatures and kerning in the tables that only Apple uses, `morx` and `kerx`.
- Fonts that consist of images, such as those for coloured emoji.

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), whichever you prefer. The tables in `src/unicode/tables.rs` are made from data of the Unicode Character Database, which is under the [Unicode license](LICENSE-UNICODE). What comes from HarfBuzz is under [its license](LICENSE-HARFBUZZ), and data by Microsoft that came with it is under [the MIT license](LICENSE-MICROSOFT). [NOTICE](NOTICE) says which parts these are.
