//! What the tests for drawing have in common: a font made for them, and ways to
//! look at pictures.

// Not every file with tests needs all of it.
#![allow(dead_code)]

use ass_tracer::{Frame, Renderer, Script};

/// Builds a font in which every letter is a block 800 wide and 700 high, 100
/// away from the left, on a grid of 1000. Lines reach from 800 above the
/// baseline to 200 below it, so a font size of 10 gives blocks of 8 by 7.
pub fn font(family: &str) -> Vec<u8> {
    font_with(family, None)
}

pub fn words(values: &[i16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// The same with another table.
pub fn font_with(family: &str, extra: Option<(&'static [u8; 4], Vec<u8>)>) -> Vec<u8> {
    let mut head = vec![0; 54];
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[36..44].copy_from_slice(&words(&[0, -200, 1000, 800]));
    let mut hhea = vec![0; 36];
    hhea[4..8].copy_from_slice(&words(&[800, -200]));
    hhea[34..36].copy_from_slice(&2u16.to_be_bytes());
    let maxp = words(&[0, 0, 2]);
    let hmtx = words(&[1000, 0, 1000, 100]);

    // One contour with four points, all of them two bytes per coordinate.
    let mut glyf = words(&[1, 100, 0, 900, 700, 3, 0]);
    glyf.extend([1; 4]);
    glyf.extend(words(&[100, 0, 800, 0, 0, 700, 0, -700]));
    // Glyph 0 is empty.
    let loca = words(&[0, 0, (glyf.len() / 2) as i16]);

    // All letters of ASCII have the same glyph, and so has one of Japanese.
    let mut cmap = words(&[0, 1, 3, 10, 0, 12, 13, 0, 0, 40, 0, 0, 0, 2]);
    cmap.extend(words(&[0, 0x21, 0, 0x7e, 0, 1, 0, 0x3042, 0, 0x3042, 0, 1]));

    let name: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let mut names = words(&[0, 1, 18, 3, 1, 0x409, 1, name.len() as i16, 0]);
    names.extend(name);

    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
        (b"name", names),
    ];
    tables.extend(extra);
    let mut directory = words(&[1, 0, tables.len() as i16, 0, 0, 0]);
    let mut body = Vec::new();
    let start = 12 + 16 * tables.len();
    for (tag, table) in tables {
        directory.extend(tag);
        directory.extend([0; 4]);
        directory.extend(((start + body.len()) as u32).to_be_bytes());
        directory.extend((table.len() as u32).to_be_bytes());
        body.extend(table);
    }
    directory.extend(body);
    directory
}

/// A script in which one unit is one pixel, on a screen of 200 by 100.
pub fn script(style: &str, events: &[&str]) -> Script {
    let mut text = format!(
        "[Script Info]\nPlayResX: 200\nPlayResY: 100\nScaledBorderAndShadow: yes\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, OutlineColour, BackColour, Bold, \
         BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV\n\
         Style: Default,Blocks,10,&H00FFFFFF,&H000000FF,&H0000FF00,0,{style}\n[Events]\n"
    );
    for event in events {
        text += &format!("Dialogue: 0,0:00:00.00,0:00:10.00,Default,,0,0,0,,{event}\n");
    }
    Script::parse(text.as_bytes())
}

pub const PLAIN: &str = "1,0,0,7,10,10,10";

pub fn renderer() -> Renderer {
    let mut renderer = Renderer::new(200, 100);
    assert_eq!(renderer.add_font(&font("Blocks")), 1);
    renderer
}

pub fn render(style: &str, events: &[&str]) -> Frame {
    renderer().render(&script(style, events), 5000)
}

pub fn pixel(frame: &Frame, x: u32, y: u32) -> [u8; 4] {
    let start = (y * frame.width + x) as usize * 4;
    frame.pixels[start..start + 4].try_into().unwrap()
}

/// The left, top, right and bottom edge of everything of one colour.
pub fn bounds(frame: &Frame, color: [u8; 4]) -> Option<[u32; 4]> {
    let all = (0..frame.height).flat_map(|y| (0..frame.width).map(move |x| (x, y)));
    all.filter(|(x, y)| pixel(frame, *x, *y) == color)
        .fold(None, |bounds, (x, y)| {
            let [x0, y0, x1, y1] = bounds.unwrap_or([x, y, x, y]);
            Some([x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1)])
        })
}

pub const WHITE: [u8; 4] = [255; 4];
pub const RED: [u8; 4] = [255, 0, 0, 255];
pub const GREEN: [u8; 4] = [0, 255, 0, 255];

/// The bounds of everything that is not empty.
pub fn ink(frame: &Frame) -> [u32; 4] {
    let mut all = frame.clone();
    for pixel in all.pixels.as_chunks_mut::<4>().0 {
        *pixel = [if pixel[3] > 100 { 255 } else { 0 }; 4];
    }
    bounds(&all, WHITE).unwrap()
}
