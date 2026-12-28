//! Measures how long moving, fading and turning text takes at 1920 by 1080,
//! and compares it with libass if there is a program for that.
//!
//! ```text
//! cc -O3 tools/libass_speed.c -o target/libass_speed $(pkg-config --cflags --libs libass)
//! cargo bench --bench speed -- fonts/ target/libass_speed
//! ```
//!
//! The folder has to contain the font Liberation Sans. All times are
//! milliseconds for one picture, on average over two seconds with 24 pictures
//! each. "layers" is the time until everything is known that has to be painted,
//! which is what libass does. "picture" is with painting it.

use std::error::Error;
use std::fmt::Write;
use std::hint::black_box;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use ass_tracer::{Renderer, Script};

const HEAD: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080
LayoutResX: 1920
LayoutResY: 1080
ScaledBorderAndShadow: yes

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, \
BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Liberation Sans,72,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,\
0,0,0,0,100,100,0,0,1,4,3,2,40,40,40,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
";

const LINE: &str = "The Whiplash of Moonforge answered Calypso at dawn";

const PICTURES: i64 = 48;

/// Each scene is measured this often, and the best time counts.
const ROUNDS: usize = 3;

fn main() -> Result<(), Box<dyn Error>> {
    // Cargo adds a flag of its own.
    let args = std::env::args()
        .skip(1)
        .filter(|arg| !arg.starts_with("--"));
    let args: Vec<String> = args.collect();
    let (fonts, libass) = match &args[..] {
        [fonts] => (fonts, None),
        [fonts, libass] => (fonts, Some(libass)),
        _ => return Err("usage: speed FONTS [LIBASS_SPEED]".into()),
    };
    let mut data = Vec::new();
    for entry in std::fs::read_dir(fonts)? {
        data.push(std::fs::read(entry?.path())?);
    }

    let folder = Path::new("target/speed");
    std::fs::create_dir_all(folder)?;
    println!("{:16} {:>8} {:>8}", "", "layers", "picture");
    let mut sums = [0.0; 4];
    for (name, events) in scenes() {
        let text = format!("{HEAD}{events}");
        let script = Script::parse(text.as_bytes());
        let layers = measure(&script, &data, |renderer, time| {
            black_box(renderer.layers(&script, time));
        });
        let picture = measure(&script, &data, |renderer, time| {
            black_box(renderer.update(&script, time));
        });
        print!("{name:16} {layers:8.3} {picture:8.3}");
        sums[0] += layers;
        sums[1] += picture;
        if let Some(libass) = libass {
            let path = folder.join(name).with_extension("ass");
            std::fs::write(&path, text)?;
            let output = Command::new(libass).arg(&path).arg(fonts).output()?;
            let output = String::from_utf8_lossy(&output.stdout);
            let times: Vec<f64> = output.split_whitespace().flat_map(str::parse).collect();
            let [layers, picture] = times[..] else {
                return Err(format!("{libass} cannot draw {}", path.display()).into());
            };
            print!("   libass: {layers:8.3} {picture:8.3}");
            sums[2] += layers;
            sums[3] += picture;
        }
        println!();
    }
    print!("{:16} {:8.3} {:8.3}", "all together", sums[0], sums[1]);
    if libass.is_some() {
        print!("   libass: {:8.3} {:8.3}", sums[2], sums[3]);
    }
    println!();
    Ok(())
}

/// The average number of milliseconds for a picture, with a single thread.
fn measure(script: &Script, fonts: &[Vec<u8>], draw: impl Fn(&mut Renderer, i64)) -> f64 {
    let round = || {
        let mut renderer = Renderer::new(1920, 1080);
        renderer.set_threads(1);
        for data in fonts {
            renderer.add_font(data);
        }
        renderer.add_script_fonts(script);
        let start = Instant::now();
        for i in 0..PICTURES {
            draw(&mut renderer, i * 1000 / 24);
        }
        start.elapsed().as_secs_f64() * 1000.0 / PICTURES as f64
    };
    (0..ROUNDS).map(|_| round()).fold(f64::INFINITY, f64::min)
}

fn event(text: &str) -> String {
    format!("Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,{text}\n")
}

