//! Formats many files, for `tools/compare.py`.
//!
//! Reads lines of `edition <tab> input <tab> output` and writes the formatted text to `output`,
//! or what is wrong to `output` with `.err` appended.

use std::io::BufRead;
use std::sync::atomic::{AtomicUsize, Ordering};

use igel_fmt::config::{Config, Edition};
use igel_fmt::format_text;

fn main() {
    let threads = std::env::args().nth(1).map_or(1, |n| n.parse().unwrap());
    if std::env::var_os("SHOW_PANICS").is_none() {
        std::panic::set_hook(Box::new(|_| ()));
    }
    let lines: Vec<String> = std::io::stdin().lock().lines().map_while(Result::ok).collect();
    let next = AtomicUsize::new(0);
    let work = || {
        while let Some(line) = lines.get(next.fetch_add(1, Ordering::Relaxed)) {
            format_file(line);
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let thread = std::thread::Builder::new().stack_size(256 << 20);
            thread.spawn_scoped(scope, work).unwrap();
        }
    });
}

fn format_file(line: &str) {
    let fields: Vec<&str> = line.split('\t').collect();
    let [edition, input, output] = fields[..] else {
        panic!("not three fields: {line}");
    };
    let edition = match edition {
        "2015" => Edition::Edition2015,
        "2018" => Edition::Edition2018,
        "2021" => Edition::Edition2021,
        _ => Edition::Edition2024,
    };
    let result = std::fs::read_to_string(input)
        .map_err(|e| e.to_string())
        .and_then(|text| format_text(&text, &Config::new(edition)).map_err(|e| e.to_string()));
    match result {
        Ok(formatted) => std::fs::write(output, formatted.text),
        Err(message) => std::fs::write(format!("{output}.err"), message),
    }
    .unwrap();
}
