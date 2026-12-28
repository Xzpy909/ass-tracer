//! Fonts and scripts that somebody made to stop a player, or to use up its
//! memory. All of them are small, and all have to be done soon.

use std::fmt::Write;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use ass_tracer::{Renderer, Script};

/// Nothing here takes more than a few seconds, even without optimization. The
/// rest is for slow computers. Without limits, it would be minutes or hours.
const LIMIT: Duration = Duration::from_secs(60);

/// Numbers of two bytes each.
fn words(values: &[i32]) -> Vec<u8> {
    let bytes = |value: &i32| (*value as u16).to_be_bytes();
    values.iter().flat_map(bytes).collect()
}

/// Numbers of four bytes each.
fn longs(values: &[usize]) -> Vec<u8> {
    let bytes = |value: &usize| (*value as u32).to_be_bytes();
    values.iter().flat_map(bytes).collect()
}

/// Puts tables into a file. Those that are missing are the ones of a font with
/// some glyphs, all of which are empty.
fn font(glyphs: i32, tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut head = vec![0; 54];
    head[18..20].copy_from_slice(&words(&[1000]));
    head[36..44].copy_from_slice(&words(&[0, -200, 1000, 800]));
    head[50..52].copy_from_slice(&words(&[1]));
    let mut hhea = vec![0; 36];
    hhea[4..8].copy_from_slice(&words(&[800, -200]));
    hhea[34..36].copy_from_slice(&words(&[1]));
    let mut all = tables.to_vec();
    for (tag, table) in [
        (b"cmap", characters(&[(0x21, 0xffff, 1)])),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", words(&[1000, 0])),
        (b"maxp", words(&[0, 0, glyphs])),
    ] {
        if all.iter().all(|(other, _)| *other != tag) {
            all.push((tag, table));
        }
    }
    let mut file = words(&[1, 0, all.len() as i32, 0, 0, 0]);
    let mut at = file.len() + 16 * all.len();
    for (tag, table) in &all {
        file.extend(*tag);
        file.extend(longs(&[0, at, table.len()]));
        at += table.len();
    }
    file.extend(all.into_iter().flat_map(|(_, table)| table));
    file
}

/// A collection that has the same font again and again.
fn collection(mut font: Vec<u8>, count: usize) -> Vec<u8> {
    let start = 12 + 4 * count;
    let tables = usize::from(u16::from_be_bytes([font[4], font[5]]));
    for i in 0..tables {
        let at = 12 + 16 * i + 8;
        let offset = u32::from_be_bytes(font[at..at + 4].try_into().unwrap());
        font[at..at + 4].copy_from_slice(&longs(&[offset as usize + start]));
    }
    let head = [b"ttcf".to_vec(), longs(&[1 << 16, count])].concat();
    [head, longs(&[start]).repeat(count), font].concat()
}

/// Which characters have which glyphs: the first, the last, and the glyph that
/// all of them have.
fn characters(groups: &[(usize, usize, usize)]) -> Vec<u8> {
    let mut table = words(&[0, 1, 3, 10, 0, 12, 13, 0, 0, 0, 0, 0]);
    table.extend(longs(&[groups.len()]));
    for (first, last, glyph) in groups {
        table.extend(longs(&[*first, *last, *glyph]));
    }
    table
}

/// Characters from U+4E00 on that have every second glyph, starting with the
/// second one.
fn many_characters(count: usize) -> Vec<u8> {
    let groups: Vec<_> = (0..count)
        .map(|i| (0x4e00 + i, 0x4e00 + i, 2 * i + 2))
        .collect();
    characters(&groups)
}

fn many_letters(count: u32) -> String {
    (0..count)
        .filter_map(|i| char::from_u32(0x4e00 + i))
        .collect()
}

/// Every second glyph is all of the table with the outlines.
fn same_outlines(count: usize, len: usize) -> Vec<u8> {
    longs(&[0, len]).repeat(count + 2)
}

const HEAD: &str = "[Script Info]\nPlayResX: 1920\nPlayResY: 1080\n[V4+ Styles]\n\
    Style: Default,A,60,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,3,3,2,\
    10,10,10,1\n[Events]\n";

fn event(text: &str) -> String {
    format!("Dialogue: 0,0:00:00.00,0:00:10.00,Default,,0,0,0,,{text}\n")
}

