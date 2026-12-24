<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/ass-tracer-logo-dark.svg">
    <img src="assets/ass-tracer-logo-light.svg" alt="ass-tracer" width="480">
  </picture>
</p>

# ass-tracer

A library in Rust for ASS (Advanced SubStation Alpha) subtitles, with no dependencies and no unsafe code.

It can read subtitles, but not draw them yet:

- [x] Parser: styles, timings, override tags, drawings, embedded fonts, Matroska packets, older SSA files
- [ ] Text with outlines and shadows, with its own font loading and text shaping
- [ ] Animated effects: fades, movement, `\t`, karaoke

## Use

```rust
use ass_tracer::{Script, parse_text};

let script = Script::parse(&std::fs::read("subtitles.ass")?);
for event in script.events.iter().filter(|event| !event.comment) {
    let style = script.style(&event.style);
    println!("{} ms, {}: {:?}", event.start, style.font_name, parse_text(&event.text));
}
```

For a subtitle track in a Matroska file, give `CodecPrivate` to `Script::parse` and each packet to `Event::from_matroska`.

To see what the parser makes of a file:

```
cargo run --example dump subtitles.ass
```

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), whichever you prefer.
