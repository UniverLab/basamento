//! `query --by-document`: the ranking over the whole collection, grouped by document.
//! Temporary folders and the fake embedder only; no network, no model download.
#![cfg_attr(
    test,
    allow(
        clippy::string_slice,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::expect_used,
        clippy::indexing_slicing
    )
)]

use std::fs;
use std::path::Path;

use basamento_core::embed::fake::FakeEmbedder;
use basamento_core::embed::{Embedder, EmbedderSource};
use basamento_core::error::Result;
use basamento_core::filter::{self, Filter};
use basamento_core::multi::{self, Answer, Request};
use basamento_core::query::Mode;
use basamento_core::rerank::fake::FakeReranker;
use basamento_core::rerank::MODEL_NAME;
use basamento_core::{init, sync_with, Progress};
use tempfile::TempDir;

/// An embedder source that hands out the fake embedder, for searches that need one.
struct Source {
    held: Option<Box<dyn Embedder>>,
}

impl EmbedderSource for Source {
    fn embedder(
        &mut self,
        _root: &Path,
        _env: Option<&str>,
        _embed: &basamento_core::config::Embed,
        _progress: &mut dyn FnMut(Progress),
    ) -> Result<&mut dyn Embedder> {
        if self.held.is_none() {
            self.held = Some(Box::new(FakeEmbedder::new()));
        }
        Ok(self.held.as_deref_mut().expect("embedder was just set"))
    }
}

/// A synced collection of `notes` (name and text). `extra` switches a template key on:
/// `"parents"` sets `[chunk] parent`, `"rerank"` sets `[retrieve] rerank` to the fake model.
/// Tables cannot be repeated, so the commented template lines are switched on instead.
fn collection(notes: &[(String, String)], extra: &str) -> TempDir {
    let dir = TempDir::new().expect("temp dir");
    init(dir.path()).expect("init");
    for (name, text) in notes {
        fs::write(dir.path().join(name), text).expect("note written");
    }
    let config = dir.path().join("basamento.toml");
    let mut text = fs::read_to_string(&config).expect("basamento.toml");
    if extra == "parents" {
        text = text.replace("# parent = false", "parent = true");
        assert!(text.contains("parent = true"), "parent switched on");
    } else if extra == "rerank" {
        text = text.replace("# rerank = \"none\"", &format!("rerank = \"{MODEL_NAME}\""));
        assert!(
            text.contains(&format!("rerank = \"{MODEL_NAME}\"")),
            "rerank switched on"
        );
    } else {
        assert!(extra.is_empty(), "unknown switch: {extra}");
    }
    fs::write(&config, text).expect("config written");
    sync_with(dir.path(), &mut FakeEmbedder::new(), &mut |_| {}).expect("sync");
    dir
}

/// Searches one collection folder, grouped by document when asked.
fn search(
    dir: &Path,
    text: &str,
    mode: Mode,
    limit: usize,
    by_document: bool,
    reranker: Option<&dyn basamento_core::rerank::Reranker>,
) -> Answer {
    let filter = Filter::default();
    search_where(dir, text, mode, limit, by_document, reranker, &filter)
}

/// Searches one collection folder under `filter`, grouped by document when asked.
fn search_where(
    dir: &Path,
    text: &str,
    mode: Mode,
    limit: usize,
    by_document: bool,
    reranker: Option<&dyn basamento_core::rerank::Reranker>,
    filter: &Filter,
) -> Answer {
    let selection = vec![("notes".to_owned(), dir.to_path_buf())];
    let request = Request {
        text,
        mode,
        limit,
        no_sync: true,
        env: None,
        filter,
        reranker,
        by_document,
    };
    let mut source = Source { held: None };
    multi::search(&selection, &request, &mut |_| {}, &mut source).expect("search")
}

/// The files of an answer, in order.
fn files(answer: &Answer) -> Vec<&str> {
    answer
        .hits
        .iter()
        .map(|hit| hit.hit.entry.file.as_str())
        .collect()
}