/// Shows events for some pictures.
fn show(fonts: &[Vec<u8>], events: &str) {
    show_text(fonts, &format!("{HEAD}{events}"));
}

fn show_text(fonts: &[Vec<u8>], script: &str) {
    let script = Script::parse(script.as_bytes());
    let mut renderer = Renderer::new(1920, 1080);
    for font in fonts {
        renderer.add_font(font);
    }
    for time in [1000, 1040, 1080] {
        renderer.update(&script, time);
    }
}

/// Fails if something takes too long, instead of waiting for it.
fn soon(work: impl FnOnce() + Send + 'static) {
    let (sender, receiver) = mpsc::channel();
    let start = Instant::now();
    let worker = thread::spawn(move || {
        work();
        let _ = sender.send(());
    });
    match receiver.recv_timeout(LIMIT) {
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("this takes too long"),
        _ => worker.join().unwrap(),
    }
    println!("{:?}", start.elapsed());
}

/// A glyph with a contour of points, all of them at the same place unless
/// there are coordinates.
fn outline(points: usize) -> Vec<u8> {
    let mut glyph = words(&[1, 0, 0, 1000, 1000, points as i32 - 1, 0]);
    // On the curve, not moved, and the same for 255 more of them.
    glyph.extend([0x39, 255].repeat(points.div_ceil(256)));
    glyph
}

fn zigzag(points: usize, by: i32) -> Vec<u8> {
    let mut glyph = words(&[1, 0, 0, 1000, 1000, points as i32 - 1, 0]);
    glyph.extend([0x01 | 0x08, 255].repeat(points.div_ceil(256)));
    for _ in 0..2 {
        glyph.extend(words(&[by, -by]).repeat(points / 2 + 1));
    }
    glyph
}

fn styles_for_every_tag() {
    let mut text = HEAD.replace("[Events]\n", "");
    for i in 0..30_000 {
        let _ = writeln!(text, "Style: S{i},A,60");
    }
    text += "[Events]\n";
    text += &event(&"{\\rS0}a".repeat(100_000));
    show_text(&[font(2, &[])], &text);
}

fn headers_for_every_format() {
    let mut text = "; Script generated by FFmpeg/Lavc\n[Script Info]\n".to_owned();
    text += &"A: 1\n".repeat(400_000);
    text += "ScriptType: v4.00+\nPlayResX: 9\nPlayResY: 9\n[V4+ Styles]\nStyle: Default,A,9\n[Events]\n";
    text +=
        &"Format: Layer,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text\n".repeat(20_000);
    show_text(&[], &text);
}

fn many_events_at_once() {
    show(&[font(2, &[])], &event("a").repeat(60_000));
}

fn many_slow_events() {
    let text = "{\\pos(960,540)\\fs900\\bord40\\blur30\\t(\\frz360\\fry300)}abcdefgh";
    let glyph = zigzag(4, 900);
    let tables = [(b"loca", longs(&[0, 0, glyph.len()])), (b"glyf", glyph)];
    show(&[font(2, &tables)], &event(text).repeat(1000));
}

fn other_events_at_once() {
    let one = |start: u32, end: u32| {
        format!("Dialogue: 0,0:00:00.{start:02},0:00:{end:02}.00,Default,,0,0,0,,{{\\pos(9,9)}}a\n")
    };
    let mut events = String::new();
    for _ in 0..30_000 {
        events += &one(0, 1);
        events += "Dialogue: 0,0:00:01.02,0:00:09.00,Default,,0,0,0,,{\\pos(9,9)}b\n";
    }
    let script = Script::parse(format!("{HEAD}{events}").as_bytes());
    let mut renderer = Renderer::new(1920, 1080);
    renderer.add_font(&font(2, &[]));
    renderer.update(&script, 500);
    renderer.update(&script, 1500);
}

fn long_text() {
    show(&[font(2, &[])], &event(&"a b c ".repeat(500_000)));
}

fn long_words() {
    show(
        &[font(2, &[])],
        &event(&"{\\fs1}aaa aa a aaaaaaaaaaa    a  ".repeat(20_000)),
    );
}

fn long_text_of_different_letters() {
    let text: String = (0x3400..0xd000)
        .chain(0x20000..0x2a000)
        .filter_map(char::from_u32)
        .collect();
    show(&[font(2, &[]), font(2, &[])], &event(&text.repeat(5)));
}

