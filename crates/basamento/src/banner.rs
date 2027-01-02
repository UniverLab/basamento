//! The startup banner: printed by `init` and by a run with no arguments, and only
//! when the stream it is written to is a terminal. The width decides the font.

use std::io::IsTerminal;

use basamento::output::{err_line, out_line};
use basamento_core::Result;

pub const LARGE: &str = r#" █████                                                                      █████
░░███                                                                      ░░███
 ░███████   ██████    █████   ██████   █████████████    ██████  ████████   ███████    ██████
 ░███░░███ ░░░░░███  ███░░   ░░░░░███ ░░███░░███░░███  ███░░███░░███░░███ ░░░███░    ███░░███
 ░███ ░███  ███████ ░░█████   ███████  ░███ ░███ ░███ ░███████  ░███ ░███   ░███    ░███ ░███
 ░███ ░███ ███░░███  ░░░░███ ███░░███  ░███ ░███ ░███ ░███░░░   ░███ ░███   ░███ ███░███ ░███
 ████████ ░░████████ ██████ ░░████████ █████░███ █████░░██████  ████ █████  ░░█████ ░░██████
░░░░░░░░   ░░░░░░░░ ░░░░░░   ░░░░░░░░ ░░░░░ ░░░ ░░░░░  ░░░░░░  ░░░░ ░░░░░    ░░░░░   ░░░░░░
"#;

pub const COMPACT: &str = r#"█                                            █
█▀▀▀▄  ▀▀▀▄ ▄▀▀▀▀  ▀▀▀▄ █▀▀▄▀▀▄ ▄▀▀▀▄ █▀▀▀▄ ▀█▀▀  ▄▀▀▀▄
█   █ ▄▀▀▀█  ▀▀▀▄ ▄▀▀▀█ █  █  █ █▀▀▀▀ █   █  █    █   █
▀▀▀▀   ▀▀▀▀ ▀▀▀▀   ▀▀▀▀ ▀  ▀  ▀  ▀▀▀  ▀   ▀   ▀▀   ▀▀▀
"#;

/// The fallback banner for terminals narrower than the compact logo.
pub const NAME: &str = "basamento\n";

/// Widest line of `s`, in characters.
fn widest(s: &str) -> usize {
    s.lines()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0)
}

/// The banner font for a terminal `width` columns wide: the large one when its
/// widest line fits, the compact one when it fits, and the plain name below that.
/// A width of 0 means the width could not be read, and picks as before.
pub fn text(width: usize) -> &'static str {
    if width != 0 && width < widest(COMPACT) {
        NAME
    } else if width >= widest(LARGE) {
        LARGE
    } else {
        COMPACT
    }
}

/// The width of the terminal stdout is attached to, or 0 when it cannot be read.
fn stdout_width() -> usize {
    terminal_size::terminal_size().map_or(0, |(w, _)| usize::from(w.0))
}

/// Print the banner before the output of `init`, on stdout, when stdout is a terminal.
pub fn for_init() -> Result<()> {
    if std::io::stdout().is_terminal() {
        out_line(text(stdout_width()))?;
    }
    Ok(())
}

/// Print the banner before the help of a run with no arguments, on stderr where the
/// help goes, when both stderr and stdout are terminals.
pub fn before_help() {
    if std::io::stderr().is_terminal() && std::io::stdout().is_terminal() {
        err_line(text(stdout_width()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_is_exactly_as_wide_as_its_widest_line() {
        assert_eq!(widest(LARGE), 93);
    }

    #[test]
    fn compact_is_as_wide_as_its_widest_line() {
        assert_eq!(widest(COMPACT), 55);
    }

    #[test]
    fn large_picks_large_at_the_threshold() {
        assert_eq!(text(93), LARGE);
    }

    #[test]
    fn one_column_below_the_threshold_picks_compact() {
        assert_eq!(text(92), COMPACT);
    }

    #[test]
    fn unknown_width_picks_compact() {
        assert_eq!(text(0), COMPACT);
    }

    #[test]
    fn narrow_terminal_picks_the_plain_name() {
        assert_eq!(text(45), "basamento\n");
    }

    #[test]
    fn threshold_column_still_picks_compact() {
        assert_eq!(text(widest(COMPACT)), COMPACT);
    }

    #[test]
    fn wide_terminal_picks_large() {
        assert_eq!(text(300), LARGE);
    }

    #[test]
    fn both_fonts_end_with_one_newline() {
        assert!(LARGE.ends_with('\n') && !LARGE.ends_with("\n\n"));
        assert!(COMPACT.ends_with('\n') && !COMPACT.ends_with("\n\n"));
    }

    #[test]
    fn both_fonts_start_with_their_first_art_line() {
        assert!(LARGE.starts_with(" █████"));
        assert!(COMPACT.starts_with('█'));
    }
}
