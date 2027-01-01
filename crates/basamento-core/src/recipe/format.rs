//! Plain-language formatting of wizard options and their resource costs.

use crate::embed::MODEL_ID;
use crate::rerank;
use crate::status::size_text;

use super::{
    Answers, Cost, OptionItem, Runtime, DEFAULT_MEMORY, DEFAULT_TIME, MEASURED_MACHINE,
    NOT_MEASURED, RERANK_TIME,
};

/// Formats `cost` as download size and/or measured memory and time, or `None` when nothing
/// downloads and nothing was measured.
///
/// When `cost.machine` is `Some`, an unmeasured memory or time field names itself
/// (`"memory not measured"` / `"time not measured"`) instead of standing as a bare
/// `"not measured"`.
#[must_use]
pub fn format_cost(cost: &Cost) -> Option<String> {
    let size = cost.download_bytes.map(size_text);
    let measured = cost.machine.map(|machine| {
        let memory = if cost.memory == NOT_MEASURED {
            "memory not measured"
        } else {
            cost.memory
        };
        let time = if cost.time == NOT_MEASURED {
            "time not measured"
        } else {
            cost.time
        };
        format!("{memory} · {time}, measured on a {machine}")
    });
    match (size, measured) {
        (Some(s), Some(m)) => Some(format!("{s}; {m}")),
        (Some(s), None) => Some(s),
        (None, Some(m)) => Some(m),
        (None, None) => None,
    }
}

/// Splits an option label into its name, the earliest separator among `" — "`, `": "` and
/// `" ("`, and the remainder after that separator.
#[must_use]
pub fn split_label(label: &str) -> (&str, &'static str, &str) {
    [" — ", ": ", " ("]
        .into_iter()
        .filter_map(|sep| label.split_once(sep).map(|(name, rest)| (name, sep, rest)))
        .min_by_key(|(name, _, _)| name.len())
        .unwrap_or((label, "", ""))
}

/// Returns the short display name of an option label, without tags or description.
#[must_use]
pub fn option_name(label: &str) -> &str {
    split_label(label).0
}

/// Formats the measured memory, time and measuring machine once for the chosen recipe,
/// or `None` when nothing chosen has measurements.
#[must_use]
pub fn measured_summary(answers: &Answers) -> Option<String> {
    let mut parts = Vec::new();
    if answers.runtime == Runtime::Onnx && answers.model == MODEL_ID {
        parts.push(DEFAULT_MEMORY.to_owned());
        parts.push(DEFAULT_TIME.to_owned());
    }
    if answers.rerank == rerank::MODEL_NAME {
        parts.push(format!("second pass adds {RERANK_TIME}"));
    }
    if parts.is_empty() {
        None
    } else {
        Some(format!(
            "Measured: {}, on a {MEASURED_MACHINE}.",
            parts.join("; ")
        ))
    }
}

/// Formats one wizard option with `(recommended)` and `(current)` placed right after the
/// option's name, followed by the rest of its label, its download size when present (shown
/// at most once), any warning, and any environment variable note.
#[must_use]
pub fn format_option(option: &OptionItem, is_current: bool) -> String {
    let (name, sep, rest) = split_label(&option.label);
    let mut text = name.to_owned();
    if option.recommended {
        text.push_str(" (recommended)");
    }
    if is_current {
        text.push_str(" (current)");
    }
    text.push_str(sep);
    text.push_str(rest);
    if let Some(bytes) = option.cost.download_bytes {
        let size = size_text(bytes);
        if !text.contains(&size) {
            if let Some(stripped) = text.strip_suffix('.') {
                text = format!("{stripped} ({size}).");
            } else {
                text.push_str(" — ");
                text.push_str(&size);
            }
        }
    }
    if let Some(warning) = &option.warning {
        if text.ends_with('.') {
            text.push(' ');
        } else {
            text.push_str(". ");
        }
        text.push_str(warning);
    }
    if let Some(env) = option.env_var {
        text.push_str(&format!(" ${env}"));
    }
    text
}
