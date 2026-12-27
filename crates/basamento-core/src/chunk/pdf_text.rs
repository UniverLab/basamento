//! Cuts the paragraphs of a PDF. A PDF has no headings, so `markdown` and `recursive` pack its
//! paragraphs by page ([`super::pages`]). `fixed` and `semantic` cut the text the paragraphs
//! make, as they cut plain text, and each passage then takes the pages of its first and last
//! line of that text.

use super::{fixed, pages, semantic, Passage};
use crate::contract::{Cut, Strategy};
use crate::error::Result;

/// The text of a PDF: its paragraphs in order, joined by a blank line.
pub fn joined(paragraphs: &[(usize, String)]) -> String {
    paragraphs
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Cuts the paragraphs of a PDF, each with its page, with the strategy of `cut`.
pub fn chunk(paragraphs: &[(usize, String)], cut: &Cut) -> Result<Vec<Passage>> {
    let text = joined(paragraphs);
    let mut passages = match cut.strategy {
        Strategy::Fixed => fixed::chunk(&text, false, cut)?,
        Strategy::Semantic => semantic::chunk(&text, false, cut)?,
        Strategy::Markdown | Strategy::Recursive => return pages::chunk_pages(paragraphs, cut),
    };
    let lines = page_lines(paragraphs);
    for passage in &mut passages {
        locate(passage, &lines);
    }
    Ok(passages)
}

/// The first line of each paragraph in [`joined`], with the page it is on.
fn page_lines(paragraphs: &[(usize, String)]) -> Vec<(usize, usize)> {
    let mut line = 1;
    paragraphs
        .iter()
        .map(|(page, text)| {
            let first = (line, *page);
            line += text.matches('\n').count() + 2;
            first
        })
        .collect()
}

/// Replaces the lines of a passage of joined text with its pages. PDF passages have no lines
/// and no headings.
fn locate(passage: &mut Passage, lines: &[(usize, usize)]) {
    passage.page_start = page_of(lines, passage.start_line);
    passage.page_end = page_of(lines, passage.end_line);
    passage.start_line = 0;
    passage.end_line = 0;
    passage.heading_path.clear();
    passage.sections.clear();
}

/// The page of the paragraph that holds `line`: the last one that starts on or before it.
fn page_of(lines: &[(usize, usize)], line: usize) -> Option<usize> {
    lines
        .iter()
        .take_while(|(first, _)| *first <= line)
        .last()
        .map(|(_, page)| *page)
}
