//! Formats many files, for the scripts in `tools`.
//!
//! Reads lines of `edition <tab> input <tab> output` and writes the formatted text to `output`,
//! or what is wrong to `output` with `.err` appended. Instead of an edition there can be a
//! configuration file, whose unstable options are followed too.

use std::io::BufRead;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use igel_fmt::config::{Config, Edition};
use igel_fmt::format_text;

fn main() {
    let threads = std::env::args().nth(1).map_or(1, |n| n.parse().unwrap());
    let lines: Vec<String> = std::io::stdin().lock().lines().map_while(Result::ok).collect();
    let next = AtomicUsize::new(0);
    let work = || {
        while let Some(line) = lines.get(next.fetch_add(1, Ordering::Relaxed)) {
            let start = Instant::now();
            format_file(line);
            let time = start.elapsed();
            if time > Duration::from_secs(1) {
                eprintln!("slow: {:.1} s for {line}", time.as_secs_f64());
            }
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
    let config = match edition.parse::<Edition>() {
        Ok(edition) => Config::new(edition),
        Err(()) => {
            let text = std::fs::read_to_string(edition).unwrap();
            Config::from_toml(&text, None, true).0
        }
    };
    let result = std::fs::read_to_string(input)
        .map_err(|e| e.to_string())
        .and_then(|text| format_text(&text, &config).map_err(|e| e.to_string()));
    match result {
        Ok(formatted) => std::fs::write(output, formatted.text),
        Err(message) => std::fs::write(format!("{output}.err"), message),
    }
    .unwrap();
}