fn missing_letters_and_many_fonts() {
    let fonts = vec![font(2, &[(b"cmap", characters(&[(0x61, 0x61, 1)]))]); 3000];
    show(&fonts, &event(&many_letters(20_000)));
}

fn missing_letters_in_many_formats() {
    let fonts = vec![font(2, &[(b"cmap", characters(&[(0x61, 0x61, 1)]))]); 3000];
    show(&fonts, &event(&"{\\fs1}b{\\fs2}b".repeat(20_000)));
}

fn many_wanted_fonts() {
    let mut text = String::new();
    for i in 0..60_000 {
        let _ = write!(text, "{{\\fnA{i}}}a");
    }
    show(&vec![font(2, &[]); 1000], &event(&text));
}

fn nested_directions() {
    let text = "{\\fe-1}".to_owned() + &"\u{2068}".repeat(100_000);
    show(&[font(2, &[])], &event(&text));
    let text = "{\\fe-1}".to_owned() + &"\u{2067}\u{5d0}a\u{2068}".repeat(30_000);
    show(&[font(2, &[])], &event(&text));
}

fn marks_without_end() {
    show(
        &[font(2, &[])],
        &event(&("a".to_owned() + &"\u{301}".repeat(100_000))),
    );
    show(
        &[font(2, &[])],
        &event(&"{\\fs9}\u{64b}{\\fs8}\u{64b}".repeat(50_000)),
    );
}

fn nested_changes() {
    show(
        &[font(2, &[])],
        &event(&format!("{{{}\\fs20}}a", "\\t(0,9,".repeat(300_000))),
    );
    show(
        &[font(2, &[])],
        &event(&format!(
            "{{{}}}a",
            "\\t(0,9000,0.3,\\fs20)".repeat(100_000)
        )),
    );
}

fn wide_outlines() {
    for style in [
        "bord1000",
        "bord200\\frz10\\fry60",
        "bord20",
        "bord1e7",
        "bord3\\blur3\\be50",
    ] {
        for (count, shape) in [
            (100_000, "l 0 9 9 0 "),
            (30_000, "b 900 0 -900 0 1 1 b 0 900 0 -900 0 0 "),
            (50_000, "l 900 900 0 5 "),
        ] {
            let shape = shape.repeat(count);
            show(
                &[],
                &event(&format!("{{\\pos(900,500)\\{style}\\p1}}m 0 0 {shape}")),
            );
        }
    }
}

fn many_drawings() {
    let mut text = "{\\bord300\\p1}".to_owned();
    for i in 0..60_000 {
        let _ = write!(text, "m 0 0 l {i} 0 0 9{{\\fs1}}");
    }
    show(&[], &event(&text));
}

fn slow_clips() {
    let shape = "l 1900 1000 0 5 ".repeat(5000);
    let text = format!("{{\\move(0,0,1900,1000)\\clip(m 0 0 {shape})\\p1}}m 0 0 l 900 0 900 900");
    show(&[], &event(&text).repeat(100));
}

fn many_large_layers() {
    let shape = "m 0 0 l 1900 9 1900 1000 9 990";
    show(
        &[],
        &event(&format!("{{\\pos(9,9)\\alpha&H80&\\p1}}{shape}")).repeat(30_000),
    );
    let shape = "m 0 0 l 1900 0 1900 1000 0 1000";
    let one = event(&format!(
        "{{\\move(9,9,99,99)\\clip({shape})\\alpha&H80&\\p1}}{shape}"
    ));
    show(&[], &one.repeat(10_000));
}

fn many_moving_events() {
    // Each of them needs other masks for every step of a pixel.
    let mut events = String::new();
    for i in 0..2000 {
        let place = format!("{},{}", i % 100 * 19, i / 100 * 18);
        let text = format!(
            "{{\\move({place},9,9)\\blur{}\\fs{}}}ab",
            i % 90,
            20 + i / 90
        );
        events += &event(&text);
    }
    let glyph = zigzag(4, 900);
    let tables = [(b"loca", longs(&[0, 0, glyph.len()])), (b"glyf", glyph)];
    let script = Script::parse(format!("{HEAD}{events}").as_bytes());
    let mut renderer = Renderer::new(1920, 1080);
    renderer.add_font(&font(2, &tables));
    for i in 0..8 {
        renderer.update(&script, 40 * i);
    }
}

