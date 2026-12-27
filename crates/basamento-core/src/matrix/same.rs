//! Equivalent combinations: two combinations whose passages, settings and second pass are the
//! same measure the same thing, so the later one reuses the measured one's record.

use super::grid::{self, Combo};
use super::record::Record;

/// The first earlier combination whose saved record is the measured one for these passages and
/// settings. A record that reuses another is never a twin: the measured one is the twin.
#[must_use]
pub fn twin_of<'a>(
    earlier: &[Combo],
    records: &'a [Record],
    digest: &str,
    key: &str,
) -> Option<&'a Record> {
    earlier.iter().find_map(|combo| {
        let label = grid::combo_label(combo);
        records.iter().find(|done| {
            done.settings == label
                && done.same_as.is_none()
                && done.passages_hash.as_deref() == Some(digest)
                && done.settings_key.as_deref() == Some(key)
        })
    })
}
