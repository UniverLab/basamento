//! Writes what the command prints. A reader that has gone (a closed pipe) ends the command
//! quietly with exit 0; any other failure to write standard output is reported on standard
//! error. Standard error never fails: a message that cannot be written is dropped.

use std::cell::Cell;
use std::fmt::Display;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use basamento_core::{Error, Result};

/// The name that stands for standard output in an [`Error::Io`].
pub const STDOUT: &str = "<stdout>";

/// Writes `text` to `w` and flushes it, returning the failure as it is.
///
/// # Errors
/// Fails with the writer's own error, for example [`io::ErrorKind::BrokenPipe`].
pub fn write_io(w: &mut impl Write, text: impl Display) -> io::Result<()> {
    write!(w, "{text}")?;
    w.flush()
}

/// Writes `text` to `w` and flushes it. A failure becomes an [`Error::Io`] naming standard output.
///
/// # Errors
/// Fails when the writer fails.
pub fn write_to(w: &mut impl Write, text: impl Display) -> Result<()> {
    write_io(w, text).map_err(stdout_error)
}

/// Writes `text` to standard output, as it is.
///
/// # Errors
/// Fails when standard output cannot be written.
pub fn out(text: impl Display) -> Result<()> {
    write_to(&mut io::stdout().lock(), text)
}

/// Writes `line` to standard output and then a line break.
///
/// # Errors
/// Fails when standard output cannot be written.
pub fn out_line(line: impl Display) -> Result<()> {
    write_to(&mut io::stdout().lock(), format_args!("{line}\n"))
}

/// Writes `line` and a line break to standard output, keeping the writer's own error. For the
/// watcher, which runs on threads and reports the error itself.
///
/// # Errors
/// Fails when standard output cannot be written.
pub fn out_line_io(line: impl Display) -> io::Result<()> {
    write_io(&mut io::stdout().lock(), format_args!("{line}\n"))
}

/// Writes `text` to standard error. Never fails.
pub fn err(text: impl Display) {
    let _ = write!(io::stderr(), "{text}");
}

/// Writes `line` and a line break to standard error. Never fails.
pub fn err_line(line: impl Display) {
    let _ = writeln!(io::stderr(), "{line}");
}

/// Writes `text` to standard error and flushes it. Never fails.
pub fn err_flush(text: impl Display) {
    let mut stderr = io::stderr().lock();
    let _ = write!(stderr, "{text}");
    let _ = stderr.flush();
}

/// The width of the terminal standard output is attached to, defaulting to 80 columns.
#[must_use]
pub fn terminal_width() -> usize {
    terminal_size::terminal_size()
        .map(|(w, _)| usize::from(w.0))
        .filter(|&w| w > 0)
        .unwrap_or(80)
}

/// Wraps `text` between words to `width` columns, preserving explicit line breaks and
/// leading spaces. Words longer than `width` stay intact on their own line.
#[must_use]
pub fn wrap_words(text: &str, width: usize) -> String {
    if width == 0 {
        return text.to_owned();
    }
    text.split('\n')
        .map(|line| wrap_line(line, width))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Wraps one `inquire::Select` option to fit inside `width` columns, leaving room for the
/// two-column cursor prefix (`> ` / `  `) and indenting continuation lines by two spaces.
#[must_use]
pub fn wrap_option(text: &str, width: usize) -> String {
    wrap_words(text, width.saturating_sub(2)).replace('\n', "\n  ")
}

/// Runs `run` with the wizard output context switched on: prose printed during a sync or a
/// first question started from a wizard wraps to the terminal width, and `run_sync` skips
/// the model lines the wizard already printed once. Outside the wizard everything prints
/// exactly as before.
pub fn with_wizard_wrap<R>(run: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            WIZARD_WRAP.with(|flag| flag.set(self.0));
        }
    }
    let previous = WIZARD_WRAP.with(|flag| {
        let previous = flag.get();
        flag.set(true);
        previous
    });
    let _reset = Reset(previous);
    run()
}

/// Whether prose currently prints inside the wizard output context (see [`with_wizard_wrap`]).
#[must_use]
pub fn wizard_wrap() -> bool {
    WIZARD_WRAP.with(|flag| flag.get())
}