fn many_large_boxes() {
    let head = HEAD.replace(",1,3,3,2,", ",4,3,3,2,");
    let text = event("{\\pos(960,1000)\\fs900}a a").repeat(10_000);
    show_text(&[font(2, &[])], &format!("{head}{text}"));
}

fn large_masks() {
    let mut events = String::new();
    for i in 0..500 {
        let text = format!(
            "{{\\pos(9,9)\\bord{i}\\shad9.5\\blur9.{i}\\alpha&H80&\\p1}}m 0 0 l 1900 0 1900 1000 {i} 1000"
        );
        events += &event(&text);
    }
    show(&[], &events);
}

fn crowded_outlines() {
    let glyph = zigzag(4, 900);
    let tables = [(b"loca", longs(&[0, 0, glyph.len()])), (b"glyf", glyph)];
    show(
        &[font(2, &tables)],
        &event(&format!(
            "{{\\q2\\fs20\\fsp-19.99\\bord400}}{}",
            "a".repeat(100_000)
        )),
    );
}

fn boxes() {
    let glyph = zigzag(4, 900);
    let tables = [(b"loca", longs(&[0, 0, glyph.len()])), (b"glyf", glyph)];
    let head = HEAD.replace(",1,3,3,2,", ",3,300,300,2,");
    let text = event(&format!(
        "{{\\u1\\s1\\q2\\fs900\\fsp-300\\frz30\\fry40}}{}",
        "a ".repeat(100_000)
    ));
    show_text(&[font(2, &tables)], &format!("{head}{text}"));
}

fn glyphs_of_large_glyphs() {
    let mut glyphs = outline(65_000);
    glyphs.resize(glyphs.len().next_multiple_of(4), 0);
    let end = glyphs.len();
    let count = 1000;
    glyphs.extend(words(&[-1, 0, 0, 1000, 1000]));
    for i in 0..256 {
        glyphs.extend(words(&[if i < 255 { 0x23 } else { 3 }, 1, i, 0]));
    }
    let all = glyphs.len();
    let mut loca = longs(&[0, 0]);
    loca.extend(longs(&[end, all]).repeat(count + 1));
    let tables = [
        (b"loca", loca),
        (b"glyf", glyphs),
        (b"cmap", many_characters(count)),
    ];
    show(
        &[font(2 * count as i32 + 2, &tables)],
        &event(&many_letters(count as u32)),
    );
}

fn large_glyphs() {
    for by in [0, 1, 30_000] {
        let glyph = if by == 0 {
            outline(65_000)
        } else {
            zigzag(65_000, by)
        };
        let count = 5000;
        let tables = [
            (b"loca", same_outlines(count, glyph.len())),
            (b"glyf", glyph),
            (b"cmap", many_characters(count)),
        ];
        let font = font(2 * count as i32 + 2, &tables);
        show(
            &[font],
            &event(&format!("{{\\fs300}}{}", many_letters(count as u32))),
        );
    }
}

/// An index of a font with PostScript outlines, in which every second object
/// is the same.
fn index(object: &[u8], count: usize, is_second: bool) -> Vec<u8> {
    let mut index = if is_second {
        longs(&[count])
    } else {
        words(&[count as i32])
    };
    index.push(4);
    for i in 0..=count {
        index.extend(longs(&[if i % 2 == 0 { 1 } else { object.len() + 1 }]));
    }
    index.extend(object);
    index
}

fn number(value: usize) -> Vec<u8> {
    [vec![29], longs(&[value])].concat()
}

fn postscript(program: &[u8], count: usize) -> Vec<u8> {
    let glyphs = index(program, count, false);
    let head = |at: usize| {
        let top = [number(at), vec![17]].concat();
        [
            vec![1, 0, 4, 4],
            index(b"A", 1, false),
            index(&top, 1, false),
            words(&[0, 0]),
        ]
        .concat()
    };
    [head(head(0).len()), glyphs].concat()
}

