//! The record of each finished combination, so an interrupted matrix continues from them.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// File in the matrix folder: one JSON line per finished combination.
pub const FILE: &str = "combinations.jsonl";

/// What one finished combination measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// The label of the combination (see `grid::label`).
    pub settings: String,
    /// Mean recall over the questions.
    pub recall: f64,
    /// Mean reciprocal rank.
    pub mrr: f64,
    /// Normalised discounted cumulative gain.
    pub ndcg: f64,
    /// nDCG@k of each question, in file order.
    pub per_question: Vec<f64>,
    /// Query times in milliseconds, every measured run.
    pub times: Vec<f64>,
    /// Passages in the index.
    pub passages: usize,
    /// Bytes the index takes on disk.
    pub index_bytes: u64,
    /// SHA-256 of the passages the combination stores; `None` in a record of an older format,
    /// which is measured again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passages_hash: Option<String>,
    /// The embedding, retrieval and store settings, as JSON: a combination with other settings
    /// is never equivalent, whatever its passages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_key: Option<String>,
    /// The label of the measured combination this one reuses, when its passages are the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_as: Option<String>,
}

/// Puts `record` in `records`, in place of the record of the same combination, or at the end.
pub fn put(records: &mut Vec<Record>, record: Record) {
    if let Some(slot) = records
        .iter_mut()
        .find(|done| done.settings == record.settings)
    {
        *slot = record;
    } else {
        records.push(record);
    }
}

/// The records already written in `dir`. A line that does not read (an interrupted write) is
/// left out, so that combination runs again.
pub fn load(dir: &Path) -> Vec<Record> {
    let Ok(text) = fs::read_to_string(dir.join(FILE)) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// Appends `record` to the file of `dir`, so it survives an interruption.
pub fn append(dir: &Path, record: &Record) -> Result<()> {
    let path: PathBuf = dir.join(FILE);
    let io = |source| Error::Io {
        path: path.clone(),
        source,
    };
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(io)?;
    let line = serde_json::to_string(record).map_err(|err| Error::Eval(err.to_string()))?;
    writeln!(file, "{line}").map_err(io)?;
    file.sync_data().map_err(io)
}