thread_local! {
    static WIZARD_WRAP: Cell<bool> = const { Cell::new(false) };
}

/// Wraps `text` to the terminal width when inside the wizard output context, leaving it
/// untouched otherwise so commands outside a wizard stay byte-identical.
#[must_use]
pub fn wrap_for_wizard(text: &str) -> String {
    if wizard_wrap() {
        wrap_words(text, terminal_width())
    } else {
        text.to_owned()
    }
}

fn wrap_line(line: &str, width: usize) -> String {
    // Preformatted lines keep their alignment: table rows and headers carry two spaces in a
    // row past their indentation, and a winner row starts with `*`. Wrapping them would
    // split columns mid-word. Leading indentation alone is not preformatted: indented
    // prose still wraps.
    let trimmed = line.trim_start();
    if trimmed.contains("  ") || trimmed.starts_with('*') {
        return line.to_owned();
    }
    let indent_len = line.len() - line.trim_start_matches(' ').len();
    let indent = line.get(..indent_len).unwrap_or("");
    let body = line.get(indent_len..).unwrap_or("");
    if body.is_empty() {
        return indent.to_owned();
    }
    let mut out = String::new();
    let mut current_len = 0;
    for word in body.split_whitespace() {
        let word_len = word.chars().count();
        if current_len == 0 {
            out.push_str(indent);
            out.push_str(word);
            current_len = indent_len + word_len;
        } else if current_len + 1 + word_len <= width {
            out.push(' ');
            out.push_str(word);
            current_len += 1 + word_len;
        } else {
            out.push('\n');
            out.push_str(indent);
            out.push_str(word);
            current_len = indent_len + word_len;
        }
    }
    out
}

/// The error for a failed write to standard output.
#[must_use]
pub fn stdout_error(source: io::Error) -> Error {
    Error::Io {
        path: PathBuf::from(STDOUT),
        source,
    }
}

/// Whether the reader of standard output has gone: the pipe was closed.
#[must_use]
pub fn is_reader_gone(source: &io::Error) -> bool {
    source.kind() == io::ErrorKind::BrokenPipe
}

/// Whether `err` is a failure to write standard output.
#[must_use]
pub fn is_stdout_error(err: &Error) -> bool {
    matches!(err, Error::Io { path, .. } if path == Path::new(STDOUT))
}

