//! Prints what the parser makes of a script: `cargo run --example dump file.ass`

use std::process::ExitCode;

use ass_tracer::{Script, parse_text};

fn main() -> ExitCode {
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("usage: dump FILE");
        return ExitCode::FAILURE;
    };
    let data = match std::fs::read(&path) {
        Ok(data) => data,
        Err(error) => {
            eprintln!("cannot read the file: {error}");
            return ExitCode::FAILURE;
        }
    };
    let script = Script::parse(&data);
    println!("{:#?}\n{:#?}", script.info, script.styles);
    for file in script.fonts.iter().chain(&script.graphics) {
        println!("embedded: {} ({} bytes)", file.name, file.data.len());
    }
    for event in &script.events {
        println!(
            "{} {}..{} {:?} {:?}",
            if event.comment { "comment" } else { "event" },
            event.start,
            event.end,
            event.style,
            event.effect(),
        );
        for item in parse_text(&event.text) {
            println!("    {item:?}");
        }
    }
    for warning in &script.warnings {
        println!("line {}: {:?}", warning.line, warning.kind);
    }
    ExitCode::SUCCESS
}
