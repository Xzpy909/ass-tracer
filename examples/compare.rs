//! Draws scripts with this library and with libass, and says how much the
//! pictures differ. A line `; Moments: 500 1500` in a script says when to look,
//! and one like `; Options: margins=0,60,0,60 usable` what the player does.
//!
//! ```text
//! cc -O2 tools/libass_render.c -o target/libass_render $(pkg-config --cflags --libs libass)
//! cargo run --release --example compare target/libass_render fonts/ tests/scripts/*
//! ```
//!
//! Pictures that differ in more than one percent of what is drawn are kept in
//! `target/compare`, libass on top, and make the program fail.

use std::error::Error;
use std::path::Path;
use std::process::{Command, ExitCode};

use ass_tracer::{BorderStyle, Color, Margins, Renderer, Rgb, Script, StyleOverrides};

/// The height of the pictures. The width follows from the script.
const HEIGHT: u32 = 720;

/// The share of different pixels that is still fine.
const LIMIT: f64 = 0.01;

fn main() -> Result<ExitCode, Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [libass, fonts, scripts @ ..] = &args[..] else {
        return Err("usage: compare LIBASS_RENDER FONTS SCRIPTS...".into());
    };
    let folder = Path::new("target/compare");
    std::fs::create_dir_all(folder)?;
    let mut fonts_data = Vec::new();
    for entry in std::fs::read_dir(fonts)? {
        fonts_data.push((entry?.path(), Vec::new()));
    }
    fonts_data.sort();
    for (path, data) in &mut fonts_data {
        *data = std::fs::read(path)?;
    }
    let mut failed = 0;
    for path in scripts {
        let name = Path::new(path).file_stem().unwrap_or_default();
        let name = name.to_string_lossy().into_owned();
        let data = std::fs::read(path)?;
        let text = String::from_utf8_lossy(&data);
        let words = |start: &str| -> Vec<&str> {
            let line = text.lines().find_map(|line| line.strip_prefix(start));
            line.unwrap_or_default().split_whitespace().collect()
        };
        let (moments, options) = (words("; Moments:"), words("; Options:"));
        let script = Script::parse(&data);
        let (x, y) = script.info.play_res();
        let width = (HEIGHT * x).div_ceil(y);

        let mut renderer = Renderer::new(width, HEIGHT);
        renderer.set_default_font("Liberation Sans");
        for (_, data) in &fonts_data {
            renderer.add_font(data);
        }
        renderer.add_script_fonts(&script);
        set_options(&mut renderer, &options)?;
        let output = folder.join(&name);
        let done = Command::new(libass)
            .args([path, &width.to_string(), &HEIGHT.to_string(), fonts])
            .arg(&output)
            .args(&moments)
            .arg("--")
            .args(&options)
            .status()?;
        if !done.success() {
            return Err(format!("{libass} cannot draw {path}").into());
        }
        for moment in moments {
            let file = folder.join(format!("{name}-{moment}.ppm"));
            let theirs = std::fs::read(&file)?;
            let theirs = &theirs[theirs.len() - (width * HEIGHT * 3) as usize..];
            let frame = renderer.render(&script, moment.parse()?);
            let ours: Vec<u8> = on_grey(&frame.pixels);
            let share = difference(theirs, &ours, width as usize);
            let bad = share > LIMIT;
            println!(
                "{:6.2} %  {name} {moment}{}",
                share * 100.0,
                if bad { "  <- different" } else { "" }
            );
            if bad {
                failed += 1;
                let mut both = format!("P6\n{width} {}\n255\n", 2 * HEIGHT).into_bytes();
                both.extend(theirs);
                both.extend(&ours);
                std::fs::write(&file, both)?;
            } else {
                std::fs::remove_file(&file)?;
            }
        }
    }
    println!("{failed} different");
    Ok(if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Does what tools/libass_render.c does.
fn set_options(renderer: &mut Renderer, options: &[&str]) -> Result<(), Box<dyn Error>> {
    let mut margins = Margins::default();
    let mut overrides = StyleOverrides::default();
    for option in options {
        let (name, value) = option.split_once('=').unwrap_or((option, ""));
        match name {
            "margins" => {
                let sides: Vec<i32> = value.split(',').map(str::parse).collect::<Result<_, _>>()?;
                let [left, top, right, bottom] = sides[..] else {
                    return Err("there are four margins".into());
                };
                margins.left = left;
                margins.top = top;
                margins.right = right;
                margins.bottom = bottom;
            }
            "video" => {
                let (width, height) = value.split_once(',').ok_or("a video has two sizes")?;
                renderer.set_video_size(width.parse()?, height.parse()?);
            }
            "usable" => margins.usable = true,
            "size" => overrides.size = value.parse()?,
            "raised" => overrides.raised = value.parse()?,
            "style" => {
                let color = |r, g, b, alpha| {
                    Some(Color {
                        rgb: Rgb { r, g, b },
                        alpha,
                    })
                };
                overrides.font_name = Some("TeXGyreTermes".into());
                overrides.font_size = Some(24.0);
                overrides.primary = color(255, 255, 0, 0);
                overrides.secondary = color(0, 255, 255, 0);
                overrides.outline_color = color(0, 0, 128, 0);
                overrides.shadow_color = color(64, 0, 64, 128);
                overrides.weight = Some(700);
                overrides.italic = Some(true);
                overrides.underline = Some(true);
                overrides.strike_out = Some(false);
                overrides.scale_x = Some(1.1);
                overrides.scale_y = Some(0.9);
                overrides.spacing = Some(1.0);
                overrides.border_style = Some(BorderStyle::Outline);
                overrides.outline = Some(3.0);
                overrides.shadow = Some(2.0);
                overrides.alignment = Some(1);
                overrides.margin_l = Some(40);
                overrides.margin_r = Some(20);
                overrides.margin_v = Some(30);
            }
            _ => return Err(format!("unknown option {option}").into()),
        }
    }
    renderer.set_margins(margins);
    renderer.set_overrides(overrides);
    Ok(())
}

/// What the picture looks like in front of grey, without alpha.
fn on_grey(pixels: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(pixels.len() / 4 * 3);
    for pixel in pixels.as_chunks::<4>().0 {
        let behind = (128 * (255 - u32::from(pixel[3])) + 127) / 255;
        let mix = |c: &u8| (u32::from(*c) + behind).min(255) as u8;
        result.extend(pixel[..3].iter().map(mix));
    }
    result
}

/// The number of pixels that differ, compared to those that are not grey.
///
/// Edges can be off by a part of a pixel. So a pixel only counts if it is
/// unlike all of its neighbours in the other picture.
fn difference(a: &[u8], b: &[u8], width: usize) -> f64 {
    let tolerance = 40;
    let height = a.len() / 3 / width;
    let unlike = |a: &[u8], b: &[u8], x: usize, y: usize| {
        (0..3).any(|channel| {
            let at = |x: usize, y: usize| i32::from(b[(y * width + x) * 3 + channel]);
            let (mut low, mut high) = (255, 0);
            for y in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for x in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    low = low.min(at(x, y));
                    high = high.max(at(x, y));
                }
            }
            let own = i32::from(a[(y * width + x) * 3 + channel]);
            own < low - tolerance || own > high + tolerance
        })
    };
    let (mut different, mut drawn) = (0, 0);
    for y in 0..height {
        for x in 0..width {
            let at = (y * width + x) * 3;
            let (one, other) = (&a[at..at + 3], &b[at..at + 3]);
            if one != [128; 3] || other != [128; 3] {
                drawn += 1;
            }
            if one != other && (unlike(a, b, x, y) || unlike(b, a, x, y)) {
                different += 1;
            }
        }
    }
    f64::from(different) / f64::from(drawn.max(1))
}