/// Sixty documents, each one passage; the query is the whole text of the last one.
fn sixty() -> (Vec<(String, String)>, String) {
    let mut notes = Vec::new();
    for n in 0..60 {
        notes.push((
            format!("doc{n:02}.md"),
            format!("Screening note {n:02}: the balance needs calibration every week.\n"),
        ));
    }
    let query = notes[59].1.trim_end().to_owned();
    (notes, query)
}

#[test]
fn by_document_lists_every_document_past_fifty() {
    let (notes, query) = sixty();
    let dir = collection(&notes, "");
    for mode in [Mode::Meaning, Mode::Hybrid] {
        let answer = search(dir.path(), &query, mode, 60, true, None);
        assert!(
            answer.problems.is_empty(),
            "problems: {:?}",
            answer.problems
        );
        assert_eq!(answer.hits.len(), 60, "every document is listed");
        assert_eq!(files(&answer)[0], "doc59.md", "the exact match comes first");
        let mut listed = files(&answer);
        listed.sort_unstable();
        let mut expected: Vec<&str> = (0..60).map(|n| notes[n].0.as_str()).collect();
        expected.sort_unstable();
        assert_eq!(listed, expected, "no document is missing");
        for hit in &answer.hits {
            assert!(hit.hit.matched.is_empty(), "no parent places");
            assert!(hit.hit.rerank.is_none(), "no second pass");
            assert_eq!(hit.hit.found_by, mode);
        }
    }
}

#[test]
fn by_document_limit_counts_documents() {
    let (notes, query) = sixty();
    let dir = collection(&notes, "");
    let answer = search(dir.path(), &query, Mode::Meaning, 5, true, None);
    assert_eq!(answer.hits.len(), 5);
    assert_eq!(files(&answer)[0], "doc59.md");
}

#[test]
fn by_document_beyond_4096_passages_is_not_truncated() {
    let mut notes = Vec::new();
    for n in 0..4100 {
        notes.push((
            format!("doc{n:04}.md"),
            format!("Screening note {n:04}: the balance needs calibration every week.\n"),
        ));
    }
    let query = notes[4099].1.trim_end().to_owned();
    let dir = collection(&notes, "");
    for mode in [Mode::Meaning, Mode::Hybrid] {
        let answer = search(dir.path(), &query, mode, 4100, true, None);
        assert_eq!(answer.hits.len(), 4100, "no passage is cut off");
        assert_eq!(files(&answer)[0], "doc4099.md");
    }
}

/// Three documents; `a.md` holds two passages (neither packs into the other: each is near
/// the passage limit), the first of which is the whole query.
fn three() -> (Vec<(String, String)>, String) {
    let passage = "Alpha calibration of the balance. ".repeat(30);
    let passage = passage.trim_end().to_owned();
    let second = "Beta calibration of the weight. ".repeat(30);
    let second = second.trim_end().to_owned();
    let notes = vec![
        ("a.md".to_owned(), format!("{passage}\n\n{second}\n")),
        (
            "b.md".to_owned(),
            "Weekly calibration of the workshop balance.\n".to_owned(),
        ),
        ("c.md".to_owned(), "Lunch menu for Friday.\n".to_owned()),
    ];
    (notes, passage)
}

/// The files of an ordinary ranking, keeping each file's first place only.
fn first_places(answer: &Answer) -> Vec<&str> {
    let mut seen = std::collections::HashSet::new();
    let mut order = Vec::new();
    for file in files(answer) {
        if seen.insert(file) {
            order.push(file);
        }
    }
    order
}

