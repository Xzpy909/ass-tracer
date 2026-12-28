//! What a video player does: one picture after another, other sizes, and
//! viewers with wishes.

mod common;

use std::time::Duration;

use ass_tracer::{
    Color, ColorMatrix, ColorSpace, Frame, Layer, Margins, Rect, Renderer, Rgb, Script,
    StyleOverrides, Tag,
};
use common::*;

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
fn drawing_in_another_thread() {
    let script = script("1,1,1,2,10,10,10", &MOVING);
    let mut renderer = renderer();
    let expected = (fresh(&script, 1000), renderer.layers(&script, 1000));
    let thread = std::thread::spawn(move || {
        let frame = renderer.render(&script, 1000);
        (frame, renderer.layers(&script, 1000))
    });
    assert!(thread.join().unwrap() == expected);
}

/// Apps rely on this, and a new private field could take it away.
#[test]
fn everything_can_be_shared_between_threads() {
    fn check<T: Send + Sync + 'static>() {}
    check::<Renderer>();
    check::<Script>();
    check::<Layer>();
    check::<Frame>();
    check::<Tag<'static>>();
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
fn slow_changes() {
    // Everything grows and turns so little that nothing visible changes for a
    // while.
    let tags = r"{\pos(100,50)\u1\be1\t(\fscx101\fscy101\bord1.1\blur1.1\frz1\frx1)}";
    for style in ["1,1,1,2,10,10,10", "3,1,0,2,10,10,10"] {
        let script = script(style, &[&format!("{tags}ab")]);
        let mut renderer = renderer();
        let mut pictures = 1;
        renderer.update(&script, 20);
        for time in (40..10_000).step_by(40) {
            if renderer.update(&script, time).is_some() {
                pictures += 1;
            }
        }
        assert!((5..80).contains(&pictures), "{pictures}");
        assert!(*renderer.picture() == fresh(&script, 9999));
    }
}

#[test]
fn another_size() {
    let script = script("1,1,1,2,10,10,10", &MOVING);
    let mut renderer = renderer();
    for (i, (width, height)) in [(200, 100), (400, 200), (90, 70), (200, 100)]
        .into_iter()
        .enumerate()
    {
        let time = 1000 * i as i64;
        renderer.set_size(width, height);
        let mut new = Renderer::new(width, height);
        new.add_font(&font("Blocks"));
        let expected = new.render(&script, time);
        assert_eq!((expected.width, expected.height), (width, height));
        let area = renderer.update(&script, time).unwrap();
        assert_eq!((area.width, area.height), (width, height));
        assert!(*renderer.picture() == expected, "{width}x{height}");
        // The same size again changes nothing.
        renderer.set_size(width, height);
        assert_eq!(renderer.update(&script, time), None);
    }
}

#[test]
fn moving_visible_text() {
    let events = ["a", "b", r"{\pos(20,95)\c&HFF00&}c"];
    let mut script = script("1,1,0,2,10,10,10", &events);
    script.events[0].end = 6000;
    let mut renderer = renderer();
    renderer.render(&script, 5000);
    // The second line has made room for the first one, and stays there. That
    // does not change with more fonts, or if something is set once more.
    let above = renderer.render(&script, 7000);
    assert!(above != fresh(&script, 7000));
    renderer.add_font(&font("Other"));
    renderer.set_margins(Margins::default());
    renderer.set_overrides(StyleOverrides::default());
    renderer.set_video_size(0, 0);
    assert!(renderer.render_if_changed(&script, 7000).is_none());
    // It only moves if it belongs somewhere else.
    renderer.add_font(&font("Third"));
    script.styles[0].margin_v = 30;
    assert!(renderer.render(&script, 7000) == fresh(&script, 7000));
    script.events[1].margin_v = 50;
    assert!(renderer.render(&script, 7000) == fresh(&script, 7000));
    // The controls of a player cover the lowest 40 rows, but no text.
    script.events[1].margin_v = 5;
    let mut overrides = StyleOverrides::default();
    overrides.raised = 0.4;
    renderer.set_overrides(overrides);
    let frame = renderer.render(&script, 7000);
    assert_eq!(bounds(&frame, WHITE), Some([96, 48, 104, 55]));
    assert_eq!(bounds(&frame, GREEN), Some([16, 86, 24, 93]));
    renderer.set_overrides(StyleOverrides::default());
    assert!(renderer.render(&script, 7000) == fresh(&script, 7000));
}

#[test]
fn black_bars() {
    // The video is half as high as the picture.
    let mut renderer = Renderer::new(200, 200);
    renderer.add_font(&font("Blocks"));
    let events = ["a", r"{\an8}b", r"{\pos(100,50)}c", r"{\pos(180,-3)}d"];
    let script = script("1,0,0,2,10,10,10", &events);
    let mut margins = Margins::default();
    margins.top = 50;
    margins.bottom = 50;
    renderer.set_margins(margins);
    let frame = renderer.render(&script, 0);
    // The baselines are at 50 + 88, 50 + 18 and 50 + 48. The last one is
    // outside of the video.
    assert_eq!(bounds(&frame, WHITE), Some([96, 61, 104, 138]));
    margins.usable = true;
    renderer.set_margins(margins);
    let frame = renderer.render(&script, 0);
    assert_eq!(bounds(&frame, WHITE), Some([96, 11, 104, 188]));
    assert_eq!(pixel(&frame, 100, 95), WHITE);
}

#[test]
fn wishes_of_viewers() {
    let events = ["a", r"{\pos(100,30)}b"];
    let script = script("1,1,0,2,10,10,10", &events);
    let mut renderer = renderer();
    let yellow = Rgb {
        r: 255,
        g: 255,
        b: 0,
    };
    let mut overrides = StyleOverrides::default();
    // The screen of the script has 100 units instead of 288.
    overrides.font_size = Some(57.6);
    overrides.primary = Some(Color {
        rgb: yellow,
        alpha: 0,
    });
    overrides.outline = Some(0.0);
    overrides.margin_v = Some(0);
    renderer.set_overrides(overrides);
    let frame = renderer.render(&script, 0);
    assert_eq!(bounds(&frame, [255, 255, 0, 255]), Some([92, 82, 108, 96]));
    // What has a place is as it was.
    assert_eq!(bounds(&frame, WHITE), Some([96, 21, 104, 28]));
    assert_eq!(bounds(&frame, RED), Some([95, 20, 105, 29]));

    let mut overrides = StyleOverrides::default();
    overrides.size = 2.0;
    overrides.raised = 0.5;
    renderer.set_overrides(overrides);
    let frame = renderer.render(&script, 0);
    // From 90, half of the way to the top, the baseline is four units higher.
    assert_eq!(bounds(&frame, WHITE), Some([92, 21, 108, 41]));
    renderer.set_overrides(StyleOverrides::default());
    assert!(renderer.render(&script, 0) == fresh(&script, 0));
}

#[test]
fn colors_of_videos() {
    let text = "[Script Info]\nPlayResX: 200\nPlayResY: 100\nYCbCr Matrix: TV.601\n\
                [V4+ Styles]\nStyle: Default,Blocks,10,&H0000FF,0,0,0,0,0,0,0,100,100,0,0,1,0,\
                0,7,10,10,10,1\n[Events]\nDialogue: 0,0:00:00.00,0:00:10.00,Default,,0,0,0,,a\n";
    let old = Script::parse(text.as_bytes());
    let new = Script::parse(text.replace("TV.601", "None").as_bytes());
    let mut renderer = renderer();
    let mut color = |script: &Script, matrix: Option<ColorMatrix>| {
        renderer.set_color_space(matrix.map(|matrix| ColorSpace {
            matrix,
            full_range: false,
        }));
        pixel(&renderer.render(script, 0), 15, 15)
    };
    assert_eq!(color(&old, None), RED);
    assert_eq!(color(&old, Some(ColorMatrix::Bt601)), RED);
    assert_eq!(color(&old, Some(ColorMatrix::Bt709)), [255, 24, 0, 255]);
    assert_eq!(color(&new, Some(ColorMatrix::Bt709)), RED);
}

#[test]
fn too_much_work() {
    // Every letter is a run of its own, and takes some time.
    let text: String = (0..18)
        .map(|i| format!(r"{{\3c&H{i:02X}&\bord1\blur3}}a"))
        .collect();
    let script = script("1,1,0,7,10,10,10", &[&text]);
    let mut renderer = renderer();
    let mut end = |limit: Option<Duration>| {
        renderer.set_limit(limit);
        let frame = renderer.render(&script, 0);
        bounds(&frame, WHITE).map(|[.., x1, _]| x1)
    };
    let all = end(None);
    assert_eq!(all, Some(189));
    assert_eq!(end(Some(Duration::from_secs(1))), all);
    assert_eq!(end(Some(Duration::ZERO)), None);
    // The first ones are still there.
    let some = end(Some(Duration::from_micros(100)));
    assert!(some > Some(20) && some < all, "{some:?}");
}

#[test]
fn too_much_for_one_picture() {
    // Each event is quick, but there are a lot of them, all different.
    let texts: Vec<String> = (0..200)
        .map(|i| {
            format!(
                r"{{\pos({},{})\bord1\blur{}}}a",
                i % 20 * 10,
                i / 20 * 10,
                2.0 + f64::from(i) / 50.0
            )
        })
        .collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let script = script("1,1,0,7,10,10,10", &texts);
    let mut renderer = renderer();
    renderer.set_limit(None);
    let all = renderer.render(&script, 0);
    let mut renderer = self::renderer();
    renderer.set_limit(Some(Duration::from_micros(50)));
    assert!(renderer.render(&script, 0) != all);
    // The rest comes with the next pictures, and then nothing changes.
    let mut count = 0;
    while renderer.render_if_changed(&script, 0).is_some() {
        count += 1;
        assert!(count < 100);
    }
    assert!(count > 0 && renderer.render(&script, 0) == all, "{count}");
}