fn large_postscript_glyphs() {
    let count = 5000;
    let line: &[u8] = &[140, 139, 5, 138, 139, 5];
    let curves: &[u8] = &[189, 89, 189, 89, 6];
    for part in [line, curves] {
        let program = [vec![139, 139, 21], part.repeat(200_000 / part.len())].concat();
        let tables = [
            (b"CFF ", postscript(&program, 2 * count + 2)),
            (b"cmap", many_characters(count)),
        ];
        show(
            &[font(2 * count as i32 + 2, &tables)],
            &event(&many_letters(count as u32)),
        );
    }
}

/// The table for the forms of a variable font.
fn forms(axes: usize, count: usize) -> Vec<u8> {
    let mut table = words(&[
        1,
        0,
        16,
        2,
        axes as i32,
        20,
        count as i32,
        4 + 4 * axes as i32,
    ]);
    for _ in 0..axes {
        table.extend(b"wght");
        table.extend(words(&[0, 0, 0, 0, 1000, 0, 0, 0]));
    }
    for i in 0..count {
        table.extend(words(&[1, 0]));
        table.extend(words(&[i as i32 + 1, 0]).repeat(axes));
    }
    table
}

/// Lists of changes with some regions, all of which count.
fn changes(axes: usize, regions: usize) -> Vec<u8> {
    let mut table = [words(&[1]), longs(&[12]), words(&[1]), longs(&[0])].concat();
    table.extend(words(&[axes as i32, regions as i32]));
    table.extend(words(&[0, 0x4000, 0x4000]).repeat(axes * regions));
    let list = table.len();
    table[8..12].copy_from_slice(&longs(&[list]));
    table.extend(words(&[1, regions as i32, regions as i32]));
    table.extend(vec![0; 4 * regions]);
    table
}

fn many_changes_of_postscript() {
    let count = 2000;
    // Chooses a list again and again.
    let program = [139, 15, 139, 16].repeat(50_000);
    let glyphs = index(&program, 2 * count + 2, true);
    let store = [words(&[0]), changes(1, 30_000)].concat();
    let private = [number(0), number(0), vec![18]].concat();
    let parts = index(&private, 1, true);
    let top = |at: [usize; 3]| {
        [
            number(at[0]),
            vec![17],
            number(at[1]),
            vec![12, 36],
            number(at[2]),
            vec![24],
        ]
        .concat()
    };
    let size = top([0; 3]).len();
    let start = 5 + size + 4;
    let at = [
        start,
        start + glyphs.len(),
        start + glyphs.len() + parts.len(),
    ];
    let head = [vec![2, 0, 5], words(&[size as i32]), top(at), longs(&[0])].concat();
    let table = [head, glyphs, parts, store].concat();
    let tables = [
        (b"CFF2", table),
        (b"cmap", many_characters(count)),
        (b"fvar", forms(1, 2)),
    ];
    show(
        &[font(2 * count as i32 + 2, &tables)],
        &event(&format!("{{\\b900}}{}", many_letters(count as u32))),
    );
}

fn measures_with_many_changes() {
    let mut table = words(&[1, 0, 0, 8, 1, 20]);
    table.extend(b"zzzz");
    table.extend(words(&[0, 0]));
    table.extend(changes(20, 500));
    let tables = [(b"MVAR", table), (b"fvar", forms(20, 256))];
    let data = collection(font(2, &tables), 256);
    show(&vec![data; 20], &event("a"));
}

fn many_tables() {
    let tables = vec![(b"zzzz", Vec::new()); 60_000];
    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = tables;
    tables.push((b"fvar", forms(1, 256)));
    let data = collection(font(2, &tables), 256);
    let text: String = (0..300)
        .map(|i| format!("{{\\b{}}}abcdefgh", 2 * i + 100))
        .collect();
    show(&[data], &event(&text));
}

fn long_dictionaries() {
    let dict = [vec![139; 300_000], number(9), number(9), vec![18]].concat();
    let glyphs = index(&[14], 3, false);
    let parts = index(&dict, 255, false);
    let top = |at: [usize; 2]| [number(at[0]), vec![17], number(at[1]), vec![12, 36]].concat();
    let head = |at| {
        [
            vec![1, 0, 4, 4],
            index(b"A", 1, false),
            index(&top(at), 1, false),
            words(&[0, 0]),
        ]
        .concat()
    };
    let start = head([0; 2]).len();
    let table = [head([start, start + glyphs.len()]), glyphs, parts].concat();
    show(
        &[collection(font(2, &[(b"CFF ", table)]), 256)],
        &event("a"),
    );
}

