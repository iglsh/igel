//! An ASCII rendering of assets/logo.png, with its quills, face, eye and nose.

use colored::{Color, Colorize};

pub(super) const WIDTH: usize = 38;
const LOGO: [&str; 16] = [
    "                  @@@@@",
    "         @@@@@@@@ @####@@",
    "         @@########@@#######@",
    "          @@@###############@ @@",
    "    @@@######################@##@",
    "   @@@###########################@",
    "      @@@############@....@@@####@",
    "   @@#################@.......@##@",
    " @#####################@.......@@",
    "@@@@@@@##############@......oo...@",
    "    @###############@@.............OOO",
    "   @##########@@@@.................@",
    "  @#@@@####@@..................@@@",
    "      @##@.................@@",
    "       @@.....@@@@@@@......@",
    "         @@@@@@      @@@@@@@",
];

fn color(glyph: char) -> Color {
    let (rgb, fallback) = match glyph {
        '#' => ((160, 102, 59), Color::Yellow),
        '.' => ((255, 239, 213), Color::BrightWhite),
        'o' | 'O' => ((176, 113, 88), Color::BrightRed),
        _ => ((129, 83, 67), Color::BrightBlack),
    };
    if crate::ui::truecolor() {
        let (r, g, b) = rgb;
        Color::TrueColor { r, g, b }
    } else {
        fallback
    }
}

pub(super) fn lines() -> impl Iterator<Item = String> {
    LOGO.into_iter().map(|row| {
        if !crate::ui::colors() {
            return row.to_owned();
        }
        let mut line = String::new();
        for run in row.as_bytes().chunk_by(|a, b| a == b) {
            let text = std::str::from_utf8(run).expect("ASCII logo");
            if run[0] == b' ' {
                line.push_str(text);
            } else {
                line.push_str(&text.color(color(char::from(run[0]))).to_string());
            }
        }
        line
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_is_ascii_and_matches_the_layout_width() {
        assert!(LOGO.iter().all(|row| row.is_ascii()));
        assert_eq!(LOGO.iter().map(|row| row.len()).max(), Some(WIDTH));
        assert!(LOGO.iter().any(|row| row.contains("oo")));
        assert!(LOGO.iter().any(|row| row.ends_with("OOO")));
    }
}
