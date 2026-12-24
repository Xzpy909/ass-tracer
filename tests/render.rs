//! Drawing through the public interface, with a font made for these tests.

use ass_tracer::{Frame, Renderer, Script};

/// Builds a font in which every letter is a block 800 wide and 700 high, 100
/// away from the left, on a grid of 1000. Lines reach from 800 above the
/// baseline to 200 below it, so a font size of 10 gives blocks of 8 by 7.
fn font(family: &str) -> Vec<u8> {
    let words =
        |values: &[i16]| -> Vec<u8> { values.iter().flat_map(|v| v.to_be_bytes()).collect() };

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

    let mut cmap = words(&[0, 1, 1, 0, 0, 12, 0, 262, 0]);
    cmap.extend((0..=255u8).map(|c| u8::from(c.is_ascii_graphic())));

    let name: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let mut names = words(&[0, 1, 18, 3, 1, 0x409, 1, name.len() as i16, 0]);
    names.extend(name);

    let tables: [(&[u8; 4], Vec<u8>); 8] = [
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
        (b"name", names),
    ];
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
fn script(style: &str, events: &[&str]) -> Script {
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

const PLAIN: &str = "1,0,0,7,10,10,10";

fn renderer() -> Renderer {
    let mut renderer = Renderer::new(200, 100);
    assert_eq!(renderer.add_font(&font("Blocks")), 1);
    renderer
}

fn render(style: &str, events: &[&str]) -> Frame {
    renderer().render(&script(style, events), 5000)
}

fn pixel(frame: &Frame, x: u32, y: u32) -> [u8; 4] {
    let start = (y * frame.width + x) as usize * 4;
    frame.pixels[start..start + 4].try_into().unwrap()
}

/// The left, top, right and bottom edge of everything of one colour.
fn bounds(frame: &Frame, color: [u8; 4]) -> Option<[u32; 4]> {
    let all = (0..frame.height).flat_map(|y| (0..frame.width).map(move |x| (x, y)));
    all.filter(|(x, y)| pixel(frame, *x, *y) == color)
        .fold(None, |bounds, (x, y)| {
            let [x0, y0, x1, y1] = bounds.unwrap_or([x, y, x, y]);
            Some([x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1)])
        })
}

const WHITE: [u8; 4] = [255; 4];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];

#[test]
fn a_letter_is_where_it_should_be() {
    // The line starts at 10, the baseline is at 18.
    let frame = render(PLAIN, &["a"]);
    assert_eq!(bounds(&frame, WHITE), Some([11, 11, 19, 18]));
    let visible = frame.pixels.chunks(4).filter(|p| p[3] != 0).count();
    assert_eq!(visible, 8 * 7);
}

#[test]
fn alignment() {
    let place = |tag: &str| bounds(&render(PLAIN, &[&format!("{{{tag}}}aa")]), WHITE).unwrap();
    assert_eq!(place(r"\an7"), [11, 11, 29, 18]);
    assert_eq!(place(r"\an5"), [91, 46, 109, 53]);
    assert_eq!(place(r"\an3"), [171, 81, 189, 88]);
    assert_eq!(place(r"\an2\pos(50,60)"), [41, 51, 59, 58]);
    assert_eq!(place(r"\an7\move(0,0,100,50)"), [51, 26, 69, 33]);
}

#[test]
fn outline_and_shadow() {
    let frame = render("1,2,3,7,10,10,10", &["a"]);
    assert_eq!(bounds(&frame, WHITE), Some([11, 11, 19, 18]));
    // The outline is behind the letter, and the shadow behind both.
    assert_eq!(bounds(&frame, RED), Some([9, 9, 21, 20]));
    assert_eq!(bounds(&frame, GREEN).map(|b| [b[2], b[3]]), Some([24, 23]));
    // Corners are round.
    assert!(pixel(&frame, 9, 9)[3] < 128);
}

#[test]
fn see_through_letters_do_not_show_the_outline() {
    let frame = render("1,2,0,7,10,10,10", &[r"{\1a&HFF&}a"]);
    assert_eq!(pixel(&frame, 15, 14), [0; 4]);
    assert_eq!(pixel(&frame, 15, 10), RED);
}

#[test]
fn boxes() {
    let frame = render("3,2,0,7,10,10,10", &["ab"]);
    assert_eq!(bounds(&frame, RED), Some([8, 8, 32, 22]));
}