fn many_names() {
    let mut names = words(&[0, 300, 6 + 12 * 300]);
    for i in 0..300 {
        names.extend(words(&[3, 1, 0x409, [1, 4, 6][i as usize % 3], 256, 2 * i]));
    }
    for i in 0..500 {
        names.extend(words(&[0x4e00 + i]));
    }
    let data = collection(font(2, &[(b"name", names), (b"fvar", forms(1, 4))]), 256);
    show(&vec![data; 300], &event("a"));
}

/// Rules for all scripts, with one feature that has all of the lookups, which
/// are the same.
fn rules(count: i32, lookup: &[u8]) -> Vec<u8> {
    let mut table = words(&[1, 0, 10, 30, 0]);
    // One script, its usual language, and the feature.
    table.extend(words(&[1]));
    table.extend(b"DFLT");
    table.extend(words(&[8, 4, 0, 0, -1, 1, 0]));
    assert_eq!(table.len(), 30);
    table.extend(words(&[1]));
    table.extend(b"ccmp");
    table.extend(words(&[8, 0, count]));
    table.extend((0..count).flat_map(|i| words(&[i])));
    let list = table.len();
    table[8..10].copy_from_slice(&words(&[list as i32]));
    table.extend(words(&[count]));
    table.extend(words(&[2 + 2 * count]).repeat(count as usize));
    table.extend(lookup);
    table
}

/// A lookup that has the same subtable several times.
fn lookup(kind: i32, count: i32, subtable: &[u8]) -> Vec<u8> {
    let mut lookup = words(&[kind, 0, count]);
    lookup.extend(words(&[6 + 2 * count]).repeat(count as usize));
    lookup.extend(subtable);
    lookup
}

const ALL_GLYPHS: [i32; 5] = [2, 1, 0, 0xffff, 0];

fn many_lookups_and_runs() {
    let single = [words(&[1, 6, 0]), words(&ALL_GLYPHS)].concat();
    let text = "{\\fs9}ab{\\fs8}ab".repeat(12_000);
    show(
        &[font(2, &[(b"GSUB", rules(4000, &lookup(1, 1, &single)))])],
        &event(&text),
    );
    show(
        &[font(2, &[(b"GPOS", rules(4000, &lookup(1, 1, &single)))])],
        &event(&text),
    );
    let text = "{\\fs9}ab{\\fs8}ab\\N".repeat(20);
    show(
        &[font(2, &[(b"GSUB", rules(4000, &lookup(1, 1, &single)))])],
        &event(&text).repeat(500),
    );
}

/// A rule for a sequence of any glyphs that applies lookups at its start.
fn sequence(length: i32, actions: &[i32]) -> Vec<u8> {
    let start = 6 + 2 * length + 2 * actions.len() as i32;
    let mut table = words(&[3, length, actions.len() as i32 / 2]);
    table.extend(words(&[start]).repeat(length as usize));
    table.extend(words(actions));
    table.extend(words(&ALL_GLYPHS));
    table
}

fn rules_that_use_rules() {
    let actions: Vec<i32> = (0..64).flat_map(|i| [i % 9, i]).collect();
    let table = rules(3000, &lookup(5, 3, &sequence(10, &actions)));
    let font = font(2, &[(b"GSUB", table)]);
    show(
        std::slice::from_ref(&font),
        &event(&"abcdefghij".repeat(3000)),
    );
    show(
        std::slice::from_ref(&font),
        &event(&"{\\fs9}abcdefghijklmn{\\fs8}abcdefghijklmn".repeat(1000)),
    );
    show(&[font], &event("abcdefghijklmn").repeat(3000));
}

fn rules_that_make_text_longer() {
    let mut multiple = words(&[1, 8, 1, 18]);
    multiple.extend(words(&ALL_GLYPHS));
    multiple.extend(words(&[2, 1, 1]));
    let table = rules(3000, &lookup(2, 1, &multiple));
    show(
        &[font(2, &[(b"GSUB", table)])],
        &event(&"a".repeat(100_000)),
    );
}

fn rules_that_join_text() {
    let mut join = words(&[1, 8, 1, 18]);
    join.extend(words(&ALL_GLYPHS));
    join.extend(words(&[1, 4, 1, 2, 1]));
    let table = rules(3000, &lookup(4, 1, &join));
    let font = font(2, &[(b"GSUB", table)]);
    show(std::slice::from_ref(&font), &event(&"a".repeat(100_000)));
    show(
        &[font],
        &event(&("a".to_owned() + &"\u{301}".repeat(100_000))),
    );
}

