//! Whole scripts through the public interface.

use ass_tracer::*;

const SAMPLE: &str = "\
[Script Info]
; made up for this test
Title: Whiplash
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080
LayoutResX: 1920
LayoutResY: 1080
WrapStyle: 2
ScaledBorderAndShadow: yes
YCbCr Matrix: TV.709

[Aegisub Project Garbage]
Last Style Storage: Default

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Moonforge Sans,72,&H00FFFFFF,&H000000FF,&H00102030,&H80000000,-1,0,0,0,100,95.5,1.5,0,1,3,1.5,2,60,61,62,1
Style: Sign,Calypso,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,-1,-1,-1,100,100,0,45,3,0,0,8,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 1,0:00:01.00,0:00:03.50,Default,Calypso,0,5,0,,Hello, {\\i1}you{\\i0}, there
Comment: 0,0:00:04.00,0:00:05.00,Sign,,0,0,0,Banner;20,note
";

#[test]
fn whole_script() {
    let script = Script::parse(SAMPLE.as_bytes());
    assert_eq!(script.warnings, []);

    let info = &script.info;
    assert_eq!(info.play_res(), (1920, 1080));
    assert_eq!(info.layout_res, Some((1920, 1080)));
    assert_eq!(info.wrap_style, WrapStyle::None);
    assert!(info.scaled_border_and_shadow);
    assert_eq!(info.kerning, None);
    assert_eq!(info.header("ycbcr matrix"), Some("TV.709"));
    assert_eq!(info.header("Last Style Storage"), None);

    assert_eq!(script.styles.len(), 2);
    let style = &script.styles[0];
    assert_eq!(style.font_name, "Moonforge Sans");
    assert_eq!(style.font_size, 72.0);
    assert_eq!(
        style.outline_color.rgb,
        Rgb {
            r: 0x30,
            g: 0x20,
            b: 0x10
        }
    );
    assert_eq!(style.shadow_color.alpha, 0x80);
    assert_eq!((style.weight, style.italic), (700, false));
    assert_eq!((style.scale_x, style.scale_y), (1.0, 0.955));
    assert_eq!(
        (style.margin_l, style.margin_r, style.margin_v),
        (60, 61, 62)
    );
    let sign = script.style("Sign");
    assert_eq!(sign.weight, 400);
    assert!(sign.italic && sign.underline && sign.strike_out);
    assert_eq!(sign.angle, 45.0);
    assert_eq!(sign.border_style, BorderStyle::Box);
    assert_eq!(sign.alignment, 8);

    let mut expected = Event::default();
    expected.layer = 1;
    expected.start = 1000;
    expected.end = 3500;
    expected.style = "Default".into();
    expected.name = "Calypso".into();
    expected.margin_r = 5;
    expected.text = r"Hello, {\i1}you{\i0}, there".into();
    assert_eq!(script.events[0], expected);
    assert!(script.events[1].comment);
    assert_eq!(script.events[1].read_order, 1);
}

#[test]
fn encodings_and_line_endings_do_not_matter() {
    let text = SAMPLE.replace("Hello", "Ahoj, světe 🎬");
    let expected = Script::parse(text.as_bytes());
    let with_mark = format!("\u{feff}{text}");
    let le: Vec<u8> = with_mark
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let be: Vec<u8> = with_mark
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    assert_eq!(Script::parse(with_mark.as_bytes()), expected);
    assert_eq!(Script::parse(&le), expected);
    assert_eq!(Script::parse(&be), expected);
    assert_eq!(
        Script::parse(text.replace('\n', "\r\n").as_bytes()),
        expected
    );
    assert_eq!(Script::parse(text.replace('\n', "\r").as_bytes()), expected);
}

#[test]
fn invalid_unicode_is_reported() {
    let script = Script::parse(b"[Script Info]\nTitle: \xe8\n");
    assert_eq!(script.info.header("Title"), Some("\u{fffd}"));
    assert_eq!(script.warnings.len(), 1);
    let warning = &script.warnings[0];
    assert_eq!((warning.line, warning.kind), (1, WarningKind::Encoding));
}

#[test]
fn old_ssa() {
    let script = Script::parse(
        b"[Script Info]\nScriptType: v4.00\n[V4 Styles]\n\
        Style: Default,Arial,20,65535,255,1,8421504,-1,0,1,2,3,6,30,30,10,0,0\n\
        [Events]\nDialogue: Marked=0,0:00:01.00,0:00:02.00,*Default,,0000,0000,0000,,Hi, you\n",
    );
    assert_eq!(script.warnings, []);
    let style = script.style(&script.events[0].style);
    assert_eq!(
        style.primary.rgb,
        Rgb {
            r: 255,
            g: 255,
            b: 0
        }
    );
    let gray = Rgb {
        r: 128,
        g: 128,
        b: 128,
    };
    assert_eq!(
        (style.outline_color.rgb, style.outline_color.alpha),
        (gray, 0)
    );
    assert_eq!(
        (style.shadow_color.rgb, style.shadow_color.alpha),
        (gray, 128)
    );
    assert_eq!(style.alignment, 8);
    assert_eq!(script.events[0].layer, 0);
    assert_eq!(script.events[0].text, "Hi, you");
}