#[test]
fn by_document_order_follows_each_best_passage() {
    let (notes, query) = three();
    let dir = collection(&notes, "");
    for mode in [Mode::Words, Mode::Meaning, Mode::Hybrid] {
        let grouped = search(dir.path(), &query, mode, 5, true, None);
        let plain = search(dir.path(), &query, mode, 5, false, None);
        assert_eq!(
            files(&grouped),
            first_places(&plain),
            "a document takes the place of its best passage in {mode:?}"
        );
        assert_eq!(files(&grouped)[0], "a.md", "the exact match comes first");
        // Words lists only the documents that hold a word; meaning and hybrid list every
        // document that has a passage.
        let mut listed = files(&grouped);
        listed.sort_unstable();
        let expected = if mode == Mode::Words {
            vec!["a.md", "b.md"]
        } else {
            vec!["a.md", "b.md", "c.md"]
        };
        assert_eq!(
            listed, expected,
            "every ranked document is listed in {mode:?}"
        );
    }
}

#[test]
fn by_document_where_keeps_only_matching_documents() {
    let (notes, query) = three();
    let dir = collection(&notes, "");
    let filter = filter::parse("path = \"b.md\"").expect("filter parses");
    for mode in [Mode::Words, Mode::Meaning, Mode::Hybrid] {
        let answer = search_where(dir.path(), &query, mode, 5, true, None, &filter);
        assert_eq!(
            files(&answer),
            vec!["b.md"],
            "only the matching document in {mode:?}"
        );
    }
}

#[test]
fn by_document_flag_off_leaves_passages() {
    let (notes, query) = three();
    let dir = collection(&notes, "");
    let plain = search(dir.path(), &query, Mode::Words, 5, false, None);
    let count = files(&plain).iter().filter(|file| **file == "a.md").count();
    assert_eq!(count, 2, "both passages of a.md are results");
}

#[test]
fn by_document_with_two_collections_is_refused() {
    let first = TempDir::new().expect("temp dir");
    let second = TempDir::new().expect("temp dir");
    let selection = vec![
        ("one".to_owned(), first.path().to_path_buf()),
        ("two".to_owned(), second.path().to_path_buf()),
    ];
    let filter = Filter::default();
    let request = Request {
        text: "calibration",
        mode: Mode::Words,
        limit: 5,
        no_sync: true,
        env: None,
        filter: &filter,
        reranker: None,
        by_document: true,
    };
    let mut source = Source { held: None };
    let refused = multi::search(&selection, &request, &mut |_| {}, &mut source);
    let message = refused
        .expect_err("two collections are refused")
        .to_string();
    assert!(message.contains("--in"), "names --in: {message}");
    assert!(message.contains("--all"), "names --all: {message}");
}

#[test]
fn by_document_second_pass_never_runs() {
    let (notes, query) = three();
    let dir = collection(&notes, "rerank");
    let fake = FakeReranker::new();
    let answer = search(dir.path(), &query, Mode::Hybrid, 5, true, Some(&fake));
    assert!(!answer.hits.is_empty());
    assert!(
        answer.hits.iter().all(|hit| hit.hit.rerank.is_none()),
        "no hit carries a rerank score"
    );
    assert!(fake.seen().is_empty(), "the reranker read nothing");
}

#[test]
fn by_document_parent_config_prints_the_passage() {
    let (notes, query) = three();
    let plain = collection(&notes, "");
    let with_parents = collection(&notes, "parents");
    let plain_hits = search(plain.path(), &query, Mode::Hybrid, 5, true, None);
    let parent_hits = search(with_parents.path(), &query, Mode::Hybrid, 5, true, None);
    let texts = |answer: &Answer| {
        answer
            .hits
            .iter()
            .map(|hit| {
                (
                    hit.hit.entry.file.clone(),
                    hit.hit.entry.passage.text.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(texts(&plain_hits), texts(&parent_hits));
    // Hybrid lists every document that has a passage, with or without parents.
    assert_eq!(parent_hits.hits.len(), 3);
    let first = &parent_hits.hits[0].hit;
    assert_eq!(first.entry.file, "a.md");
    assert!(
        !first.entry.passage.text.contains("Beta calibration"),
        "the passage, not the joined parent, is printed"
    );
    assert!(first.matched.is_empty(), "no parent places");
}
