//! Writes what the command prints. A reader that has gone (a closed pipe) ends the command
//! quietly with exit 0; any other failure to write standard output is reported on standard
//! error. Standard error never fails: a message that cannot be written is dropped.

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
#[must_use]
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
}
