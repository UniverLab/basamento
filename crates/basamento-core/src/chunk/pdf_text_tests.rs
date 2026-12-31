//! Tests of how PDF paragraphs are cut under each strategy. The input is three pages with one
//! marker word per page: Alpha on page 1, Beta on page 2 and Gamma on page 3.

use super::*;
use crate::config;

static CHARS: Chars = Chars;

/// Counts whitespace-separated words: the unit of `unit = "tokens"` in these tests.
struct Words;

impl Measure for Words {
    fn size(&self, text: &str) -> Result<usize> {
        Ok(text.split_whitespace().count())
    }
}

static WORDS: Words = Words;

/// Page 1 is 40 characters with two sentences, page 2 is one 9-character sentence, and page 3
/// is 40 characters with two sentences.
fn pages() -> Vec<(usize, String)> {
    vec![
        (1, "Alpha one is here. Alpha two follows it.".to_owned()),
        (2, "Beta one.".to_owned()),
        (3, "Gamma one is here. Gamma two follows it.".to_owned()),
    ]
}

/// Sentence vectors for [`pages`]: the first two sentences point one way and the rest the other,
/// so `semantic` cuts between sentence two (page 1) and sentence three (page 2).
fn vectors_for(paragraphs: &[(usize, String)]) -> Vec<Vec<f32>> {
    let count = sentence_texts_of(&Content::Pages(paragraphs.to_vec()))
        .map(|texts| texts.len())
        .unwrap_or(0);
    (0..count)
        .map(|index| {
            if index < 2 {
                vec![1.0, 0.0]
            } else {
                vec![0.0, 1.0]
            }
        })
        .collect()
}

fn cut<'a>(
    strategy: Strategy,
    measure: &'a dyn Measure,
    vectors: Option<&'a [Vec<f32>]>,
    max: usize,
    overlap: usize,
) -> Cut<'a> {
    Cut {
        limits: Limits {
            max_chars: max,
            overlap_chars: overlap,
        },
        strategy,
        threshold: config::SEMANTIC_THRESHOLD,
        measure,
        sentence_vectors: vectors,
        parent_max: None,
        context: false,
        model: None,
    }
}

/// Cuts [`pages`] with a 60-character limit and no overlap, through the [`Splitter`].
fn cut_pages(strategy: Strategy) -> Vec<Passage> {
    let paragraphs = pages();
    let vectors = vectors_for(&paragraphs);
    let settings = cut(strategy, &CHARS, Some(&vectors), 60, 0);
    Splitter
        .chunk(&Content::Pages(paragraphs), &settings)
        .expect("chunks")
}

const ALL: [Strategy; 4] = [
    Strategy::Markdown,
    Strategy::Recursive,
    Strategy::Fixed,
    Strategy::Semantic,
];

fn texts(passages: &[Passage]) -> Vec<String> {
    passages.iter().map(|p| p.text.clone()).collect()
}

#[test]
fn fixed_and_semantic_cut_differently_from_markdown() {
    let markdown = texts(&cut_pages(Strategy::Markdown));
    assert_ne!(texts(&cut_pages(Strategy::Fixed)), markdown);
    assert_ne!(texts(&cut_pages(Strategy::Semantic)), markdown);
}

#[test]
fn markdown_and_recursive_keep_the_page_paragraph_passages() {
    let paragraphs = pages();
    let vectors = vectors_for(&paragraphs);
    let settings = cut(Strategy::Markdown, &CHARS, Some(&vectors), 60, 0);
    let expected = chunk_pages(&paragraphs, &settings).expect("chunks");
    assert_eq!(cut_pages(Strategy::Markdown), expected);
    assert_eq!(cut_pages(Strategy::Recursive), expected);
}

#[test]
fn markdown_passage_spans_the_page_break_between_pages_one_and_two() {
    let passages = cut_pages(Strategy::Markdown);
    assert_eq!(passages[0].page_start, Some(1));
    assert_eq!(passages[0].page_end, Some(2));
    assert!(passages[0].text.contains("Alpha") && passages[0].text.contains("Beta"));
    assert_eq!(
        (passages[1].page_start, passages[1].page_end),
        (Some(3), Some(3))
    );
}

#[test]
fn fixed_window_crossing_a_page_break_cites_both_pages() {
    // The first window is 60 characters: all of page 1, then page 2, then the start of page 3.
    let passages = cut_pages(Strategy::Fixed);
    assert_eq!(passages[0].page_start, Some(1));
    assert_eq!(passages[0].page_end, Some(3));
    assert!(passages[0].text.contains("Alpha") && passages[0].text.contains("Gamma"));
}

#[test]
fn semantic_cut_between_pages_one_and_two_cites_each_side() {
    let passages = cut_pages(Strategy::Semantic);
    assert_eq!(passages[0].text, "Alpha one is here. Alpha two follows it.");
    assert_eq!(
        (passages[0].page_start, passages[0].page_end),
        (Some(1), Some(1))
    );
    assert_eq!(
        (passages[1].page_start, passages[1].page_end),
        (Some(2), Some(3))
    );
}

#[test]
fn every_passage_has_pages_and_no_lines_under_every_strategy() {
    for strategy in ALL {
        for passage in cut_pages(strategy) {
            assert_eq!((passage.start_line, passage.end_line), (0, 0));
            assert!(passage.heading_path.is_empty());
            let (Some(start), Some(end)) = (passage.page_start, passage.page_end) else {
                panic!("a PDF passage without pages under {strategy:?}");
            };
            assert!(start <= end, "{strategy:?}: pages {start}-{end}");
            if passage.text.contains("Alpha") {
                assert_eq!(start, 1, "{strategy:?}: {:?}", passage.text);
            }
            if passage.text.contains("Beta") {
                assert!(start <= 2 && 2 <= end, "{strategy:?}: {:?}", passage.text);
            }
            if passage.text.contains("Gamma") {
                assert_eq!(end, 3, "{strategy:?}: {:?}", passage.text);
            }
        }
    }
}

#[test]
fn unit_tokens_keeps_every_passage_within_the_limit_under_every_strategy() {
    let paragraphs = pages();
    let vectors = vectors_for(&paragraphs);
    for strategy in ALL {
        let settings = cut(strategy, &WORDS, Some(&vectors), 6, 0);
        let passages = Splitter
            .chunk(&Content::Pages(paragraphs.clone()), &settings)
            .expect("chunks");
        assert!(!passages.is_empty(), "{strategy:?} made no passages");
        for passage in passages {
            let words = Words.size(&passage.text).expect("counts");
            assert!(
                words <= 6,
                "{strategy:?}: {words} words in {:?}",
                passage.text
            );
        }
    }
}

#[test]
fn only_fixed_and_semantic_pdf_cuts_change_the_chunking_text() {
    let chunking = |strategy: &str| {
        let mut chunk = config::Config::default().chunk;
        chunk.strategy = strategy.to_owned();
        config::chunking_text(&chunk)
    };
    assert!(chunking("fixed").contains(";pdf_cut=1"));
    assert!(chunking("semantic").contains(";pdf_cut=1"));
    assert!(!chunking("markdown").contains("pdf_cut"));
    assert!(!chunking("recursive").contains("pdf_cut"));
}