/// The exit code for an error that ended the command while it wrote standard output. A closed
/// pipe is success, said nothing about; any other failure is reported on standard error, exit 1.
pub fn stdout_exit(err: &Error) -> ExitCode {
    if let Error::Io { source, .. } = err {
        if is_reader_gone(source) {
            return ExitCode::SUCCESS;
        }
    }
    let detail = match err {
        Error::Io { source, .. } => source.to_string(),
        other => other.to_string(),
    };
    err_line(format_args!("basamento: cannot write the output: {detail}"));
    ExitCode::from(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A writer whose reader has gone, as a closed pipe behaves.
    struct ClosedPipe;

    impl Write for ClosedPipe {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }
    }

    #[test]
    fn a_closed_pipe_becomes_an_error_naming_standard_output() {
        let err = write_to(&mut ClosedPipe, "hello").expect_err("the pipe is closed");
        assert!(is_stdout_error(&err));
        assert!(matches!(&err, Error::Io { source, .. } if is_reader_gone(source)));
    }

    #[test]
    fn a_successful_write_is_written_and_flushed() {
        let mut buffer: Vec<u8> = Vec::new();
        write_to(&mut buffer, format_args!("{}\n", 42)).expect("written");
        assert_eq!(buffer, b"42\n");
    }

    #[test]
    fn a_closed_pipe_ends_the_command_with_success() {
        let err = stdout_error(io::Error::from(io::ErrorKind::BrokenPipe));
        assert_eq!(stdout_exit(&err), ExitCode::SUCCESS);
    }

    #[test]
    fn another_write_failure_ends_the_command_with_exit_one() {
        let err = stdout_error(io::Error::other("disk full"));
        assert_eq!(stdout_exit(&err), ExitCode::from(1));
    }

    #[test]
    fn only_standard_output_errors_are_recognised() {
        let other = Error::Io {
            path: PathBuf::from("notes.md"),
            source: io::Error::from(io::ErrorKind::NotFound),
        };
        assert!(!is_stdout_error(&other));
    }

    #[test]
    fn wrap_words_wraps_between_words_at_80_and_100_columns() {
        let long = "Compare these choices on your own documents and questions with `basamento eval --matrix` before deciding which model works best for your collection.";
        for width in [80, 100] {
            let wrapped = wrap_words(long, width);
            for line in wrapped.lines() {
                assert!(
                    line.chars().count() <= width,
                    "width {width} exceeded by ({}): {line}",
                    line.chars().count()
                );
            }
            // No word was split: re-joining with spaces recovers the exact words.
            let rejoined: Vec<&str> = wrapped.split_whitespace().collect();
            let original: Vec<&str> = long.split_whitespace().collect();
            assert_eq!(rejoined, original, "width {width} split a word");
        }
    }

    #[test]
    fn wrap_words_leaves_preformatted_table_lines_untouched() {
        let header = "    settings             R@5      MRR   nDCG@5  tied   p50 ms   p95 ms passages index bytes";
        let row = "    chunk.strategy=fixed   0.900    0.800    0.850   yes      12.0      15.0       20        2048";
        let winner = "*   chunk.strategy=fixed   0.900    0.800    0.850   yes      12.0      15.0       20        2048";
        for width in [80, 100] {
            for line in [header, row, winner] {
                assert_eq!(wrap_words(line, width), line, "width {width}");
            }
        }
        // Prose around the table still wraps between words.
        let prose = "Compare these choices on your own documents and questions before deciding.";
        let wrapped = wrap_words(prose, 20);
        assert!(wrapped.lines().count() > 1, "{wrapped}");
        assert!(
            wrapped.lines().all(|line| line.chars().count() <= 20),
            "{wrapped}"
        );
    }

    #[test]
    fn wrap_for_wizard_only_wraps_inside_the_wizard_context() {
        let long = "word ".repeat(30);
        assert_eq!(wrap_for_wizard(&long), long);
        with_wizard_wrap(|| {
            assert!(wizard_wrap());
            let width = terminal_width();
            let wrapped = wrap_for_wizard(&long);
            assert!(
                wrapped.lines().all(|line| line.chars().count() <= width),
                "{wrapped}"
            );
        });
        assert!(!wizard_wrap());
    }

    #[test]
    fn wrap_words_preserves_newlines_indentation_and_long_words() {
        let text = "  first line here\n\nsupercalifragilisticexpialidocious end";
        let wrapped = wrap_words(text, 12);
        let lines: Vec<&str> = wrapped.lines().collect();
        assert_eq!(
            lines,
            vec![
                "  first line",
                "  here",
                "",
                "supercalifragilisticexpialidocious",
                "end"
            ]
        );
        assert_eq!(wrap_words(text, 0), text);
        assert!(terminal_width() > 0);
    }

    #[test]
    fn wrap_option_fits_with_cursor_prefix_at_45_and_60_columns() {
        let option = "Quality: adds seconds to every question; better order (465.3 MB).";
        for width in [45, 60] {
            let wrapped = wrap_option(option, width);
            let lines: Vec<&str> = wrapped.lines().collect();
            assert!(lines.len() > 1, "width {width}: {wrapped}");
            for (index, line) in lines.iter().enumerate() {
                if index == 0 {
                    assert!(
                        line.chars().count() + 2 <= width,
                        "width {width} first line exceeded: {line}"
                    );
                } else {
                    assert!(
                        line.starts_with("  "),
                        "width {width} continuation missing indent: {line}"
                    );
                    assert!(
                        line.chars().count() <= width,
                        "width {width} continuation exceeded: {line}"
                    );
                }
            }
            let rejoined: Vec<&str> = wrapped.split_whitespace().collect();
            let original: Vec<&str> = option.split_whitespace().collect();
            assert_eq!(rejoined, original, "width {width} split a word");
        }
    }
}
