//! Formats many files, for the scripts in `tools`.
//!
//! Reads lines of `edition <tab> input <tab> output` and writes the formatted text to `output`,
//! or what is wrong to `output` with `.err` appended. Instead of an edition there can be a
//! configuration file, whose unstable options are followed too.
//!
//! `batch <threads> check` writes only what is wrong, which here is also a text that changes when
//! it is formatted again, and tokens between which there is more than whitespace and comments.
//!
//! `batch <threads> hash` writes nothing, but prints a hash of what comes out for each input, to
//! compare two versions, and with `time` as another argument also the microseconds it took.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::BufRead;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use igel_fmt::config::{Config, Edition};
use igel_fmt::format_text;
use igel_fmt::syntax::lexer::lex;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let threads = std::env::args().nth(1).map_or(1, |n| n.parse().unwrap());
    let lines: Vec<String> = std::io::stdin()
        .lock()
        .lines()
        .map_while(Result::ok)
        .collect();
    let has_arg = |name| std::env::args().skip(2).any(|arg| arg == name);
    let (is_check, is_hash, is_time) = (has_arg("check"), has_arg("hash"), has_arg("time"));
    let next = AtomicUsize::new(0);
    let work = || {
        while let Some(line) = lines.get(next.fetch_add(1, Ordering::Relaxed)) {
            let start = Instant::now();
            if is_hash {
                let hash = hash_of_output(line);
                let input = line.split('\t').nth(1).unwrap_or_default();
                if is_time {
                    println!("{} {hash:016x} {input}", start.elapsed().as_micros());
                } else {
                    println!("{hash:016x} {input}");
                }
                continue;
            }
            format_file(line, is_check);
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

fn hash_of_output(line: &str) -> u64 {
    let mut fields = line.split('\t');
    let edition: Edition = fields.next().unwrap().parse().unwrap();
    let mut hasher = DefaultHasher::new();
    let text = std::fs::read_to_string(fields.next().unwrap()).unwrap_or_default();
    match format_text(&text, &Config::new(edition)) {
        Ok(formatted) => {
            formatted.text.hash(&mut hasher);
            format!("{:?}", formatted.warnings).hash(&mut hasher);
        }
        Err(e) => e.to_string().hash(&mut hasher),
    }
    hasher.finish()
}

fn format_file(line: &str, is_check: bool) {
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
        .and_then(|text| {
            if is_check {
                check_tokens(&text, config.edition())?;
            }
            let formatted = format_text(&text, &config).map_err(|e| e.to_string())?;
            if is_check {
                let again = format_text(&formatted.text, &config);
                let again = again.map_err(|e| format!("the output is refused: {e}"))?;
                if again.text != formatted.text {
                    return Err(format!(
                        "not idempotent{}",
                        first_change(&formatted.text, &again.text)
                    ));
                }
            }
            Ok(formatted)
        });
    match result {
        Ok(_) if is_check => Ok(()),
        Ok(formatted) => std::fs::write(output, formatted.text),
        Err(message) => std::fs::write(format!("{output}.err"), message),
    }
    .unwrap();
}

/// The first lines that are not the same.
fn first_change(old: &str, new: &str) -> String {
    let mut lines = old.lines().zip(new.lines()).enumerate();
    match lines.find(|(_, (a, b))| a != b) {
        Some((i, (a, b))) => format!(" in line {}\n- {a}\n+ {b}", i + 1),
        None => ": more or fewer lines".to_string(),
    }
}

fn check_tokens(text: &str, edition: Edition) -> Result<(), String> {
    let Ok(tokens) = lex(text.into(), edition) else {
        return Ok(());
    };
    let mut end = 0;
    for (i, token) in tokens.tokens.iter().enumerate() {
        let lo = token.span.lo().to_usize();
        let gap = text.get(end..lo).ok_or("tokens overlap")?;
        // A byte order mark, `#!` line and frontmatter come before the first one.
        if i > 0 && !is_blank(gap) {
            return Err(format!("no token has {gap:?}"));
        }
        end = token.span.hi().to_usize();
    }
    if is_blank(&text[end..]) {
        Ok(())
    } else {
        Err("the end is in no token".to_string())
    }
}

/// Whether there is nothing but whitespace and comments.
fn is_blank(mut gap: &str) -> bool {
    loop {
        gap = gap.trim_start();
        if gap.starts_with("//") {
            gap = gap.split_once('\n').map_or("", |(_, rest)| rest);
        } else if gap.starts_with("/*") {
            let mut depth = 0;
            let mut end = 0;
            loop {
                match gap.get(end..).map(str::as_bytes) {
                    Some([b'/', b'*', ..]) => (depth, end) = (depth + 1, end + 2),
                    Some([b'*', b'/', ..]) => (depth, end) = (depth - 1, end + 2),
                    Some([]) => return false,
                    _ => end += 1,
                }
                if depth == 0 {
                    break;
                }
            }
            gap = &gap[end..];
        } else {
            return gap.is_empty();
        }
    }
}