#[test]
fn fields_follow_the_format_line() {
    let script = Script::parse(
        b"[V4+ Styles]\nFormat: Fontsize, Name, PrimaryColor\nStyle: 33, A, &H000000FF, junk\n\
        [Events]\nFormat: End, Start, Actor, Text\nDialogue: 0:00:02.00,0:00:01.00,Calypso, a, b \n",
    );
    let style = script.named_style("A").unwrap();
    assert_eq!(style.font_size, 33.0);
    assert_eq!(style.primary.rgb, Rgb { r: 255, g: 0, b: 0 });
    assert_eq!(style.font_name, "Arial");
    let event = &script.events[0];
    assert_eq!((event.start, event.end), (1000, 2000));
    assert_eq!(event.name, "Calypso");
    assert_eq!(event.text, " a, b ");
}

#[test]
fn style_lookup() {
    let script = Script::parse(
        b"[V4+ Styles]\nStyle: Default,One\nStyle: Sign,Two\nStyle: **Sign,Three\n\
        Style: Sign ,Four\n",
    );
    let font = |name| script.style(name).font_name.clone();
    assert_eq!(font("Sign"), "Three");
    assert_eq!(font("*Sign"), "Three");
    assert_eq!(font("Sign "), "Four");
    assert_eq!(font("*DEFAULT"), "One");
    assert_eq!(font("sign"), "One");
    // These have to be exact.
    assert_eq!(script.named_style("sign"), None);
    assert_eq!(script.named_style("*Sign"), None);
    assert_eq!(script.named_style("DEFAULT"), None);

    // There is always a style with the name "Default".
    let script = Script::parse(b"[V4+ Styles]\nStyle: default,One\nStyle: ,Two\n");
    assert_eq!(script.style("any").font_name, "Two");
    let script = Script::parse(b"[V4+ Styles]\nStyle: default,One\n");
    assert_eq!(*script.style("default"), Style::default());
    assert_eq!(*script.named_style("Default").unwrap(), Style::default());
}

#[test]
fn missing_fields_are_zero() {
    let script = Script::parse(b"[V4+ Styles]\nFormat: Name, Fontname\nStyle: Sign, Calypso\n");
    let style = script.style("Sign");
    assert_eq!(style.font_name, "Calypso");
    let zero = [style.font_size, style.outline, style.shadow, style.spacing];
    assert_eq!(zero, [0.0; 4]);
    assert_eq!((style.scale_x, style.scale_y), (1.0, 1.0));
    assert_eq!((style.weight, style.alignment, style.margin_v), (400, 1, 0));
}

#[test]
fn strange_sections() {
    // The second event has a line break inside. The part after it looks like
    // the header of a section, and so does a part of the title.
    let script = Script::parse(
        "[Script Info]\nTitle: Calypso\n[Whiplash] Moonforge\nPlayResX: 640\nOther: 1\n\
        [EVENTS] of the day\nDialogue: 0,0:00:01.00,0:00:02.00,,,0,0,0,,One\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,,,0,0,0,,Two\n[sighs] and more\n\
        \u{feff}Dialogue: 0,0:00:01.00,0:00:02.00,,,0,0,0,,Three\n[Extradata]\nData: 1\n"
            .as_bytes(),
    );
    assert_eq!(script.warnings, []);
    assert_eq!(script.info.play_res_x, Some(640));
    assert_eq!(script.info.header("Other"), None);
    let texts: Vec<_> = script.events.iter().map(|event| &event.text).collect();
    assert_eq!(texts, ["One", "Two", "Three"]);
}

#[test]
fn the_type_of_the_script() {
    // Only in the newer one the first number of an event is its layer.
    let layer = |kind: &str| {
        let text = format!(
            "[V4 Styles]\n[Script Info]\nScriptType: {kind}\n[Events]\n\
            Dialogue: 7,0:00:01.00,0:00:02.00,,,0,0,0,,x\n"
        );
        Script::parse(text.as_bytes()).events[0].layer
    };
    assert_eq!(["v4.00+", "V4.00+ ", "4.00+"].map(layer), [7; 3]);
    assert_eq!(["v4.00", "4.00", "v4.00++", "v5", ""].map(layer), [0; 5]);
}

#[test]
fn outlines_are_scaled_for_scripts_that_expect_it() {
    let is_scaled = |text: &str| Script::parse(text.as_bytes()).info.scaled_border_and_shadow;
    let usual = SAMPLE.replace("ScaledBorderAndShadow: yes\n", "");
    assert!(!is_scaled(&usual));
    assert!(!is_scaled(&usual.replace("Name, MarginL", "actor,MarginL")));
    // Unusual fields.
    let unusual = usual.replace("Layer, Start", "Start");
    assert!(is_scaled(&unusual));
    let no = "WrapStyle: 2\nScaledBorderAndShadow: no\n";
    assert!(!is_scaled(&unusual.replace("WrapStyle: 2\n", no)));

    // What FFmpeg made out of other subtitles.
    let converted = "[Script Info]\n; Script generated by FFmpeg/Lavc57.24.102\n\
        ScriptType: v4.00+\nPlayResX: 384\nPlayResY: 288\n[V4+ Styles]\n\
        Style: Default,Arial,16\n[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    assert!(is_scaled(converted));
    assert!(is_scaled(&converted.replace("[V4", "Title: Calypso\n[V4")));
    for (from, to) in [
        ("[V4", "WrapStyle: 0\n[V4"),
        ("PlayResY: 288\n", ""),
        ("FFmpeg", "Whiplash"),
        ("Style: Default", "Style: Sign"),
        ("[Events]", "Style: Sign,Arial,16\n[Events]"),
        ("Format: ", "Comment: "),
    ] {
        assert!(
            !is_scaled(&converted.replace(from, to)),
            "{from:?} to {to:?}"
        );
    }
}