fn marks_with_rules() {
    // A mark can be on every glyph, but there are only marks.
    let mut table = words(&[1, 12, 12, 1, 22, 28]);
    table.extend(words(&ALL_GLYPHS));
    table.extend(words(&[1, 0, 12]));
    table.extend(words(&[1, 6, 0, 1, 5, 5]));
    let table = rules(4000, &lookup(4, 2, &table));
    let mut table = table;
    table[32..36].copy_from_slice(b"mark");
    show(
        &[font(2, &[(b"GPOS", table)])],
        &event(&("a".to_owned() + &"\u{301}".repeat(60_000))),
    );
}

fn letters_that_connect() {
    // Each letter starts where the one before it ends, and the rules take
    // turns in which of the two stays on the line.
    let mut table = words(&[1, 10, 1, 20, 20]);
    table.extend(words(&ALL_GLYPHS));
    table.extend(words(&[1, 5, 5]));
    let mut table = rules(4000, &lookup(3, 1, &table));
    let all = table.len();
    let last = [words(&[3, 1, 1, 8]), table[all - 26..].to_vec()].concat();
    let list = usize::from(u16::from_be_bytes([table[8], table[9]]));
    for i in (0..4000).step_by(2) {
        let at = list + 2 + 2 * i;
        table[at..at + 2].copy_from_slice(&words(&[(all - list) as i32]));
    }
    table.extend(last);
    table[32..36].copy_from_slice(b"curs");
    show(
        &[font(2, &[(b"GPOS", table)])],
        &event(&"a".repeat(100_000)),
    );
}

fn features_with_many_conditions() {
    let mut table = rules(
        1,
        &lookup(1, 1, &[words(&[1, 6, 0]), words(&ALL_GLYPHS)].concat()),
    );
    let start = table.len();
    table[..4].copy_from_slice(&words(&[1, 1]));
    // The header gets longer, but nothing is lost: nobody looks at the list of
    // scripts before it is found.
    table.splice(10..10, longs(&[start + 4]));
    for at in [4, 6, 8] {
        let old = i32::from(u16::from_be_bytes([table[at], table[at + 1]]));
        table[at..at + 2].copy_from_slice(&words(&[old + 4]));
    }
    let count = 4000;
    table.extend(words(&[1, 0]));
    table.extend(longs(&[count]));
    table.extend(longs(&[8 + 8 * count, 0]).repeat(count));
    // All conditions are true but the last one.
    let conditions = 60_000;
    table.extend(words(&[conditions - 1]));
    let size = 2 + 4 * (conditions as usize - 1);
    table.extend(longs(&[size]).repeat(conditions as usize - 2));
    table.extend(longs(&[size + 8]));
    table.extend(words(&[1, 0, -0x4000, 0x4000, 1, 0, 0x4000, -0x4000]));
    let font = font(2, &[(b"GSUB", table), (b"fvar", forms(1, 2))]);
    show(&[font], &event(&"{\\fs9}ab{\\fs8}ab".repeat(12_000)));
}

fn many_subtables() {
    let single = [words(&[1, 6, 0]), words(&ALL_GLYPHS)].concat();
    let table = rules(4000, &lookup(1, 15_000, &single));
    let data = collection(font(2, &[(b"GSUB", table), (b"fvar", forms(1, 4))]), 256);
    let text: String = (0..1000).map(|i| format!("{{\\b{}}}a", i + 100)).collect();
    show(&vec![data; 5], &event(&text));
}

fn separated_vowels() {
    let single = [words(&[1, 6, 0]), words(&ALL_GLYPHS)].concat();
    let mut table = rules(1, &lookup(1, 1, &single));
    table[12..16].copy_from_slice(b"dev2");
    show(
        &[font(2, &[(b"GSUB", table)])],
        &event(&"\u{905}\u{93e}".repeat(60_000)),
    );
}

