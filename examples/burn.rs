//! Paints subtitles into the pictures of a video. FFmpeg has to be installed,
//! because it reads and writes the video.
//!
//! ```text
//! cargo run --release --example burn video.mkv subtitles.ass fonts/ output.mkv
//! ```
//!
//! What comes after the fonts is for FFmpeg, for example
//! `-c:v libx264 -crf 16 output.mkv`.

use std::error::Error;
use std::io::{ErrorKind, Read, Write};
use std::process::{Command, Stdio};

use ass_tracer::{Renderer, Script};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [video, script, fonts, output @ ..] = &args[..] else {
        return Err("usage: burn VIDEO SCRIPT FONTS OUTPUT".into());
    };
    let facts = Facts::of(video)?;
    let size = format!("{}x{}", facts.width, facts.height);

    let script = Script::parse(&std::fs::read(script)?);
    let mut renderer = Renderer::new(facts.width, facts.height);
    renderer.set_video_size(facts.width, facts.height);
    renderer.add_script_fonts(&script);
    for entry in std::fs::read_dir(fonts)? {
        renderer.add_font(&std::fs::read(entry?.path())?);
    }

    let raw = ["-f", "rawvideo", "-pix_fmt", "rgb24"];
    let mut reader = Command::new("ffmpeg")
        .args(["-v", "error", "-i", video, "-map", "0:v:0", "-vf"])
        .arg(format!("fps={}:start_time=0", facts.rate))
        .args(raw)
        .arg("-")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut writer = Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(raw)
        .args(["-s", &size, "-r", &facts.rate, "-i", "-", "-i", video])
        .args(["-map", "0:v", "-map", "1:a?", "-c:a", "copy"])
        .args(output)
        .stdin(Stdio::piped())
        .spawn()?;
    let mut input = reader.stdout.take().ok_or("no pictures")?;
    let mut result = writer.stdin.take().ok_or("no place for pictures")?;

    let mut pixels = vec![0; facts.width as usize * facts.height as usize * 3];
    for number in 0.. {
        match input.read_exact(&mut pixels) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => break,
            Err(error) => return Err(error.into()),
        }
        renderer.update(&script, facts.time(number));
        paint(&renderer.picture().pixels, &mut pixels);
        result.write_all(&pixels)?;
    }
    drop(result);
    if reader.wait()?.success() && writer.wait()?.success() {
        Ok(())
    } else {
        Err("FFmpeg did not get to the end".into())
    }
}

/// What has to be known about a video.
struct Facts {
    width: u32,
    height: u32,
    /// Pictures per second, as a fraction.
    rate: String,
    parts: (i64, i64),
}

impl Facts {
    fn of(video: &str) -> Result<Self, Box<dyn Error>> {
        let answer = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
            .args(["stream=width,height,r_frame_rate", "-of", "csv=p=0", video])
            .output()?;
        let answer = String::from_utf8(answer.stdout)?;
        let mut fields = answer.trim().split(',');
        let mut next = || fields.next().ok_or("this is not a video");
        let (width, height, rate) = (next()?.parse()?, next()?.parse()?, next()?);
        let (pictures, seconds) = rate.split_once('/').ok_or("no speed")?;
        Ok(Self {
            width,
            height,
            rate: rate.to_owned(),
            parts: (pictures.parse()?, seconds.parse()?),
        })
    }

    /// The moment in milliseconds at which a picture is shown.
    fn time(&self, number: i64) -> i64 {
        number * 1000 * self.parts.1 / self.parts.0
    }
}

/// Lays a picture of subtitles over one of the video.
fn paint(subtitles: &[u8], video: &mut [u8]) {
    let above = subtitles.as_chunks::<4>().0;
    let below = video.as_chunks_mut::<3>().0;
    for (above, below) in above.iter().zip(below) {
        let [colors @ .., alpha] = above;
        if *alpha > 0 {
            for (above, below) in colors.iter().zip(below) {
                let rest = u32::from(*below) * (255 - u32::from(*alpha));
                *below = above + ((rest + 127) / 255) as u8;
            }
        }
    }
}
