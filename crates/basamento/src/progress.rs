//! Progress of a long step, printed on standard error so that standard output stays clean.

use std::io::IsTerminal;
use std::time::{Duration, Instant};

use basamento_core::status::size_text;
use basamento_core::Progress;

use crate::output::{err_flush, terminal_width, wizard_wrap, wrap_words};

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
                let size = size_text(*bytes);
                if wizard_wrap() {
                    // The URL stays unbroken on its own line; the words around it wrap.
                    let head = wrap_words(&format!("Downloading {name} from"), terminal_width());
                    let tail = wrap_words(&format!("({size}), once per user."), terminal_width());
                    Some(format!("{prefix}{head}\n{url}\n{tail}\n"))
                } else {
                    Some(format!(
                        "{prefix}Downloading {name} from {url} ({size}), once per user.\n"
                    ))
                }
            }
            Progress::DownloadProgress { name, done, total } => self
                .format_download_progress(name, *done, *total, now)
                .map(|line| {
                    // A terminal redraw is fitted to one row already; wrapping it would
                    // leave every update behind instead of rewriting it.
                    if self.terminal {
                        line
                    } else {
                        wrap_printer_line(&line)
                    }
                }),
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
                Some(wrap_printer_line(&format!(
                    "{prefix}Embedded {done} of {total} passages{left}.\n"
                )))
            }
            Progress::Notice { text } => {
                let prefix = self.close_dl_line();
                Some(wrap_printer_line(&format!("{prefix}{text}\n")))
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
            // One column is left free so that the cursor never moves to the next row.
            let line = fit_progress(name, done, total, pct, terminal_width().saturating_sub(1));
            let newline = if is_end { "\n" } else { "" };
            self.dl_line_open = !is_end;
            // `ESC [ K` clears what a longer previous update left at the end of the row.
            Some(format!("\r{line}\x1b[K{newline}"))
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

/// The longest form of a download update that fits in `width` columns: with the amounts,
/// then without them, then cut.
fn fit_progress(name: &str, done: u64, total: u64, pct: u64, width: usize) -> String {
    let amounts = format!("{} / {}", size_text(done), size_text(total));
    let forms = [
        format!("Downloading {name}: {amounts} ({pct}%)"),
        format!("{name}: {amounts} ({pct}%)"),
        format!("{name} {pct}%"),
    ];
    let fits = forms.iter().find(|form| form.chars().count() <= width);
    fits.map_or_else(
        || forms[2].chars().take(width).collect(),
        std::clone::Clone::clone,
    )
}

/// Wraps a finished progress line to the terminal width inside the wizard context,
/// keeping a leading carriage return (the terminal redraw) and the trailing line break.
/// Outside the wizard the line is returned untouched.
fn wrap_printer_line(line: &str) -> String {
    if !wizard_wrap() {
        return line.to_owned();
    }
    let (carriage, rest) = line
        .strip_prefix('\r')
        .map_or(("", line), |rest| ("\r", rest));
    let (body, newline) = rest
        .strip_suffix('\n')
        .map_or((rest, ""), |body| (body, "\n"));
    format!("{carriage}{}{newline}", wrap_words(body, terminal_width()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_announcement_uses_the_shared_size_figure() {
        let bytes = 470_268_510 + 17_082_730;
        let mut printer = ProgressPrinter::with_terminal(false);
        let line = printer
            .format_event(
                &Progress::Download {
                    name: "model.onnx",
                    url: "https://example.invalid/model.onnx",
                    bytes,
                },
                Instant::now(),
            )
            .expect("announcement emits");
        assert!(
            line.contains(&format!("({})", size_text(bytes))),
            "announcement must carry the shared figure: {line}"
        );
        assert!(
            !line.contains("487 MB"),
            "decimal megabytes are gone: {line}"
        );
    }

    #[test]
    fn wizard_context_wraps_prose_and_isolates_the_url() {
        crate::output::with_wizard_wrap(|| {
            let bytes = 470_268_510 + 17_082_730;
            let url: &'static str = Box::leak(
                format!("https://example.invalid/models/{}", "m".repeat(100)).into_boxed_str(),
            );
            let mut printer = ProgressPrinter::with_terminal(false);
            let line = printer
                .format_event(
                    &Progress::Download {
                        name: "model.onnx",
                        url,
                        bytes,
                    },
                    Instant::now(),
                )
                .expect("announcement emits");
            let lines: Vec<&str> = line.lines().collect();
            assert_eq!(lines[1], url, "the URL stays unbroken on its own line");
            let width = crate::output::terminal_width();
            for other in [&lines[0], &lines[2]] {
                assert!(
                    other.chars().count() <= width,
                    "prose wraps to the terminal: {other}"
                );
            }
            let long = format!("{} {url}", "word ".repeat(30).trim_end());
            let mut notice_printer = ProgressPrinter::with_terminal(false);
            let notice = notice_printer
                .format_event(&Progress::Notice { text: long }, Instant::now())
                .expect("notice emits");
            for wrapped in notice.lines() {
                assert!(
                    wrapped.chars().count() <= width || wrapped == url,
                    "every wrapped line fits or is the URL: {wrapped}"
                );
            }
        });
    }

    #[test]
    fn wizard_context_wraps_embed_and_download_progress_lines() {
        crate::output::with_wizard_wrap(|| {
            let width = crate::output::terminal_width();
            let t0 = Instant::now();
            let mut embed_printer = ProgressPrinter::with_terminal(false);
            let embed = embed_printer
                .format_event(
                    &Progress::Embed {
                        done: 7,
                        total: 40,
                        eta_secs: Some(12),
                    },
                    t0,
                )
                .expect("embed emits");
            assert!(embed.ends_with('\n'), "{embed:?}");
            assert!(embed.contains("Embedded 7 of 40 passages"), "{embed}");
            for line in embed.lines() {
                assert!(
                    line.chars().count() <= width,
                    "embed line exceeds {width}: {line}"
                );
            }
            let mut progress_printer = ProgressPrinter::with_terminal(false);
            let progress = progress_printer
                .format_event(
                    &Progress::DownloadProgress {
                        name: "model.onnx",
                        done: 500,
                        total: 1000,
                    },
                    t0,
                )
                .expect("progress emits");
            assert!(progress.ends_with('\n'), "{progress:?}");
            assert!(progress.contains("(50%)"), "{progress}");
            for line in progress.lines() {
                assert!(
                    line.chars().count() <= width,
                    "progress line exceeds {width}: {line}"
                );
            }
            // A terminal redraw keeps its carriage return outside the wrapped words.
            let mut tty_printer = ProgressPrinter::with_terminal(true);
            let redraw = tty_printer
                .format_event(
                    &Progress::DownloadProgress {
                        name: "model.onnx",
                        done: 100,
                        total: 1000,
                    },
                    t0,
                )
                .expect("redraw emits");
            assert!(redraw.starts_with('\r'), "{redraw:?}");
            assert!(redraw.contains("10%"), "{redraw:?}");
        });
    }

    #[test]
    fn a_terminal_download_update_fits_one_row_at_narrow_widths() {
        let total = 470_268_510;
        for name in [
            "model.onnx",
            "tokenizer.json",
            "onnxruntime-linux-x64-1.24.2.tgz",
        ] {
            for width in [44, 59, 79] {
                let line = fit_progress(name, total, total, 100, width);
                assert!(line.chars().count() <= width, "{width}: {line}");
                assert!(line.contains(name) && line.contains("100%"), "{line}");
            }
        }
        let wide = fit_progress("model.onnx", total, total, 100, 79);
        assert!(wide.starts_with("Downloading model.onnx: "), "{wide}");
        assert_eq!(fit_progress("model.onnx", 1, 2, 50, 5), "model");
    }

    #[test]
    fn download_progress_totals_use_the_shared_size_figure() {
        let total = 470_268_510 + 17_082_730;
        let mut printer = ProgressPrinter::with_terminal(false);
        let t0 = Instant::now();
        let mut last = String::new();
        for pct in 0..=100u64 {
            if let Some(line) = printer.format_event(
                &Progress::DownloadProgress {
                    name: "model.onnx",
                    done: pct * total / 100,
                    total,
                },
                t0,
            ) {
                last = line;
            }
        }
        assert!(
            last.contains("464.7 MB / 464.7 MB"),
            "total must carry the shared figure: {last}"
        );
    }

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
