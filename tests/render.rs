//! Drawing through the public interface, with a font made for these tests.

use ass_tracer::{Frame, Rect, Renderer, Rgb, Script};

/// Builds a font in which every letter is a block 800 wide and 700 high, 100
/// away from the left, on a grid of 1000. Lines reach from 800 above the
/// baseline to 200 below it, so a font size of 10 gives blocks of 8 by 7.
fn font(family: &str) -> Vec<u8> {
    font_with(family, None)
}

fn words(values: &[i16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// The same with another table.
fn font_with(family: &str, extra: Option<(&'static [u8; 4], Vec<u8>)>) -> Vec<u8> {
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
/// The bounds of everything that is not empty.
fn ink(frame: &Frame) -> [u32; 4] {
    let mut all = frame.clone();
    for pixel in all.pixels.as_chunks_mut::<4>().0 {
        *pixel = [if pixel[3] > 100 { 255 } else { 0 }; 4];
    }
    bounds(&all, WHITE).unwrap()
}

#[test]
fn rotation() {
    // Around its corner at 100, 50, the letter would be from 101 to 109 and
    // from 51 to 58.
    let turned = |tags: &str| ink(&render(PLAIN, &[&format!(r"{{\pos(100,50){tags}}}a")]));
    assert_eq!(turned(""), [101, 51, 109, 58]);
    // Positive angles turn against the clock.
    assert_eq!(turned(r"\frz90"), [101, 41, 108, 49]);
    assert_eq!(turned(r"\frz180"), [91, 42, 99, 49]);
    assert_eq!(turned(r"\frz90\org(100,60)"), [91, 51, 98, 59]);
    // The other two axes mirror it.
    assert_eq!(turned(r"\fry180"), [91, 51, 99, 58]);
    assert_eq!(turned(r"\frx180"), [101, 42, 109, 49]);
    // Seen from the side there is nothing left, and what is further away is
    // smaller: 45 pixels from the corner become 45 * 312.5 / (312.5 + 78).
    let [x0, _, x1, _] = turned(r"\fs100\fry60");
    assert_eq!((x0, x1), (105, 136));
    let [_, y0, _, y1] = turned(r"\fs50\frx-45");
    let [_, z0, _, z1] = turned(r"\fs50\frx45");
    assert!(y1 - y0 != z1 - z0);
}

#[test]
fn slant() {
    let slanted = |tags: &str| ink(&render(PLAIN, &[&format!(r"{{\pos(100,50){tags}}}ab")]));
    assert_eq!(slanted(""), [101, 51, 119, 58]);
    let [x0, y0, x1, y1] = slanted(r"\fax1");
    assert_eq!((y0, y1), (51, 58));
    assert!(x1 - x0 > 23, "{x0} {x1}");
    let [_, y0, _, y1] = slanted(r"\fay0.5");
    assert!(y0 >= 51 && y1 >= 66, "{y0} {y1}");
}

#[test]
fn blur() {
    let sum = |frame: &Frame| -> u32 { frame.pixels.chunks(4).map(|p| u32::from(p[3])).sum() };
    let sharp = render(PLAIN, &[r"{\pos(100,50)\fs20}a"]);
    for tag in [r"\blur3", r"\be3"] {
        let soft = render(PLAIN, &[&format!(r"{{\pos(100,50)\fs20{tag}}}a")]);
        assert!(pixel(&soft, 101, 60)[3] > 0, "{tag}");
        assert!(pixel(&soft, 102, 52)[3] < 200, "{tag}");
        // It spreads out, but it stays about the same amount.
        assert!(sum(&soft).abs_diff(sum(&sharp)) < sum(&sharp) / 15, "{tag}");
    }
    // With an outline, only that one is soft.
    let frame = render("1,2,0,7,10,10,10", &[r"{\pos(100,50)\blur3}a"]);
    assert_eq!(bounds(&frame, WHITE), Some([101, 51, 109, 58]));
}

#[test]
fn gradual_changes() {
    let at = |time: i64, text: &str| ink(&renderer().render(&script(PLAIN, &[text]), time));
    let text = r"{\pos(100,50)\t(2000,6000,\fs30)}a";
    assert_eq!(at(1000, text), [101, 51, 109, 58]);
    assert_eq!(at(4000, text), [102, 52, 118, 66]);
    assert_eq!(at(7000, text), [103, 53, 127, 74]);
}

#[test]
fn karaoke() {
    let black = [0, 0, 0, 255];
    let at = |time: i64, text: &str| {
        let frame = renderer().render(&script("1,1,0,7,10,10,10", &[text]), time);
        let edges = |color| bounds(&frame, color).map(|[x0, _, x1, _]| (x0, x1));
        (edges(WHITE), edges(black), edges(RED).is_some())
    };
    let text = r"{\2c&H0&\k100}a{\k200}b";
    assert_eq!(at(500, text), (Some((11, 19)), Some((21, 29)), true));
    assert_eq!(at(1500, text), (Some((11, 29)), None, true));
    let text = r"{\2c&H0&\kt100\kf200}ab";
    assert_eq!(at(500, text), (None, Some((11, 29)), true));
    assert_eq!(at(2000, text), (Some((11, 19)), Some((21, 29)), true));
    assert_eq!(at(3500, text), (Some((11, 29)), None, true));
    let text = r"{\2c&H0&\kt100\ko200}a";
    assert_eq!(at(500, text), (None, Some((11, 19)), false));
    assert_eq!(at(1500, text), (Some((11, 19)), None, true));
}

#[test]
fn clipping_with_a_drawing() {
    let square = r"m 15 0 l 25 0 25 100 15 100";
    let frame = render(PLAIN, &[&format!(r"{{\clip({square})}}ab")]);
    assert_eq!(bounds(&frame, WHITE), Some([15, 11, 25, 18]));
    let frame = render(PLAIN, &[&format!(r"{{\iclip({square})}}ab")]);
    assert_eq!(bounds(&frame, WHITE), Some([11, 11, 29, 18]));
    assert_eq!(pixel(&frame, 17, 14), [0; 4]);
}

#[test]
fn scrolling_text() {
    let with = |effect: &str| {
        let line = format!("Dialogue: 0,0:00:00.00,0:00:10.00,Default,,0,0,0,{effect},a");
        let head = "[Script Info]\nPlayResX: 200\nPlayResY: 100\n[V4+ Styles]\nFormat: Name, \
                    Fontname, Fontsize, PrimaryColour, Outline, Shadow, Alignment, \
                    MarginV\nStyle: Default,Blocks,10,&H00FFFFFF,0,0,2,0\n[Events]\n";
        let script = Script::parse(format!("{head}{line}\n").as_bytes());
        bounds(&renderer().render(&script, 5000), WHITE)
    };
    // One pixel in 50 milliseconds, so 100 pixels.
    assert_eq!(with("Banner;50"), Some([101, 91, 109, 98]));
    assert_eq!(with("Banner;50;1"), Some([91, 91, 99, 98]));
    assert_eq!(with("Scroll up;0;100;100"), Some([96, 51, 104, 58]));
    assert_eq!(with("Scroll down;0;100;100"), Some([96, 41, 104, 48]));
    // Only the rows from 54 to 90 are shown.
    assert_eq!(with("Scroll up;54;90;125"), Some([96, 54, 104, 58]));
}

#[test]
fn invisible_characters() {
    // The font has none of these.
    let frame = render(PLAIN, &["\u{200b}a\u{3000}\u{200d}b"]);
    assert_eq!(pixel(&frame, 25, 15), [0; 4]);
    assert_eq!(ink(&frame), [11, 11, 39, 18]);
}

#[test]
fn text_from_right_to_left() {
    // The font has a box for the letters of ASCII only, so the order shows in
    // the gaps that Hebrew letters leave.
    let gaps = |text: &str| -> Vec<bool> {
        let frame = render(PLAIN, &[text]);
        (0..6)
            .map(|i| pixel(&frame, 15 + 10 * i, 15)[3] == 0)
            .collect()
    };
    let (x, o) = (true, false);
    assert_eq!(gaps("ab\u{5d0}cd"), [o, o, x, o, o, x]);
    // The number stays on the left of the letter that comes before it.
    assert_eq!(gaps("a\u{5d0}12"), [o, o, o, x, x, x]);
    // Without the special encoding, formatting keeps runs in their places.
    assert_eq!(gaps("\u{5d0}{\\c&HFF&}12"), [x, o, o, x, x, x]);
    assert_eq!(gaps("{\\fe-1}\u{5d0}{\\c&HFF&}12"), [o, o, x, x, x, x]);
    assert_eq!(gaps("{\\fe-1}\u{5d0}12 b"), [o, x, o, o, x, x]);
}

#[test]
fn kerning() {
    // One list with one pair, which brings the letters closer by 200.
    let table = words(&[0, 1, 0, 20, 1, 1, 6, 0, 0, 1, 1, -200]);
    let mut renderer = Renderer::new(200, 100);
    renderer.add_font(&font_with("Blocks", Some((b"kern", table))));
    let mut end = |header: &str| {
        let text = "[V4+ Styles]\nStyle: Default,Blocks,10,&HFFFFFF,0,0,0,0,0,0,0,100,100,0,0,\
                    1,0,0,7,10,10,10,1\n[Events]\nDialogue: 0,0:00:00.00,0:00:10.00,Default,,\
                    0,0,0,,aaa\n";
        let head = "[Script Info]\nPlayResX: 200\nPlayResY: 100\n";
        let script = Script::parse(format!("{head}{header}{text}").as_bytes());
        bounds(&renderer.render(&script, 0), WHITE).unwrap()[2]
    };
    assert_eq!(end(""), 39);
    assert_eq!(end("Kerning: no\n"), 39);
    assert_eq!(end("Kerning: yes\n"), 35);
}

#[test]
fn ligatures() {
    let mut table = words(&[1, 0, 10, 30, 44]);
    // One script with one feature, which has one lookup.
    table.extend([&words(&[1])[..], b"latn", &words(&[8, 4, 0, 0, -1, 1, 0])].concat());
    table.extend([&words(&[1])[..], b"liga", &words(&[8, 0, 1, 0])].concat());
    // Two blocks become a single one.
    table.extend(words(&[1, 4, 4, 0, 1, 8]));
    table.extend(words(&[1, 8, 1, 14, 1, 1, 1, 1, 4, 1, 2, 1]));
    let mut renderer = Renderer::new(200, 100);
    renderer.add_font(&font_with("Blocks", Some((b"GSUB", table))));
    let mut end = |text: &str| {
        let frame = renderer.render(&script(PLAIN, &[text]), 0);
        bounds(&frame, WHITE).unwrap()[2]
    };
    assert_eq!(end("a"), 19);
    assert_eq!(end("aa"), 19);
    assert_eq!(end("aaa"), 29);
    // Not across a change of the look, and not with wider spaces.
    assert_eq!(end(r"a{\alpha&H00&\u1}a"), 29);
    assert_eq!(end(r"{\fsp2}aa"), 31);
}

#[test]
fn renderers_can_move_to_other_threads() {
    fn check<T: Send + Sync>() {}
    check::<Renderer>();
}

const MOVING: [&str; 6] = [
    r"{\pos(20,20)}a",
    r"{\pos(20,40)\kf500}ab{\t(4000,8000,\blur3)}cd",
    r"{\fad(2000,0)\bord2\shad3}e",
    r"{\move(10,60,150,60,6000,7000)\clip(m 0 0 l 90 0 0 90)}f",
    r"{\pos(100,50)\t(3000,3500,\1c&HFF&\frz30)}g",
    "h",
];

/// A picture from a renderer that knows nothing about earlier moments.
fn fresh(script: &Script, time: i64) -> Frame {
    let mut renderer = renderer();
    renderer.set_threads(1);
    renderer.render(script, time)
}

#[test]
fn unchanged_pictures() {
    let script = script("1,1,1,2,10,10,10", &MOVING);
    let mut renderer = renderer();
    renderer.set_threads(4);
    let mut last = None;
    for time in (0..10_500).step_by(125) {
        let fresh = fresh(&script, time);
        match renderer.render_if_changed(&script, time) {
            Some(frame) => {
                assert!(frame == fresh, "{time}");
                last = Some(frame);
            }
            None => assert!(last.as_ref() == Some(&fresh), "{time}"),
        }
    }
    // Nothing is left to change after the end.
    assert!(renderer.render_if_changed(&script, 20_000).is_none());
    let empty = renderer.render(&script, 20_000);
    assert!(empty.pixels.iter().all(|v| *v == 0));
    // During the last two seconds, everything stands still.
    assert!(renderer.render_if_changed(&script, 8000).is_some());
    assert!(renderer.render_if_changed(&script, 9999).is_none());
    // A new font can change everything.
    renderer.add_font(&font("Other"));
    assert!(renderer.render_if_changed(&script, 9999).is_none());
    renderer.set_video_size(100, 100);
    assert!(renderer.render_if_changed(&script, 9999).is_some());
}

#[test]
fn one_picture_for_everything() {
    let script = script("1,1,1,2,10,10,10", &MOVING);
    let mut renderer = renderer();
    assert!(renderer.picture().pixels.is_empty());
    let whole = Rect {
        x: 0,
        y: 0,
        width: 200,
        height: 100,
    };
    assert_eq!(renderer.update(&script, 0), Some(whole));
    let mut last = renderer.picture().clone();
    for time in (0..10_500).step_by(125).chain([3000, 500, 20_000]) {
        let area = renderer.update(&script, time).unwrap_or_default();
        let picture = renderer.picture();
        assert!(*picture == fresh(&script, time), "{time}");
        // Everything outside of the rectangle is as before.
        let rows = |frame: &Frame| -> Vec<Vec<u8>> {
            let row = |row: &[u8]| {
                let mut row = row.to_vec();
                row[4 * area.x as usize..][..4 * area.width as usize].fill(0);
                row
            };
            let rows = frame.pixels.chunks(800).enumerate();
            rows.map(|(y, pixels)| {
                let is_inside = (area.y..area.y + area.height).contains(&(y as u32));
                if is_inside {
                    row(pixels)
                } else {
                    pixels.to_vec()
                }
            })
            .collect()
        };
        assert!(rows(picture) == rows(&last), "{time}");
        last = picture.clone();
    }
    assert_eq!(renderer.update(&script, 20_000), None);
    // Others may draw in between.
    renderer.render(&script, 20_000);
    assert_eq!(renderer.update(&script, 20_000), None);
    renderer.render(&script, 500);
    assert_eq!(renderer.update(&script, 500), Some(whole));
    assert!(*renderer.picture() == fresh(&script, 500));
}

#[test]
fn threads_change_nothing() {
    let line = "abcdefghijklmnopqrstuvwxyz".repeat(2);
    let events: Vec<String> = (0..30)
        .map(|i| {
            let (y, size) = (20 * i, 10 + i);
            format!(
                r"{{\pos(0,{y})\t(\fs{size}\frz{i})\bord2\blur{}\alpha&H40&}}{line}",
                i % 4
            )
        })
        .collect();
    let events: Vec<&str> = events.iter().map(String::as_str).collect();
    let script = script("1,1,1,2,10,10,10", &events);
    let mut renderers = [1, 4].map(|threads| {
        let mut renderer = Renderer::new(1200, 600);
        renderer.add_font(&font("Blocks"));
        renderer.set_threads(threads);
        renderer
    });
    for time in [0, 5000, 9999] {
        let [one, many] = &mut renderers;
        assert!(one.render(&script, time) == many.render(&script, time));
        assert_eq!(one.update(&script, time), many.update(&script, time));
        assert!(one.picture() == many.picture());
    }
}

#[test]
fn painting_layers() {
    let script = script("1,1,1,2,10,10,10", &MOVING);
    let mut renderer = renderer();
    for time in (0..10_500).step_by(500) {
        let mut frame = Frame {
            width: 200,
            height: 100,
            pixels: vec![0; 80_000],
        };
        for layer in renderer.layers(&script, time) {
            let Rect {
                x,
                y,
                width,
                height,
            } = layer.area;
            for (row, column) in (0..height).flat_map(|y| (0..width).map(move |x| (y, x))) {
                let at = (layer.mask_y + row) * layer.mask.width() + layer.mask_x + column;
                let divide = |v: u32| (v + 127) / 255;
                let covered = u32::from(layer.mask.data()[at as usize]);
                let alpha = divide(covered * u32::from(layer.opacity));
                let Rgb { r, g, b } = layer.color;
                let start = ((y + row) * 200 + x + column) as usize * 4;
                let pixel = &mut frame.pixels[start..start + 4];
                for (v, color) in pixel.iter_mut().zip([r, g, b, 255]) {
                    *v = divide(u32::from(color) * alpha + u32::from(*v) * (255 - alpha)) as u8;
                }
            }
        }
        assert!(frame == fresh(&script, time), "{time}");
    }
    // What only moves or fades keeps its mask.
    let ids = |renderer: &mut Renderer, time: i64| -> Vec<u64> {
        let layers = renderer.layers(&script, time);
        layers.iter().map(|layer| layer.mask.id()).collect()
    };
    let first = ids(&mut renderer, 1000);
    assert_eq!(ids(&mut renderer, 1500), first);
}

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
    let text = br"{\fs1e9\bord99999999\pos(-1e300,5)\fscx1e30}a\N{\p1}m 0 0 b 1 2 3 4 5 1e99 s 1 1 2 2 3 3 c{\p0\fs-5\clip(-5,2,99999999,3)}b {\r\b1\i1\shad-3\fsp-1e9\blur1e9\be999}c{\r\frx89\fry1e300\frz-7\org(1e9,-3)\kf900}d {\t(0,9000,-3,\fax1e200\fay-9\fs40\bord9\blur9)\t(\fscx0\clip(0,0,1,1))\ko5\kt-9}e\N{\r\clip(1,m 0 0 b 1 2 1e99 4 5 6)\k-5\an5\frx-90}f";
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