/// Outlines that change in every form of a font.
fn moving_points(axes: usize, tuples: i32) -> Vec<u8> {
    let mut glyph = words(&[tuples, 4 + 4 * tuples]);
    glyph.extend(words(&[0, 0]).repeat(tuples as usize));
    glyph.extend([0]);
    // No changes, 64 points at a time.
    glyph.extend([0xbf].repeat(5000));
    glyph.resize(glyph.len().next_multiple_of(4), 0);
    let mut table = [
        words(&[1, 0, axes as i32, 1]),
        longs(&[36]),
        words(&[2, 1]),
        longs(&[36 + 2 * axes]),
    ]
    .concat();
    table.extend(longs(&[0, 0, glyph.len()]));
    table.resize(36, 0);
    table.extend(words(&[0]).repeat(axes));
    table.extend(glyph);
    table
}

fn glyphs_of_changing_glyphs() {
    let mut glyphs = outline(60_000);
    glyphs.resize(glyphs.len().next_multiple_of(4), 0);
    let end = glyphs.len();
    let count = 200;
    glyphs.extend(words(&[-1, 0, 0, 1000, 1000]));
    for i in 0..256 {
        glyphs.extend(words(&[if i < 255 { 0x23 } else { 3 }, 1, i, 0]));
    }
    let mut loca = longs(&[0, 0]);
    loca.extend(longs(&[end, glyphs.len()]).repeat(count + 1));
    for (axes, tuples) in [(1, 4000), (3000, 4000)] {
        let tables = [
            (b"loca", loca.clone()),
            (b"glyf", glyphs.clone()),
            (b"cmap", many_characters(count)),
            (b"fvar", forms(axes, 2)),
            (b"gvar", moving_points(axes, tuples)),
        ];
        show(
            &[font(2 * count as i32 + 2, &tables)],
            &event(&format!("{{\\b900}}{}", many_letters(count as u32))),
        );
    }
}

/// Lines of text that stand at all angles, which is a lot to draw. They are the
/// same each time.
fn turned_lines(count: u32, sizes: std::ops::Range<u32>, blur: u32) -> String {
    let mut seed = 1u32;
    let mut random = |range: std::ops::Range<u32>| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        range.start + (seed >> 8) % range.len() as u32
    };
    let mut events = HEAD.to_owned();
    for i in 0..count {
        let (x, y, angle) = (random(0..1920), random(0..1080), random(0..360));
        let (blur, size, color) = (random(0..blur), random(sizes.clone()), random(0..1 << 24));
        events += &event(&format!(
            "{{\\pos({x},{y})\\frz{angle}\\blur{blur}\\fs{size}\\c&H{color:X}&}}Whiplash and Moonforge meet Calypso at the harbour {i}"
        ));
    }
    events
}

/// Pictures that are full, but honest, have everything at once.
#[test]
fn nothing_is_missing() {
    let glyph = zigzag(4, 900);
    let tables = [
        (b"loca", longs(&[0, 0, glyph.len()])),
        (b"glyf", glyph),
        (b"hmtx", words(&[600, 0])),
    ];
    let font = font(2, &tables);
    for script in [turned_lines(100, 60..200, 6), turned_lines(500, 20..30, 2)] {
        let script = Script::parse(script.as_bytes());
        let [some, all] = [true, false].map(|is_limited| {
            let mut renderer = Renderer::new(1920, 1080);
            if !is_limited {
                renderer.set_limit(None);
            }
            renderer.add_font(&font);
            renderer.render(&script, 1000)
        });
        assert!(some == all);
    }
}

macro_rules! tests {
    ($($name:ident)*) => {
        mod all {
            $(#[test] fn $name() { super::soon(super::$name); })*
        }
    };
}

tests! {
    styles_for_every_tag headers_for_every_format many_events_at_once many_slow_events
    other_events_at_once long_text long_words long_text_of_different_letters
    missing_letters_and_many_fonts missing_letters_in_many_formats many_wanted_fonts
    nested_directions marks_without_end nested_changes wide_outlines many_drawings slow_clips
    large_masks many_large_layers many_moving_events many_large_boxes crowded_outlines boxes glyphs_of_large_glyphs large_glyphs
    large_postscript_glyphs many_changes_of_postscript measures_with_many_changes many_tables
    long_dictionaries many_names many_lookups_and_runs rules_that_use_rules
    rules_that_make_text_longer rules_that_join_text marks_with_rules letters_that_connect
    features_with_many_conditions many_subtables
    separated_vowels glyphs_of_changing_glyphs
}
