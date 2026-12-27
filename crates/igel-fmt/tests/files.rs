//! Files, and those their modules are in.

use std::fs;
use std::path::Path;

use igel_fmt::config::Edition;
use igel_fmt::{Entry, FileError, Report, format_files};

const UGLY: &str = "fn  f( ){}\n";
const NICE: &str = "fn f() {}\n";

fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    // Or a configuration further up would apply.
    fs::write(dir.path().join("rustfmt.toml"), "").unwrap();
    for (path, text) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    dir
}

fn format(dir: &Path, entry: &str, write: bool) -> Report {
    let entry = Entry {
        path: dir.join(entry),
        edition: Some(Edition::Edition2021),
    };
    format_files(&[entry], write)
}

fn read(dir: &tempfile::TempDir, path: &str) -> String {
    fs::read_to_string(dir.path().join(path)).unwrap()
}

#[test]
fn follows_modules() {
    let dir = project(&[
        (
            "src/lib.rs",
            "mod a;\nmod b;\n#[path = \"odd/name.rs\"]\nmod c;\n\
             #[cfg_attr(unix, path = \"unix.rs\")]\n#[cfg_attr(windows, path = \"windows.rs\")]\nmod os;\n\
             mod inline {\n    mod d;\n}\n#[rustfmt::skip]\nmod skipped;\n",
        ),
        ("src/a.rs", "mod  inner;\n"),
        ("src/a/inner.rs", UGLY),
        ("src/b/mod.rs", "mod  inner;\n"),
        ("src/b/inner.rs", UGLY),
        ("src/odd/name.rs", UGLY),
        ("src/unix.rs", UGLY),
        ("src/windows.rs", UGLY),
        ("src/inline/d.rs", UGLY),
        ("src/skipped.rs", UGLY),
        ("src/unused.rs", UGLY),
    ]);
    let report = format(dir.path(), "src/lib.rs", true);
    assert!(!report.has_errors(), "{:?}", report.files);
    for path in [
        "a/inner", "b/inner", "odd/name", "unix", "windows", "inline/d",
    ] {
        assert_eq!(read(&dir, &format!("src/{path}.rs")), NICE, "{path}");
    }
    assert_eq!(read(&dir, "src/a.rs"), "mod inner;\n");
    assert_eq!(read(&dir, "src/skipped.rs"), UGLY);
    assert_eq!(read(&dir, "src/unused.rs"), UGLY);
}

#[test]
fn checking_writes_nothing() {
    let dir = project(&[("lib.rs", UGLY)]);
    let report = format(dir.path(), "lib.rs", false);
    let change = report.files[0].change.as_ref().unwrap();
    assert_eq!((change.0.as_str(), change.1.as_str()), (UGLY, NICE));
    assert_eq!(read(&dir, "lib.rs"), UGLY);
}

#[test]
fn a_broken_file_does_not_stop_the_others() {
    let dir = project(&[
        ("lib.rs", "mod broken;\nmod fine;\nmod missing;\n"),
        ("broken.rs", "fn {\n"),
        ("fine.rs", UGLY),
    ]);
    let report = format(dir.path(), "lib.rs", true);
    let errors: Vec<_> = report.files.iter().flat_map(|file| &file.errors).collect();
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(
        errors
            .iter()
            .any(|e| matches!(e, FileError::Module { line: 3, .. }))
    );
    assert_eq!(read(&dir, "fine.rs"), NICE);
    assert_eq!(read(&dir, "broken.rs"), "fn {\n");
}

#[test]
fn the_nearest_configuration_applies() {
    let dir = project(&[
        ("lib.rs", "mod a;\nmod tabs;\n"),
        ("a.rs", "fn f() {\n  x\n}\n"),
        ("tabs/mod.rs", "fn f() {\n  x\n}\n"),
        (
            "tabs/.rustfmt.toml",
            "hard_tabs = true\nwrap_comments = true\n",
        ),
    ]);
    let report = format(dir.path(), "tabs/mod.rs", true);
    assert_eq!(read(&dir, "tabs/mod.rs"), "fn f() {\n\tx\n}\n");
    assert_eq!(report.config_problems.len(), 1);
    format(dir.path(), "a.rs", true);
    assert_eq!(read(&dir, "a.rs"), "fn f() {\n    x\n}\n");
}

#[test]
fn a_broken_configuration_leaves_everything() {
    let dir = project(&[("lib.rs", UGLY), ("rustfmt.toml", "max_width = \"wide\"\n")]);
    let report = format(dir.path(), "lib.rs", true);
    assert!(report.has_errors());
    assert_eq!(read(&dir, "lib.rs"), UGLY);
}
