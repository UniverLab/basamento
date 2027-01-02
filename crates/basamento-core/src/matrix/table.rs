//! What `eval --matrix` prints: the table of combinations as text, and the `--json` document.

use serde_json::{json, Value};

use super::{Outcome, Row, WEAK_BELOW};
use crate::matrix::grid::{label, Invalid};

/// Version of the `--json` document of a matrix. Bump it only when the shape changes.
pub const JSON_VERSION: u64 = 2;

/// The matrix as text: the warnings, the refused combinations, then the ordered table.
#[must_use]
pub fn render(outcome: &Outcome) -> String {
    let mut text = String::new();
    if outcome.weak {
        text.push_str(&format!(
            "weak comparison: {} questions, at least {WEAK_BELOW} are needed to trust small differences\n",
            outcome.questions
        ));
    }
    for invalid in &outcome.invalid {
        text.push_str(&format!(
            "invalid: {} ({})\n",
            label(&invalid.settings),
            invalid.reason
        ));
    }
    let width = label_width(outcome);
    text.push_str(&format!(
        "{:<3} {:<width$} {}\n",
        "",
        "settings",
        figures_header(outcome.k)
    ));
    for (index, row) in outcome.rows.iter().enumerate() {
        text.push_str(&row_line(outcome.winner == Some(index), width, row));
    }
    if outcome.rows.len() == 1
        && outcome
            .rows
            .first()
            .is_some_and(|row| row.settings.is_empty())
    {
        text.push_str(
            "no [eval.matrix]: measured the current recipe only, so nothing is compared. To compare, add e.g.:\n[eval.matrix]\n\"chunk.strategy\" = [\"markdown\", \"fixed\"]\n\"retrieve.mode\" = [\"words\", \"hybrid\"]\n",
        );
    }
    text
}

/// The width of the settings column: the longest label, counted in characters, never below the header.
fn label_width(outcome: &Outcome) -> usize {
    outcome
        .rows
        .iter()
        .map(|row| row.label.chars().count())
        .max()
        .unwrap_or(0)
        .max("settings".len())
}

fn row_line(winner: bool, width: usize, row: &Row) -> String {
    let line = format!(
        "{:<3} {:<width$} {}",
        if winner { "*" } else { "" },
        row.label,
        figures_row(row),
    );
    match &row.same_as {
        Some(same) => format!("{line}  same passages as {same}\n"),
        None => format!("{line}\n"),
    }
}

/// The figure columns of the header: the same text `render` prints after the settings
/// column, shared so the narrow form aligns its figures under these headers.
fn figures_header(k: usize) -> String {
    format!(
        "{:>8} {:>8} {:>8} {:>5} {:>9} {:>9} {:>9} {:>11}",
        format!("R@{k}"),
        "MRR",
        format!("nDCG@{k}"),
        "tied",
        "p50 ms",
        "p95 ms",
        "passages",
        "index bytes"
    )
}

/// The figure columns of one row: the same text `render` prints after the settings column.
fn figures_row(row: &Row) -> String {
    format!(
        "{:>8.3} {:>8.3} {:>8.3} {:>5} {:>9} {:>9} {:>9} {:>11}",
        row.recall,
        row.mrr,
        row.ndcg,
        if row.tied { "yes" } else { "no" },
        millis(row.p50_ms),
        millis(row.p95_ms),
        row.passages,
        row.index_bytes,
    )
}

/// The matrix as text, reflowed when it is wider than `width`: each row's settings go on
/// their own line and the figures sit on the next line aligned under their headers, so no
/// column is split mid-word. When every line already fits in `width`, this is exactly
/// [`render`].
#[must_use]
pub fn render_for_width(outcome: &Outcome, width: usize) -> String {
    let full = render(outcome);
    if width == 0 || full.lines().all(|line| line.chars().count() <= width) {
        return full;
    }
    let mut text = String::new();
    if outcome.weak {
        text.push_str(&format!(
            "weak comparison: {} questions, at least {WEAK_BELOW} are needed to trust small differences\n",
            outcome.questions
        ));
    }
    for invalid in &outcome.invalid {
        text.push_str(&format!(
            "invalid: {} ({})\n",
            label(&invalid.settings),
            invalid.reason
        ));
    }
    text.push_str("settings\n");
    text.push_str(&format!("    {}\n", figures_header(outcome.k)));
    for (index, row) in outcome.rows.iter().enumerate() {
        let marker = if outcome.winner == Some(index) {
            "*"
        } else {
            ""
        };
        match &row.same_as {
            Some(same) => text.push_str(&format!(
                "{marker:<3} {}  same passages as {same}\n",
                row.label
            )),
            None => text.push_str(&format!("{marker:<3} {}\n", row.label)),
        }
        text.push_str(&format!("    {}\n", figures_row(row)));
    }
    if outcome.rows.len() == 1
        && outcome
            .rows
            .first()
            .is_some_and(|row| row.settings.is_empty())
    {
        text.push_str(
            "no [eval.matrix]: measured the current recipe only, so nothing is compared. To compare, add e.g.:\n[eval.matrix]\n\"chunk.strategy\" = [\"markdown\", \"fixed\"]\n\"retrieve.mode\" = [\"words\", \"hybrid\"]\n",
        );
    }
    text
}

