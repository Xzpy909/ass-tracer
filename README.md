<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/ass-tracer-logo-dark.svg">
    <img src="assets/ass-tracer-logo-light.svg" alt="ass-tracer" width="480">
  </picture>
</p>

# ass-tracer

A library in Rust for ASS (Advanced SubStation Alpha) subtitles, with no dependencies and no unsafe code.

It reads subtitles and draws them as a picture to lay over the video:

- [x] Parser: styles, timings, override tags, drawings, embedded fonts, Matroska packets, older SSA files
- [x] Text with outlines, shadows and boxes, simple drawings, fades and movement
- [x] Its own reading of TrueType and OpenType fonts, with ligatures
- [x] `\t`, karaoke, rotation, slant, blur, clipping with a drawing, `Banner` and `Scroll`
- [x] Text that stays the same is not drawn again, and several events are drawn at the same time
- [x] Text from right to left, connected Arabic letters, accents in their places, kerning
- [ ] Vertical text, and scripts whose letters change places, such as Devanagari

## Use

```rust
use ass_tracer::{Renderer, Script};

let script = Script::parse(&std::fs::read("subtitles.ass")?);
let mut renderer = Renderer::new(1920, 1080);
renderer.add_script_fonts(&script);
renderer.add_font(&std::fs::read("fallback.ttf")?);
// Premultiplied RGBA for the moment 12.5 seconds into the video.
let frame = renderer.render(&script, 12_500);
```

Keep the renderer from frame to frame, because it remembers what it has drawn. `render_if_changed` returns `None` when the last picture is still right, so that the app does not have to upload it again.

Fonts are never loaded from the system: the app decides which ones to add.

For a subtitle track in a Matroska file, give `CodecPrivate` to `Script::parse` and each packet to `Event::from_matroska`.

To see what the parser makes of a file:

```
cargo run --example dump subtitles.ass
```

## Comparing with libass

libass (ISC license) is the reference for how subtitles should look. Its source was read to learn the rules it follows, but no code was copied. The two programs in `tools` print and draw a script with an installed libass, in the same format as the examples `fields` and `render`. Letters are up to a few pixels apart in long lines, because libass rounds their widths and this library does not.

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), whichever you prefer. The tables in `src/unicode/tables.rs` are made from data of the Unicode Character Database, which is under the [Unicode license](LICENSE-UNICODE).
