//! What `query`, `collections` and the freshness check print: the hits, the registered
//! collections and what a search did before it answered.

use std::time::SystemTime;

use basamento::output::{err_line, out_line, wrap_for_wizard};
use basamento_core::chunk::Passage;
use basamento_core::collections;
use basamento_core::summary::plural;
use basamento_core::{CollectionHit, Freshness, Result};

/// One block per collection: its name and folder, then what its index holds.
pub fn print_collections(rows: &[collections::Row], now: SystemTime) -> Result<()> {
    if rows.is_empty() {
        return out_line(
            "No collection is registered yet. Run `basamento setup` in a folder to start one.",
        );
    }
    for row in rows {
        let missing = if row.missing { " (folder missing)" } else { "" };
        out_line(format_args!(
            "{}  {}{missing}",
            row.name,
            row.folder.display()
        ))?;
        if let Some(problem) = &row.problem {
            out_line(format_args!("  problem: {problem}"))?;
        }
        out_line(format_args!(
            "  {}, {}, last sync {}",
            files_of(row),
            passages_of(row),
            synced_of(row, now)
        ))?;
    }
    Ok(())
}

fn files_of(row: &collections::Row) -> String {
    row.files
        .map_or_else(|| "-".to_owned(), |n| plural(n, "file"))
}

fn passages_of(row: &collections::Row) -> String {
    row.passages
        .map_or_else(|| "-".to_owned(), |n| plural(n, "passage"))
}

fn synced_of(row: &collections::Row, now: SystemTime) -> String {
    match (row.missing, row.last_sync) {
        (true, _) => "-".to_owned(),
        (false, Some(time)) => collections::ago(time, now),
        (false, None) => "never".to_owned(),
    }
}

/// Tells on stderr what the freshness check did, so the answer on stdout stays clean.
/// `prefix` names the collection when several are searched.
pub fn print_freshness(prefix: &str, fresh: &Freshness) {
    if fresh.synced > 0 {
        err_line(wrap_for_wizard(&format!(
            "{prefix}Synced {} changed {} before answering.",
            fresh.synced,
            if fresh.synced == 1 { "file" } else { "files" }
        )));
    } else if fresh.busy {
        err_line(wrap_for_wizard(&format!(
            "{prefix}Another sync is running in this collection, so the answer comes from the index as it is."
        )));
    } else if fresh.pending > 0 {
        err_line(wrap_for_wizard(&format!(
            "{prefix}{} changed {} not in the index yet; the answer comes from the index as it is. Run `basamento sync` to update them.",
            fresh.pending,
            if fresh.pending == 1 { "file is" } else { "files are" }
        )));
    }
}

/// Where a passage is in its file: pages for a PDF, lines for Markdown and text.
pub fn location(passage: &Passage) -> String {
    match (passage.page_start, passage.page_end) {
        (Some(first), Some(last)) if first == last => format!("page {first}"),
        (Some(first), Some(last)) => format!("pages {first}-{last}"),
        _ => format!("lines {}-{}", passage.start_line, passage.end_line),
    }
}

/// The passages of a search, numbered and cited, or why nothing matched.
pub fn print_hits(hits: &[CollectionHit], text: &str, empty: bool) -> Result<()> {
    if hits.is_empty() {
        if empty {
            return out_line(wrap_for_wizard(&format!(
                "The collection is empty, so nothing matches {text:?}. Run `basamento sync` to index the Markdown, text and PDF files in the folder."
            )));
        }
        return out_line(wrap_for_wizard(&format!(
            "No passage contains {text:?}. Try other words, or run `basamento sync` if you changed the notes."
        )));
    }
    for (n, item) in hits.iter().enumerate() {
        let entry = &item.hit.entry;
        out_line(wrap_for_wizard(&format!(
            "{}. [{}] {}, {}",
            n + 1,
            item.collection,
            entry.file,
            location(&entry.passage)
        )))?;
        if !entry.passage.heading_path.is_empty() {
            out_line(wrap_for_wizard(&format!(
                "   {}",
                entry.passage.heading_path
            )))?;
        }
        for line in entry.passage.text.lines() {
            out_line(wrap_for_wizard(&format!("   {line}")))?;
        }
        out_line("")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use basamento::output::{terminal_width, with_wizard_wrap, wrap_for_wizard};

    #[test]
    fn wizard_context_wraps_hit_prose_and_keeps_passage_indent() {
        with_wizard_wrap(|| {
            let width = terminal_width();
            // The empty-collection message `print_hits` wraps: long prose.
            let prose = "The collection is empty, so nothing matches \"what changed in the embedding model configuration last quarter?\". Run `basamento sync` to index the Markdown, text and PDF files in the folder.";
            let wrapped = wrap_for_wizard(prose);
            assert!(wrapped.lines().count() > 1, "{wrapped}");
            for line in wrapped.lines() {
                assert!(
                    line.chars().count() <= width,
                    "hit prose exceeds {width}: {line}"
                );
            }
            // A passage text line keeps its indent on every wrapped line.
            let passage = format!("   {}", "passage words ".repeat(20).trim_end());
            let wrapped_passage = wrap_for_wizard(&passage);
            assert!(wrapped_passage.lines().count() > 1, "{wrapped_passage}");
            for line in wrapped_passage.lines() {
                assert!(line.starts_with("   "), "{line}");
                assert!(
                    line.chars().count() <= width,
                    "passage line exceeds {width}: {line}"
                );
            }
        });
    }
}