#[test]
fn lines() {
    let frame = render(PLAIN, &[r"a\Naa"]);
    assert_eq!(bounds(&frame, WHITE), Some([11, 11, 29, 28]));
    // 180 pixels have room for 18 letters. The words are shared out evenly.
    let long = "aaaaa aaaaa aaaaa aaaaa";
    let even = render(PLAIN, &[long]);
    assert_eq!(bounds(&even, WHITE), Some([11, 11, 119, 28]));
    let greedy = render(PLAIN, &[&format!(r"{{\q1}}{long}")]);
    assert_eq!(bounds(&greedy, WHITE), Some([11, 11, 179, 28]));
    let single = render(PLAIN, &[&format!(r"{{\q2}}{long}")]);
    assert_eq!(bounds(&single, WHITE), Some([11, 11, 199, 18]));
}

#[test]
fn clips() {
    let inside = render(PLAIN, &[r"{\clip(13,0,16,100)}a"]);
    assert_eq!(bounds(&inside, WHITE), Some([13, 11, 16, 18]));
    let outside = render(PLAIN, &[r"{\iclip(13,0,16,100)}a"]);
    assert_eq!(pixel(&outside, 12, 14), WHITE);
    assert_eq!(pixel(&outside, 14, 14), [0; 4]);
    assert_eq!(pixel(&outside, 16, 14), WHITE);
}

#[test]
fn drawings() {
    let frame = render(PLAIN, &[r"{\pos(50,20)\p1}m 0 0 l 30 0 30 20 0 20{\p0}a"]);
    assert_eq!(bounds(&frame, WHITE), Some([50, 20, 89, 40]));
}

#[test]
fn fades() {
    let frame = render(PLAIN, &[r"{\fad(10000,0)}a"]);
    assert_eq!(pixel(&frame, 14, 14)[3], 128);
}

#[test]
fn events_avoid_each_other() {
    let mut renderer = renderer();
    let mut script = script("1,0,0,2,10,10,10", &["a", "a"]);
    script.events[0].end = 6000;
    let both = renderer.render(&script, 5000);
    assert_eq!(bounds(&both, WHITE), Some([96, 71, 104, 88]));
    // The second one stays where it was when the first one goes.
    let second = renderer.render(&script, 7000);
    assert_eq!(bounds(&second, WHITE), Some([96, 71, 104, 78]));
    // After a pause everything starts again.
    renderer.render(&script, 20000);
    let again = renderer.render(&script, 7000);
    assert_eq!(bounds(&again, WHITE), Some([96, 81, 104, 88]));
}

#[test]
fn sizes_follow_the_screen_and_the_video() {
    let script = script(PLAIN, &["a"]);
    let mut large = Renderer::new(400, 200);
    large.add_font(&font("Blocks"));
    assert_eq!(
        bounds(&large.render(&script, 0), WHITE),
        Some([22, 22, 38, 36])
    );
    // This video is stored at half its width, so letters get twice as wide.
    let mut wide = renderer();
    wide.set_video_size(100, 100);
    assert_eq!(
        bounds(&wide.render(&script, 0), WHITE),
        Some([12, 11, 28, 18])
    );
}

#[test]
fn missing_fonts() {
    let script = script(PLAIN, &[r"{\fnMoonforge}a"]);
    let empty = Renderer::new(200, 100).render(&script, 0);
    assert!(empty.pixels.iter().all(|v| *v == 0));
    assert_eq!(
        bounds(&renderer().render(&script, 0), WHITE),
        Some([11, 11, 19, 18])
    );
}

/// Damages the font and the text. Nothing may panic or hang.
#[test]
fn damaged_input() {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % limit as u64) as usize
    };
    let good = font("Blocks");
    let text = br"{\fs1e9\bord99999999\pos(-1e300,5)\fscx1e30}a\N{\p1}m 0 0 b 1 2 3 4 5 1e99 s 1 1 2 2 3 3 c{\p0\fs-5\clip(-5,2,99999999,3)}b {\r\b1\i1\shad-3\fsp-1e9}c";
    for _ in 0..300 {
        let mut data = good.clone();
        for _ in 0..=random(4) {
            let at = random(data.len());
            data[at] = random(256) as u8;
        }
        data.truncate(good.len() - random(20) * random(20));
        let mut text = text.to_vec();
        for _ in 0..random(12) {
            text.remove(random(text.len()));
        }
        let text = String::from_utf8_lossy(&text);
        let mut renderer = Renderer::new(64, 32);
        renderer.add_font(&data);
        renderer.render(&script("1,2,2,2,10,10,10", &[&text, "a"]), 5000);
    }
}