#[test]
fn broken_lines_are_skipped_and_reported() {
    let script = Script::parse(
        b"stray\n[Events]\nFormat: Start, End\nnonsense\nDialogue: 0,x,0:00:02.00,,,,,,,a\n\
        Dialogue: 0,0:00:01.00\nDialogue: 0,0:00:01.00,0:00:02.00,,,0,0,0,,ok\nWhat: 1\n",
    );
    let warnings: Vec<_> = script.warnings.iter().map(|w| (w.line, w.kind)).collect();
    assert_eq!(
        warnings,
        [
            (3, WarningKind::BadFormat),
            (4, WarningKind::UnknownLine),
            (5, WarningKind::BadTime),
            (6, WarningKind::BadTime),
            (8, WarningKind::UnknownLine),
        ]
    );
    assert_eq!(script.events.len(), 1);
    assert_eq!(script.events[0].text, "ok");
}

#[test]
fn embedded_files() {
    // The second line of data looks like a section, the third like a comment.
    let script = Script::parse(
        b"[Fonts]\nfontname: moonforge_0.ttf\n!!%!\n[AB]\n;!!!\n\nfontname: b.ttf\n!!%!\n\
        [Graphics]\nfilename: c.png\n!!\n[Events]\nDialogue: 0,0:00:00.00,0:00:01.00,,,0,0,0,,x\n",
    );
    assert_eq!(script.fonts.len(), 2);
    assert_eq!(script.fonts[0].name, "moonforge_0.ttf");
    assert_eq!(
        script.fonts[0].data,
        [0, 1, 0, 0xea, 0x08, 0x7c, 0x68, 0, 0]
    );
    assert_eq!(script.fonts[1].data, [0, 1, 0]);
    assert_eq!(script.graphics[0].data, [0]);
    assert_eq!(script.events.len(), 1);
}

#[test]
fn matroska_packets() {
    let event = Event::from_matroska(b"7,2,Sign,,0,0,30,,Hello, {\\b1}you\r\n", 5000, 1500);
    let mut expected = Event::default();
    expected.read_order = 7;
    expected.layer = 2;
    expected.start = 5000;
    expected.end = 6500;
    expected.style = "Sign".into();
    expected.margin_v = 30;
    expected.text = r"Hello, {\b1}you".into();
    assert_eq!(event, Some(expected));
    assert_eq!(Event::from_matroska(b"1,2,Sign", 0, 1), None);
    assert_eq!(Event::from_matroska(b"", 0, 1), None);
    let late = Event::from_matroska(b"1,0,,,,,,,", i64::MAX, 5).unwrap();
    assert_eq!(late.end, i64::MAX);
}

/// Damages a script in many ways. Nothing may panic or hang.
#[test]
fn damaged_scripts() {
    let sample = format!(
        "{SAMPLE}Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,Scroll up;1;2;3,\
        {{\\t(0,100,2,\\clip(2,m 0 0 b 1 1 2 2 3 3 s 1 1 2 2 3 3 c)\\fs+3)\\move(1,2,3,4,5,6)\
        \\fade(1,2,3,4,5,6,7)\\kf30\\3c&HFF&\\p1}}m 0 0 l 5.5 -1e3\\N{{\\p0\\r}}ž\\h\n\
        [Fonts]\nfontname: a.ttf\n!!%!!!\n"
    );
    let pieces: [&[u8]; 12] = [
        b"\\",
        b"{",
        b"}",
        b"(",
        b")",
        b",",
        b"\\t(",
        b"-",
        b"99999999999999999999",
        b"\n",
        b"\xff",
        b":",
    ];
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % limit as u64) as usize
    };
    for _ in 0..20_000 {
        let mut data = sample.clone().into_bytes();
        for _ in 0..=random(8) {
            if data.is_empty() {
                break;
            }
            let at = random(data.len());
            match random(4) {
                0 => data[at] = random(256) as u8,
                1 => drop(data.drain(at..(at + random(40)).min(data.len()))),
                2 => drop(data.splice(at..at, pieces[random(pieces.len())].iter().copied())),
                _ if random(10) == 0 => data.truncate(at + 1),
                _ => {}
            }
        }
        let script = Script::parse(&data);
        for event in &script.events {
            parse_text(&event.text);
            event.effect();
            script.style(&event.style);
        }
        Event::from_matroska(&data, 0, 1);
    }
}
