//! Checks the parser: every file must be readable.
use igel_fmt::syntax::{lexer, parser::Parser, symbol::Edition};
use std::io::BufRead;
use std::rc::Rc;
fn main() {
    let lines: Vec<String> = std::io::stdin()
        .lock()
        .lines()
        .map(Result::unwrap)
        .collect();
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            for l in lines {
                let f: Vec<&str> = l.split('\t').collect();
                let ed = match f[0] {
                    "2015" => Edition::Edition2015,
                    "2018" => Edition::Edition2018,
                    "2021" => Edition::Edition2021,
                    _ => Edition::Edition2024,
                };
                let Ok(src) = std::fs::read_to_string(f[1]) else {
                    std::fs::write(format!("{}.err", f[2]), "utf8").unwrap();
                    continue;
                };
                let src = src.trim_start_matches('\u{feff}').replace("\r\n", "\n");
                let r = lexer::lex(Rc::from(src.as_str()), ed)
                    .and_then(|b| Parser::new(Rc::new(b)).parse_crate());
                match r {
                    Ok(_) => std::fs::write(f[2], "").unwrap(),
                    Err(e) => {
                        let line = src.as_bytes()[..e.span.lo().to_usize().min(src.len())]
                            .iter()
                            .filter(|b| **b == b'\n')
                            .count()
                            + 1;
                        std::fs::write(format!("{}.err", f[2]), format!("{line}: {}", e.message))
                            .unwrap()
                    }
                }
            }
        })
        .unwrap()
        .join()
        .unwrap();
}
