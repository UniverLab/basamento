//! Progress of a long step, printed on standard error so that standard output stays clean.

use std::io::IsTerminal;
use std::time::{Duration, Instant};

use basamento_core::status::size_text;
use basamento_core::Progress;

use crate::output::err_flush;

/// Minimum interval between updating download lines on a terminal.
const TTY_DOWNLOAD_INTERVAL: Duration = Duration::from_secs(1);

/// Prints progress to stderr: download updates (throttled for TTY or non-TTY), and embedding
/// every 5 per cent.
pub struct ProgressPrinter {
    /// The last embedding step printed; public so the command line's tests can read it.
    pub last_step: Option<usize>,
    terminal: bool,
    last_dl_name: Option<&'static str>,
    last_dl_bucket: Option<u64>,
    last_dl_at: Option<Instant>,
    dl_line_open: bool,
}

impl Default for ProgressPrinter {
    fn default() -> Self {
        Self::with_terminal(std::io::stderr().is_terminal())
    }
}

impl ProgressPrinter {
    /// Creates a printer configured for a terminal (`true`) or piped output (`false`).
    #[must_use]
    pub fn with_terminal(terminal: bool) -> Self {
        Self {
            last_step: None,
            terminal,
            last_dl_name: None,
            last_dl_bucket: None,
            last_dl_at: None,
            dl_line_open: false,
        }
    }

    /// Formats `event` at timestamp `now`, or returns `None` when throttled.
    pub fn format_event(&mut self, event: &Progress, now: Instant) -> Option<String> {
        match event {
            Progress::Download { name, url, bytes } => {
                self.last_dl_name = Some(name);
                self.last_dl_bucket = None;
                self.last_dl_at = None;
                let prefix = self.close_dl_line();
                Some(format!(
                    "{prefix}Downloading {name} from {url} ({:.0} MB), once per user.\n",
                    *bytes as f64 / 1e6
                ))
            }
            Progress::DownloadProgress { name, done, total } => {
                self.format_download_progress(name, *done, *total, now)
            }
            Progress::Embed {
                done,
                total,
                eta_secs,
            } => {
                let step = done * 20 / (*total).max(1);
                if self.last_step == Some(step) && done != total {
                    return None;
                }
                self.last_step = Some(step);
                let prefix = self.close_dl_line();
                let left = eta_secs.map_or(String::new(), |secs| format!(", about {secs} s left"));
                Some(format!(
                    "{prefix}Embedded {done} of {total} passages{left}.\n"
                ))
            }
            Progress::Notice { text } => {
                let prefix = self.close_dl_line();
                Some(format!("{prefix}{text}\n"))
            }
        }
    }

    /// Prints `event` to stderr and flushes it immediately.
    pub fn print(&mut self, event: &Progress) {
        if let Some(text) = self.format_event(event, Instant::now()) {
            err_flush(text);
        }
    }

