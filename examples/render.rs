//! Draws one moment of a script on grey and saves it as a picture:
//! `cargo run --release --example render file.ass 5000 1280 720 fonts/ out.ppm`

use std::error::Error;

use ass_tracer::{Renderer, Script};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [script, time, width, height, fonts, output] = &args[..] else {
        return Err("usage: render SCRIPT MILLISECONDS WIDTH HEIGHT FONTS OUTPUT.ppm".into());
    };
    let script = Script::parse(&std::fs::read(script)?);
    let mut renderer = Renderer::new(width.parse()?, height.parse()?);
    renderer.set_default_font("Liberation Sans");
    let mut files: Vec<_> = std::fs::read_dir(fonts)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    files.sort();
    for file in files {
        renderer.add_font(&std::fs::read(file)?);
    }
    renderer.add_script_fonts(&script);
    let frame = renderer.render(&script, time.parse()?);
    let mut picture = format!("P6\n{} {}\n255\n", frame.width, frame.height).into_bytes();
    for pixel in frame.pixels.as_chunks::<4>().0 {
        let behind = (128 * (255 - u32::from(pixel[3])) + 127) / 255;
        picture.extend(
            pixel[..3]
                .iter()
                .map(|c| (u32::from(*c) + behind).min(255) as u8),
        );
    }
    std::fs::write(output, picture)?;
    Ok(())
}
