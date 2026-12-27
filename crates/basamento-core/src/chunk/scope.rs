//! The sections a passage's own lines touch. A passage that crosses sections (`fixed`) records
//! every heading path it touches, so the scorer can credit each section it holds.

use super::blocks::{parse_blocks, sections, Section};
use super::Passage;
use crate::error::Result;

/// First and last line of a section, and its heading path.
pub(super) type Span = (usize, usize, String);

/// Sets `sections` of each passage of a Markdown document. Plain text has no sections: nothing
/// is set, and the passages keep the empty list they were made with.
pub(super) fn attach(text: &str, markdown: bool, passages: &mut [Passage]) -> Result<()> {
    if !markdown {
        return Ok(());
    }
    let spans = heading_spans(&sections(parse_blocks(text, true)?));
    for passage in passages {
        passage.sections = touched(&spans, passage.start_line, passage.end_line);
    }
    Ok(())
}

/// First and last line of each section, with its heading path.
pub(super) fn heading_spans(sections: &[Section]) -> Vec<Span> {
    sections
        .iter()
        .filter_map(|section| {
            let first = section.blocks.first()?.start;
            let last = section.blocks.last()?.end;
            Some((first, last, section.path.clone()))
        })
        .collect()
}

/// The distinct heading paths, in order, of the sections whose lines overlap `first..=last`.
pub(super) fn touched(spans: &[Span], first: usize, last: usize) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for (from, to, path) in spans {
        if *from <= last && *to >= first && !paths.contains(path) {
            paths.push(path.clone());
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::touched;

    #[test]
    fn a_window_over_two_sections_lists_both_and_not_a_third() {
        let spans = vec![
            (1, 3, "A".to_owned()),
            (4, 6, "B".to_owned()),
            (7, 9, "C".to_owned()),
        ];
        assert_eq!(touched(&spans, 3, 4), ["A", "B"]);
        assert_eq!(touched(&spans, 5, 5), ["B"]);
    }
}