fn millis(value: Option<f64>) -> String {
    value.map_or_else(|| "-".to_owned(), |ms| format!("{ms:.1}"))
}

/// The `--json` document of a matrix. `written` says whether `--write` saved the winner.
#[must_use]
pub fn to_json(outcome: &Outcome, written: bool) -> Value {
    json!({
        "json_version": JSON_VERSION,
        "k": outcome.k,
        "questions": outcome.questions,
        "weak": outcome.weak,
        "written": written,
        "invalid": outcome.invalid.iter().map(invalid_json).collect::<Vec<_>>(),
        "combinations": outcome
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| row_json(row, outcome.winner == Some(index)))
            .collect::<Vec<_>>(),
    })
}

fn invalid_json(invalid: &Invalid) -> Value {
    json!({ "settings": label(&invalid.settings), "reason": invalid.reason })
}

fn row_json(row: &Row, winner: bool) -> Value {
    let mut value = json!({
        "settings": label(&row.settings),
        "recall": row.recall,
        "mrr": row.mrr,
        "ndcg": row.ndcg,
        "interval": [row.interval.0, row.interval.1],
        "tied": row.tied,
        "p50_ms": row.p50_ms,
        "p95_ms": row.p95_ms,
        "passages": row.passages,
        "index_bytes": row.index_bytes,
        "winner": winner,
    });
    if let (Some(same), Some(object)) = (&row.same_as, value.as_object_mut()) {
        object.insert("same_as".to_owned(), json!(same));
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An outcome with `labels` as its rows: the first row wins, the figures differ.
    fn outcome_with_labels(k: usize, labels: &[&str]) -> Outcome {
        Outcome {
            k,
            questions: 30,
            weak: false,
            invalid: Vec::new(),
            rows: labels
                .iter()
                .enumerate()
                .map(|(index, label)| Row {
                    settings: vec![(
                        "chunk.strategy".to_owned(),
                        toml::Value::String((*label).to_owned()),
                    )],
                    label: (*label).to_owned(),
                    recall: 0.9 - f64::from(index as u8) * 0.05,
                    mrr: 0.8,
                    ndcg: 0.85,
                    interval: (0.0, 0.0),
                    tied: index > 0,
                    p50_ms: Some(12.0),
                    p95_ms: Some(15.0),
                    passages: 20,
                    index_bytes: 2048,
                    same_as: None,
                })
                .collect(),
            winner: Some(0),
        }
    }

    #[test]
    fn a_fitting_table_renders_exactly_as_before() {
        let outcome = outcome_with_labels(5, &["fixed"]);
        assert_eq!(render_for_width(&outcome, 10_000), render(&outcome));
        assert_eq!(render_for_width(&outcome, 0), render(&outcome));
    }

    #[test]
    fn a_wide_table_reflows_settings_above_aligned_figures() {
        let labels = [
            "chunk.strategy=markdown, retrieve.mode=hybrid, rerank=cross-encoder",
            "chunk.strategy=fixed, retrieve.mode=words, rerank=none",
        ];
        let outcome = outcome_with_labels(5, &labels);
        assert!(
            render(&outcome)
                .lines()
                .any(|line| line.chars().count() > 100),
            "fixture must be wider than 100 columns"
        );
        for width in [80, 100] {
            let text = render_for_width(&outcome, width);
            assert_ne!(text, render(&outcome), "width {width} must reflow");
            for line in text.lines() {
                assert!(
                    line.chars().count() <= width,
                    "width {width} exceeded by ({}): {line}",
                    line.chars().count()
                );
            }
            let lines: Vec<&str> = text.lines().collect();
            // Each row is a settings line followed by its figures.
            for label in &labels {
                let at = lines
                    .iter()
                    .position(|line| line.contains(label))
                    .unwrap_or_else(|| panic!("width {width} misses {label}:\n{text}"));
                let figures = lines[at + 1];
                assert!(
                    figures.starts_with("    ") && figures.contains("0.8"),
                    "width {width} figures must follow {label}:\n{text}"
                );
            }
            // The figures sit under their headers: columns are right-aligned, so a
            // value ends at the same character as its header.
            let header = lines
                .iter()
                .find(|line| line.contains("nDCG@5"))
                .expect("reflowed header");
            let header_end = header.find("MRR").map(|at| at + 3).expect("header MRR");
            for line in lines.iter().filter(|line| line.contains("0.800")) {
                let value_end = line.find("0.800").map(|at| at + 5).expect("mrr value");
                assert_eq!(
                    value_end, header_end,
                    "figures must align under the headers at width {width}:\n{text}"
                );
            }
            // The winner keeps its star on the settings line.
            assert!(
                lines
                    .iter()
                    .any(|line| line.starts_with('*') && line.contains(labels[0])),
                "winner star must stay with its settings at width {width}:\n{text}"
            );
        }
    }
}
