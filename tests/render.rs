//! Drawing through the public interface, with a font made for these tests.

mod common;

use ass_tracer::{Frame, Renderer, Script};
use common::*;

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
fn equal_letters_with_different_shadows() {
    let texts = [r"{\pos(20,30)\shad3}a", r"{\pos(120,30)\shad8}a"];
    let frame = render(PLAIN, &texts);
    // The letters end at 29, 38 and at 129, 38.
    assert_eq!(pixel(&frame, 31, 40), GREEN);
    assert_eq!(pixel(&frame, 32, 41), [0; 4]);
    assert_eq!(pixel(&frame, 136, 45), GREEN);
    assert_eq!(pixel(&frame, 137, 46), [0; 4]);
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
fn one_box_for_everything() {
    // It is as large as the text, and larger by the shadow.
    let frame = render("4,1,3,7,10,10,10", &[r"ab\Nc"]);
    assert_eq!(bounds(&frame, GREEN), Some([6, 6, 34, 34]));
    assert_eq!(bounds(&frame, RED), Some([10, 10, 30, 29]));
    assert_eq!(pixel(&frame, 33, 33), GREEN);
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
    let mut renderer = renderer();
    let frame = renderer.render(&script, 0);
    assert_eq!(bounds(&frame, WHITE), Some([11, 11, 19, 18]));
    assert_eq!(renderer.font_families(), ["Blocks"]);
    renderer.add_font(&font("Moonforge"));
    renderer.add_font(&font("Blocks"));
    assert_eq!(renderer.font_families(), ["Blocks", "Moonforge"]);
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
    // The number makes the drawing smaller, down to nothing.
    let frame = render(PLAIN, &[&format!(r"{{\clip(2,{square})}}ab")]);
    assert_eq!(bounds(&frame, WHITE), Some([11, 11, 12, 18]));
    let frame = render(PLAIN, &[&format!(r"{{\clip(0,{square})}}ab")]);
    assert_eq!(bounds(&frame, WHITE), None);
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
    // This is much too fast to see anything.
    assert_eq!(with("Banner;0"), None);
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
fn vertical_text() {
    // The block is 8 wide and 7 high. In vertical text, letters of Japanese lie
    // on their left side, so that they are upright when the line is turned.
    let place = |text: &str| bounds(&render(PLAIN, &[text]), WHITE).unwrap();
    assert_eq!(place("\u{3042}"), [11, 11, 19, 18]);
    assert_eq!(place("{\\fn@Blocks}\u{3042}"), [13, 9, 20, 17]);
    assert_eq!(place("{\\fn@Blocks}a"), [11, 11, 19, 18]);
    // Turned around the start of the line, the block is upright again.
    let turned = |text: &str| {
        ink(&render(
            PLAIN,
            &[&format!(r"{{\pos(100,50)\frz-90}}{text}")],
        ))
    };
    let [x0, y0, x1, y1] = turned("{\\fn@Blocks}\u{3042}");
    assert_eq!((x1 - x0, y1 - y0), (8, 7));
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
