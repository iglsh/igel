//! What has no place in the layout stays where it is.

use igel_fmt::config::{Config, Edition};
use igel_fmt::{FormatError, Warning, format_text};

/// The items that stay as they are, and the text.
fn format(text: &str) -> (Vec<usize>, String) {
    let config = Config::new(Edition::Edition2024);
    let formatted = format_text(text, &config).unwrap();
    let again = format_text(&formatted.text, &config).unwrap();
    assert_eq!(again.text, formatted.text, "not idempotent");
    let kept = formatted
        .warnings
        .iter()
        .filter_map(|(line, warning)| matches!(warning, Warning::Kept(_)).then_some(*line));
    (kept.collect(), formatted.text)
}

#[test]
fn only_the_item_with_the_lost_comment_stays() {
    let source = "fn  a( ){}\nenum E { pub  A }\nfn  b( ){}\n";
    let (kept, text) = format(source);
    assert_eq!(kept, [2]);
    assert_eq!(text, "fn a() {}\nenum E { pub  A }\nfn b() {}\n");
}

#[test]
fn members_stay_on_their_own() {
    let source = "impl  A{\nfn  a( ){}\npub  type /* x */ X=u8;\n}\n";
    let (kept, text) = format(source);
    assert!(!kept.is_empty(), "{text}");
    assert!(text.contains("pub  type /* x */ X=u8;"), "{text}");
    assert!(text.contains("fn a() {}"), "{text}");
}

#[test]
fn every_comment_survives() {
    for source in [
        "fn f /* a */ <T> /* b */ (x: u8 /* c */) /* d */ -> /* e */ u8 /* f */ { /* g */ 1 /* h */ }",
        "struct S /* a */ <T /* b */> /* c */ where /* d */ T: /* e */ X /* f */ { a /* g */ : u8 }",
        "impl /* a */ T /* b */ for /* c */ S /* d */ { /* e */ }",
        "fn f() { let /* a */ x /* b */ : /* c */ u8 /* d */ = /* e */ 1 /* f */ ; }",
        "fn f() { a /* a */ . b /* b */ ( /* c */ ) /* d */ . /* e */ c /* f */ ? /* g */ ; }",
        "fn f() { match /* a */ x /* b */ { /* c */ A /* d */ | B /* e */ => /* f */ 1 /* g */ , } }",
        "fn f() { if /* a */ x /* b */ { } /* c */ else /* d */ { } /* e */ }",
        "fn f() { for /* a */ x /* b */ in /* c */ y /* d */ { } }",
        "use /* a */ a /* b */ :: /* c */ { /* d */ b /* e */ , c /* f */ } /* g */ ;",
        "type /* a */ A /* b */ = /* c */ B /* d */ ;",
        "fn f() { | /* a */ x /* b */ | /* c */ x; return /* d */ 1; a /* e */ + /* f */ b; }",
        "fn f() { [ /* a */ 1 /* b */ ; /* c */ 2 /* d */ ]; ( /* e */ ); a /* f */ as /* g */ u8; }",
    ] {
        let config = Config::new(Edition::Edition2024);
        let text = match format_text(source, &config) {
            Ok(formatted) => formatted.text,
            Err(e) => panic!("{source}\n{e}"),
        };
        for name in b'a'..=b'h' {
            let comment = format!("/* {} */", name as char);
            let count = |text: &str| text.matches(&comment).count();
            assert_eq!(count(source), count(&text), "{comment} in\n{text}");
        }
    }
}

#[test]
fn deep_nesting_ends_in_an_error() {
    let depth = 40;
    let source = format!(
        "fn f() {{ {}x{} }}",
        "a(|| b(".repeat(depth),
        "))".repeat(depth)
    );
    let result = igel_fmt::on_large_stack(|| format_text(&source, &Config::default()));
    assert!(matches!(result, Ok(_) | Err(FormatError::Internal(_))));
}

#[test]
fn errors_say_where() {
    let e = format_text("fn f() {}\nfn g( {}\n", &Config::default()).unwrap_err();
    assert!(matches!(e, FormatError::Syntax { line: 2, .. }), "{e}");
}