/// The names of all scenes with their events.
fn scenes() -> Vec<(&'static str, String)> {
    let mut state = 4u64;
    let mut random = |from: i64, to: i64| {
        state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
        from + ((state >> 33) as i64) % (to - from)
    };
    let one = |tags: &str| event(&format!("{{{tags}}}{LINE}"));

    let words = LINE.split(' ');
    let karaoke: String = words.map(|word| format!("{{\\kf25}}{word} ")).collect();
    let mut moving = String::new();
    for i in 0..30 {
        let [x0, y0, x1, y1] = [1700, 1000, 1700, 1000].map(|end| random(100, end));
        let text = format!("{{\\move({x0},{y0},{x1},{y1})\\fs48}}Moonforge {i}");
        moving += &event(&text);
    }
    let mut letters = String::new();
    for (i, c) in LINE.char_indices().filter(|(_, c)| *c != ' ') {
        let (x, start) = (140 + 36 * i, 30 * i);
        let (middle, end) = (start + 400, start + 800);
        let text = format!(
            "{{\\an5\\pos({x},500)\\blur3\
             \\t({start},{middle},\\fscx160\\fscy160\\frz360\\1c&H00FFFF&)\
             \\t({middle},{end},\\fscx100\\fscy100)}}{c}"
        );
        letters += &event(&text);
    }
    let mut particles = String::new();
    for _ in 0..200 {
        let (x, y, to) = (random(0, 1900), random(0, 1000), random(-300, 300));
        let (to_x, to_y) = (x + to, y - 200);
        let text = format!(
            "{{\\an5\\move({x},{y},{to_x},{to_y})\\bord0\\shad0\\blur2\\fad(200,400)\\p1}}\
             m 0 0 b 10 -10 20 -10 30 0 b 20 10 10 10 0 0"
        );
        particles += &event(&text);
    }
    let mut stripes = String::new();
    for i in 0..60 {
        let (blue, top) = (4 * i, 440 + 4 * i);
        let bottom = top + 4;
        let text = format!(
            "{{\\an5\\pos(960,540)\\t(\\frz10)\\bord0\\shad0\\fs140\
             \\1c&H{blue:02X}80FF&\\clip(0,{top},1920,{bottom})}}Calypso Moonforge"
        );
        stripes += &event(&text);
    }
    let title = "\\an5\\pos(960,540)\\fs500\\bord12\\t(\\fscx20\\fscy20\\frz400)";
    let clip = "\\an5\\pos(960,540)\\t(\\fscx120)\\fs140\
                \\clip(m 300 300 b 800 100 1200 900 1600 500 l 1600 800 300 800)";
    let mut many = event(LINE);
    for i in 0..50_000 {
        let seconds = 5 + i / 20;
        let time = |seconds: i32| {
            let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
            format!("{hours}:{minutes:02}:{:02}.{:02}", seconds % 60, i % 20 * 5)
        };
        let (start, end) = (time(seconds), time(seconds + 1));
        let _ = writeln!(many, "Dialogue: 0,{start},{end},Default,,0,0,0,,line {i}");
    }

    // Signs in a video are followed with new lines for each picture.
    let mut sign = String::new();
    for i in 0..PICTURES {
        let time = |i: i64| {
            let hundredths = (i * 100 + 12) / 24;
            format!("0:00:{:02}.{:02}", hundredths / 100, hundredths % 100)
        };
        let (start, end) = (time(i), time(i + 1));
        let (x, y) = (700.0 + 7.3 * i as f64, 600.0 - 4.1 * i as f64);
        let (size, turn) = (100.0 + 1.7 * i as f64, 0.4 * i as f64);
        for (layer, look) in ["\\bord6\\blur4\\3c&H402080&", "\\bord0\\blur0.6"]
            .iter()
            .enumerate()
        {
            for (row, text) in ["Calypso", "Fine tools and moonlight", "Open day and night"]
                .iter()
                .enumerate()
            {
                let y = y + (90 * row) as f64;
                let _ = writeln!(
                    sign,
                    "Dialogue: {layer},{start},{end},Default,,0,0,0,,{{\\an5\\pos({x:.2},{y:.2})\
                     \\fscx{size:.1}\\fscy{size:.1}\\frz{turn:.2}\\fry{turn:.2}\\shad0{look}}}{text}"
                );
            }
        }
    }

    vec![
        ("still", event(LINE)),
        ("fade", one("\\fad(1000,1000)")),
        ("move", one("\\move(700,900,1200,300)")),
        (
            "grow and turn",
            one("\\pos(960,540)\\t(\\fscx130\\fscy130\\frz20)"),
        ),
        (
            "slow growth",
            one("\\an5\\pos(960,540)\\t(\\fscx102\\fscy102)"),
        ),
        ("whirling title", event(&format!("{{{title}}}Moonforge"))),
        ("blur", one("\\pos(960,540)\\blur0\\t(\\blur12)")),
        ("strong blur", one("\\pos(960,540)\\t(\\blur60)")),
        ("wide outline", one("\\pos(960,540)\\t(\\bord300)")),
        ("karaoke", event(&karaoke)),
        ("moving lines", moving),
        ("dancing letters", letters),
        ("particles", particles),
        ("stripes", stripes),
        ("clip", event(&format!("{{{clip}}}Calypso Moonforge"))),
        ("sign", sign),
        ("50,000 events", many),
    ]
}
