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
        "{:<3} {:<width$} {:>8} {:>8} {:>8} {:>5} {:>9} {:>9} {:>9} {:>11}\n",
        "",
        "settings",
        format!("R@{}", outcome.k),
        "MRR",
        format!("nDCG@{}", outcome.k),
        "tied",
        "p50 ms",
        "p95 ms",
        "passages",
        "index bytes"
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
        "{:<3} {:<width$} {:>8.3} {:>8.3} {:>8.3} {:>5} {:>9} {:>9} {:>9} {:>11}",
        if winner { "*" } else { "" },
        row.label,
        row.recall,
        row.mrr,
        row.ndcg,
        if row.tied { "yes" } else { "no" },
        millis(row.p50_ms),
        millis(row.p95_ms),
        row.passages,
        row.index_bytes,
    );
    match &row.same_as {
        Some(same) => format!("{line}  same passages as {same}\n"),
        None => format!("{line}\n"),
    }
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
