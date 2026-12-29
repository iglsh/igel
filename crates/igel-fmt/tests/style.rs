//! `source` formatted in an edition gives the file of the same name in `expected`, whose layout is
//! that of rustfmt.

use std::fs;
use std::path::Path;

use igel_fmt::config::{Config, Edition};
use igel_fmt::format_text;

fn check(edition: &str) {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let config = Config::new(edition.parse::<Edition>().unwrap());
    for entry in fs::read_dir(tests.join("expected").join(edition)).unwrap() {
        let target = entry.unwrap().path();
        let name = target.file_name().unwrap();
        let source = fs::read_to_string(tests.join("source").join(name)).unwrap();
        let expected = fs::read_to_string(&target).unwrap();
        for text in [&source, &expected] {
            let formatted = format_text(text, &config).unwrap();
            assert!(formatted.warnings.is_empty(), "{:?}", formatted.warnings);
            assert!(
                formatted.text == expected,
                "{}, edition {edition}:\n{}",
                name.display(),
                formatted.text
            );
        }
    }
}

#[test]
fn edition_2018() {
    check("2018");
}

#[test]
fn edition_2024() {
    check("2024");
}

#[test]
fn line_endings_and_byte_order_mark_stay() {
    let config = Config::new(Edition::Edition2021);
    let format = |text| format_text(text, &config).unwrap().text;
    assert_eq!(
        format("fn f(){}\r\nfn g(){}\r\n"),
        "fn f() {}\r\nfn g() {}\r\n"
    );
    assert_eq!(format("fn f(){}\nfn g(){}"), "fn f() {}\nfn g() {}\n");
    assert_eq!(format("\u{feff}fn f() {}\r\n"), "\u{feff}fn f() {}\r\n");
    // Nothing to go by: those of the system, as rustfmt does.
    let native = if cfg!(windows) { "\r\n" } else { "\n" };
    assert_eq!(format(""), native);
    assert_eq!(format("fn f(){}"), format!("fn f() {{}}{native}"));
}

#[test]
fn stable_options() {
    let format = |options: &str, text| {
        let (config, problems) = Config::from_toml(options, Some(Edition::Edition2015), false);
        assert!(problems.is_empty(), "{problems:?}");
        format_text(text, &config).unwrap().text
    };
    assert_eq!(
        format("hard_tabs = true", "fn f(){let x=1;}\n"),
        "fn f() {\n\tlet x = 1;\n}\n"
    );
    assert_eq!(
        format(
            "tab_spaces = 2\nmax_width = 30",
            "fn f(){call(argument_one,argument_two);}\n"
        ),
        "fn f() {\n  call(\n    argument_one,\n    argument_two,\n  );\n}\n"
    );
    assert_eq!(
        format("reorder_imports = false", "use b;use a;\n"),
        "use b;\nuse a;\n"
    );
    assert_eq!(
        format("newline_style = \"Windows\"", "fn f(){}\n"),
        "fn f() {}\r\n"
    );
    assert_eq!(
        format(
            "use_field_init_shorthand = true\nuse_try_shorthand = true",
            "fn f(){S{a:a};try!(b)}\n"
        ),
        "fn f() {\n    S { a };\n    b?\n}\n"
    );
    assert_eq!(
        format("disable_all_formatting = true", "fn  f(){}"),
        "fn  f(){}"
    );
}