    fn close_dl_line(&mut self) -> &'static str {
        if self.dl_line_open {
            self.dl_line_open = false;
            "\n"
        } else {
            ""
        }
    }

    fn format_download_progress(
        &mut self,
        name: &'static str,
        done: u64,
        total: u64,
        now: Instant,
    ) -> Option<String> {
        if self.last_dl_name != Some(name) {
            self.last_dl_name = Some(name);
            self.last_dl_bucket = None;
            self.last_dl_at = None;
        }
        let pct = done
            .saturating_mul(100)
            .checked_div(total)
            .unwrap_or(0)
            .min(100);
        let is_end = total > 0 && done >= total;
        if self.terminal {
            if !is_end
                && self
                    .last_dl_at
                    .is_some_and(|prev| now.duration_since(prev) < TTY_DOWNLOAD_INTERVAL)
            {
                return None;
            }
            self.last_dl_at = Some(now);
            let done_text = size_text(done);
            let total_text = size_text(total);
            if is_end {
                self.dl_line_open = false;
                Some(format!(
                    "\rDownloading {name}: {done_text} / {total_text} ({pct}%)\n"
                ))
            } else {
                self.dl_line_open = true;
                Some(format!(
                    "\rDownloading {name}: {done_text} / {total_text} ({pct}%)"
                ))
            }
        } else {
            let bucket = if is_end { 10 } else { pct / 10 };
            if bucket == 0 && !is_end {
                return None;
            }
            if self.last_dl_bucket.is_some_and(|prev| bucket <= prev) {
                return None;
            }
            self.last_dl_bucket = Some(bucket);
            let done_text = size_text(done);
            let total_text = size_text(total);
            Some(format!(
                "Downloading {name}: {done_text} / {total_text} ({pct}%)\n"
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_and_embedding_progress_are_printed_without_panics() {
        let mut printer = ProgressPrinter::default();
        printer.print(&Progress::Download {
            name: "model.onnx",
            url: "https://example.invalid/model.onnx",
            bytes: 470_268_510,
        });
        printer.print(&Progress::Embed {
            done: 0,
            total: 0,
            eta_secs: None,
        });
        printer.print(&Progress::Embed {
            done: 1,
            total: 40,
            eta_secs: Some(12),
        });
        // Done 2 and 3 of 40 share the step 1 (of 20): only the first of them prints.
        printer.print(&Progress::Embed {
            done: 2,
            total: 40,
            eta_secs: Some(11),
        });
        printer.print(&Progress::Embed {
            done: 3,
            total: 40,
            eta_secs: Some(11),
        });
        printer.print(&Progress::Embed {
            done: 40,
            total: 40,
            eta_secs: None,
        });
        assert_eq!(printer.last_step, Some(20));
    }

    #[test]
    fn tty_download_progress_uses_cr_throttles_to_one_second_and_ends_with_newline() {
        let mut printer = ProgressPrinter::with_terminal(true);
        let t0 = Instant::now();
        let first = printer
            .format_event(
                &Progress::DownloadProgress {
                    name: "model.onnx",
                    done: 100,
                    total: 1000,
                },
                t0,
            )
            .expect("first emits");
        assert!(first.starts_with('\r'), "{first:?}");
        assert!(!first.ends_with('\n'), "{first:?}");
        assert!(first.contains("10%"), "{first:?}");

        // Within 1 second, non-final updates are suppressed.
        assert!(printer
            .format_event(
                &Progress::DownloadProgress {
                    name: "model.onnx",
                    done: 200,
                    total: 1000,
                },
                t0 + Duration::from_millis(500),
            )
            .is_none());

        // After 1 second, next update prints with \r.
        let second = printer
            .format_event(
                &Progress::DownloadProgress {
                    name: "model.onnx",
                    done: 500,
                    total: 1000,
                },
                t0 + Duration::from_secs(1),
            )
            .expect("after 1s emits");
        assert!(
            second.starts_with('\r') && second.contains("50%"),
            "{second:?}"
        );

        // Final event always emits even within 1s and ends with \n.
        let done = printer
            .format_event(
                &Progress::DownloadProgress {
                    name: "model.onnx",
                    done: 1000,
                    total: 1000,
                },
                t0 + Duration::from_millis(1200),
            )
            .expect("final emits");
        assert!(
            done.starts_with('\r') && done.ends_with('\n') && done.contains("100%"),
            "{done:?}"
        );
    }

    #[test]
    fn non_tty_download_progress_skips_zero_and_emits_at_most_every_ten_percent() {
        let mut printer = ProgressPrinter::with_terminal(false);
        let t0 = Instant::now();
        let mut emitted = Vec::new();
        for pct in 0..=100 {
            if let Some(line) = printer.format_event(
                &Progress::DownloadProgress {
                    name: "model.onnx",
                    done: pct,
                    total: 100,
                },
                t0,
            ) {
                emitted.push(line);
            }
        }
        assert_eq!(
            emitted.len(),
            10,
            "expected 10 lines (10..=100): {emitted:?}"
        );
        assert!(emitted
            .iter()
            .all(|l| !l.starts_with('\r') && l.ends_with('\n')));
        assert!(emitted[0].contains("(10%)"), "{:?}", emitted[0]);
        assert!(!emitted[0].contains("(0%)"), "{:?}", emitted[0]);
        assert!(emitted[9].contains("(100%)"), "{:?}", emitted[9]);
    }
}
