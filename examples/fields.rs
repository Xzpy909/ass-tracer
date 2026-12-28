//! Prints the fields of a script in the format of `tools/libass_dump.c`, so
//! that the two can be compared: `cargo run --example fields file.ass`

use ass_tracer::{BorderStyle, Color, Script};

fn color(c: Color) -> String {
    format!(
        "{:02x}{:02x}{:02x}{:02x}",
        c.rgb.r, c.rgb.g, c.rgb.b, c.alpha
    )
}

fn main() {
    let path = std::env::args_os().nth(1).expect("usage: fields FILE");
    let script = Script::parse(&std::fs::read(path).expect("cannot read the file"));
    let (x, y) = script.info.play_res();
    println!(
        "info {x} {y} {} {}",
        script.info.wrap_style as u8,
        u8::from(script.info.scaled_border_and_shadow)
    );
    for s in &script.styles {
        // libass counts from the bottom, 4 is the top and 8 the middle.
        let alignment = (s.alignment - 1) % 3 + 1 + [0, 8, 4][usize::from((s.alignment - 1) / 3)];
        println!(
            "style {}|{}|{:.3}|{}|{}|{}|{}|{}|{}|{}|{}|{:.3}|{:.3}|{:.3}|{:.3}|{}|{:.3}|{:.3}|{}|{}|{}|{}",
            s.name,
            s.font_name,
            s.font_size,
            color(s.primary),
            color(s.secondary),
            color(s.outline_color),
            color(s.shadow_color),
            match s.weight {
                400 => 0,
                700 => 1,
                other => other,
            },
            u8::from(s.italic),
            u8::from(s.underline),
            u8::from(s.strike_out),
            s.scale_x,
            s.scale_y,
            s.spacing,
            s.angle,
            match s.border_style {
                BorderStyle::Outline => 1,
                BorderStyle::Box => 3,
                BorderStyle::EventBox => 4,
                other => panic!("no number for {other:?}"),
            },
            s.outline,
            s.shadow,
            alignment,
            s.margin_l,
            s.margin_r,
            s.margin_v,
        );
    }
    for e in script.events.iter().filter(|e| !e.comment) {
        println!(
            "event {}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            e.layer,
            e.start,
            e.end - e.start,
            script.style(&e.style).name,
            e.name,
            e.margin_l,
            e.margin_r,
            e.margin_v,
            e.effect_text,
            e.text
        );
    }
}
