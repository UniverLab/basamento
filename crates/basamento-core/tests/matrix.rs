//! `eval --matrix` on the bilingual fixture: counts, refusals, resume, the weak warning and
//! `--write`, with the fake embedder and temporary collections.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use basamento_core::embed::fake::FakeEmbedder;
use basamento_core::embed::Embedder;
use basamento_core::eval::QA_FILE;
use basamento_core::matrix::grid::{self, Setting};
use basamento_core::matrix::record::{self, Record};
use basamento_core::matrix::table::{self, render};
use basamento_core::matrix::write::write_winner;
use basamento_core::matrix::{plan, run, Deps, Outcome, Plan, Row, LIMIT};
use basamento_core::pipeline::pdf_runner;
use basamento_core::rerank::Reranker;
use basamento_core::sync::passages_digest;
use basamento_core::{sync_with, Config};
use tempfile::TempDir;
use toml::Value;

#[cfg(test)]
fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bilingual")
}

#[cfg(test)]
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("folder");
    for entry in fs::read_dir(from).expect("fixture folder") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).expect("copy");
        }
    }
}

/// A temporary copy of the fixture, synced with the fake embedder.
#[cfg(test)]
fn synced() -> TempDir {
    let dir = TempDir::new().expect("temp dir");
    copy_tree(&fixture(), dir.path());
    sync_with(dir.path(), &mut FakeEmbedder::new(), &mut |_| {}).expect("sync");
    dir
}

#[cfg(test)]
fn qa_text(dir: &Path) -> String {
    fs::read_to_string(dir.join(QA_FILE)).expect("questions")
}

fn matrix(entries: &[(&str, Vec<Value>)]) -> BTreeMap<String, Vec<Value>> {
    entries
        .iter()
        .map(|(key, values)| ((*key).to_owned(), values.clone()))
        .collect()
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn no_reranker(
    _: &basamento_core::config::Retrieve,
) -> basamento_core::Result<Option<Box<dyn Reranker>>> {
    Ok(None)
}

#[test]
fn a_matrix_lists_every_valid_combination() {
    let dir = synced();
    let qa = qa_text(dir.path());
    let values = matrix(&[
        ("chunk.strategy", vec![text("markdown"), text("fixed")]),
        ("retrieve.top_k", vec![Value::Integer(3), Value::Integer(5)]),
    ]);
    let plan = plan(dir.path(), None, QA_FILE, &qa, &values, None).expect("plan");
    assert_eq!(plan.grid.valid.len(), 4);
    assert!(plan.grid.invalid.is_empty());
    assert_eq!(plan.chunk_sets, 2);
    assert_eq!(plan.embed_sets, 1);
}

#[test]
fn an_invalid_combination_is_named_with_its_reason() {
    let dir = synced();
    let qa = qa_text(dir.path());
    // A semantic threshold only means something with `strategy = "semantic"`.
    let values = matrix(&[("chunk.semantic_threshold", vec![Value::Float(0.5)])]);
    let plan = plan(dir.path(), None, QA_FILE, &qa, &values, None).expect("plan");
    assert!(plan.grid.valid.is_empty());
    assert_eq!(plan.grid.invalid.len(), 1);
    let reason = plan.grid.invalid[0].reason.clone();
    assert!(!reason.is_empty());
    assert!(reason.contains("semantic_threshold"), "{reason}");
}

#[test]
fn more_than_the_limit_needs_max_combinations() {
    let dir = synced();
    let qa = qa_text(dir.path());
    let sizes: Vec<Value> = (0..=LIMIT)
        .map(|n| Value::Integer(1000 + i64::try_from(n).unwrap_or(0)))
        .collect();
    let values = matrix(&[("chunk.max_passage_chars", sizes)]);
    assert!(plan(dir.path(), None, QA_FILE, &qa, &values, None).is_err());
    let plan = plan(dir.path(), None, QA_FILE, &qa, &values, Some(LIMIT + 1)).expect("plan");
    assert_eq!(plan.grid.valid.len() + plan.grid.invalid.len(), LIMIT + 1);
}

#[test]
fn a_matrix_with_fewer_than_thirty_questions_is_weak() {
    let dir = synced();
    let qa = qa_text(dir.path());
    let values = matrix(&[("retrieve.top_k", vec![Value::Integer(3)])]);
    let plan = plan(dir.path(), None, QA_FILE, &qa, &values, None).expect("plan");
    let mut progress = |_: basamento_core::Progress| {};
    let mut embed =
        |_: &basamento_core::config::Embed| -> basamento_core::Result<Box<dyn Embedder>> {
            Ok(Box::new(FakeEmbedder::new()))
        };
    let mut rerank = no_reranker;
    let deps = Deps {
        embedder: &mut embed,
        reranker: &mut rerank,
        progress: &mut progress,
        assume_yes: true,
        approve: &mut |_| basamento_core::prompt::Answer::NoTerminal,
    };
    let outcome = run(dir.path(), None, &plan, 5, deps).expect("run");
    assert!(outcome.weak);
    assert!(render(&outcome).contains("weak comparison: 10 questions, at least 30"));
    assert_eq!(outcome.rows.len(), 1);
    assert_eq!(outcome.winner, Some(0));
}

/// A plan of one combination, and the folder its records go in.
#[cfg(test)]
fn one_combination(root: &Path, qa: &str) -> (Plan, PathBuf) {
    let values = matrix(&[("retrieve.top_k", vec![Value::Integer(4)])]);
    let plan = plan(root, None, QA_FILE, qa, &values, None).expect("plan");
    let folder = root.join(".basamento/matrix").join(&plan.hash);
    (plan, folder)
}

#[test]
fn an_interrupted_matrix_continues_from_its_records() {
    let dir = synced();
    let qa = qa_text(dir.path());
    let (plan, folder) = one_combination(dir.path(), &qa);
    fs::create_dir_all(&folder).expect("folder");
    let answered = 10;
    record::append(
        &folder,
        &Record {
            settings: grid::combo_label(&plan.grid.valid[0]),
            recall: 0.5,
            mrr: 0.5,
            ndcg: 0.25,
            per_question: vec![0.25; answered],
            times: vec![1.0, 2.0, 3.0],
            passages: 7,
            index_bytes: 4096,
            passages_hash: Some("x".to_owned()),
            settings_key: Some(String::new()),
            same_as: None,
        },
    )
    .expect("record");
    // The embedder must not be needed: the only combination is already recorded.
    let mut progress = |_: basamento_core::Progress| {};
    let mut embed =
        |_: &basamento_core::config::Embed| -> basamento_core::Result<Box<dyn Embedder>> {
            panic!("a recorded combination must not be built again")
        };
    let mut rerank = no_reranker;
    let deps = Deps {
        embedder: &mut embed,
        reranker: &mut rerank,
        progress: &mut progress,
        assume_yes: true,
        approve: &mut |_| basamento_core::prompt::Answer::NoTerminal,
    };
    let outcome = run(dir.path(), None, &plan, 4, deps).expect("run");
    assert_eq!(outcome.rows[0].ndcg, 0.25);
    assert_eq!(outcome.rows[0].passages, 7);
    assert!(
        !folder.exists(),
        "the folder is removed when the matrix completes"
    );
}

#[test]
fn write_keeps_the_comments_and_the_other_settings() {
    let dir = TempDir::new().expect("temp dir");
    let path = dir.path().join("basamento.toml");
    fs::write(
        &path,
        "# keep this comment\n[chunk]\nmax_passage_chars = 1600 # size\noverlap_chars = 200\n",
    )
    .expect("write");
    let winner: Vec<Setting> = vec![("chunk.max_passage_chars".to_owned(), Value::Integer(800))];
    write_winner(&path, &winner).expect("write winner");
    let saved = fs::read_to_string(&path).expect("read");
    assert!(saved.contains("# keep this comment"), "{saved}");
    assert!(saved.contains("max_passage_chars = 800 # size"), "{saved}");
    assert!(saved.contains("overlap_chars = 200"), "{saved}");
    let read: Config = basamento_core::config::load(dir.path()).expect("still readable");
    assert_eq!(read.chunk.max_passage_chars, 800);
}

#[test]
fn the_json_names_the_winner_and_the_weak_comparison() {
    let row = Row {
        settings: vec![("chunk.strategy".to_owned(), text("fixed"))],
        label: "chunk.strategy=fixed".to_owned(),
        recall: 1.0,
        mrr: 0.5,
        ndcg: 0.75,
        interval: (0.0, 0.1),
        tied: true,
        p50_ms: Some(12.0),
        p95_ms: Some(20.0),
        passages: 9,
        index_bytes: 2048,
        same_as: None,
    };
    let outcome = Outcome {
        k: 5,
        questions: 10,
        weak: true,
        invalid: Vec::new(),
        rows: vec![row],
        winner: Some(0),
    };
    let json = table::to_json(&outcome, false);
    assert_eq!(json["json_version"], 2);
    assert_eq!(json["k"], 5);
    assert_eq!(json["questions"], 10);
    assert_eq!(json["weak"], true);
    let combination = &json["combinations"][0];
    assert_eq!(combination["settings"], "chunk.strategy=fixed");
    assert_eq!(combination["tied"], true);
    assert_eq!(combination["winner"], true);
    assert_eq!(combination["passages"], 9);
    assert!(render(&outcome).contains("weak comparison: 10 questions"));
}

fn row_labelled(label: &str) -> Row {
    Row {
        settings: vec![("chunk.strategy".to_owned(), text("fixed"))],
        label: label.to_owned(),
        recall: 1.0,
        mrr: 0.5,
        ndcg: 0.75,
        interval: (0.0, 0.1),
        tied: false,
        p50_ms: None,
        p95_ms: None,
        passages: 9,
        index_bytes: 2048,
        same_as: None,
    }
}

#[test]
fn the_table_prints_every_label_in_full() {
    let first = "chunk.strategy=fixed retrieve.mode=words parse.pdf=alpha";
    let second = "chunk.strategy=fixed retrieve.mode=words parse.pdf=beta";
    assert!(first.chars().count() > 44 && second.chars().count() > 44);
    let outcome = Outcome {
        k: 5,
        questions: 30,
        weak: false,
        invalid: Vec::new(),
        rows: vec![row_labelled(first), row_labelled(second)],
        winner: Some(0),
    };
    let text = render(&outcome);
    assert!(text.contains(first), "{text}");
    assert!(text.contains(second), "{text}");
    let widths: Vec<usize> = text.lines().map(|line| line.chars().count()).collect();
    assert!(widths.iter().all(|width| *width == widths[0]), "{text}");
}

#[test]
fn a_missing_matrix_says_so_with_an_example() {
    let mut row = row_labelled("parse.pdf=pdf-extract");
    row.settings = Vec::new();
    let outcome = Outcome {
        k: 5,
        questions: 10,
        weak: true,
        invalid: Vec::new(),
        rows: vec![row],
        winner: Some(0),
    };
    let text = render(&outcome);
    assert!(text.contains("no [eval.matrix]"), "{text}");
    assert!(text.contains("nothing is compared"), "{text}");
    assert!(
        text.contains("\"chunk.strategy\" = [\"markdown\", \"fixed\"]"),
        "{text}"
    );
    assert!(
        text.contains("\"retrieve.mode\" = [\"words\", \"hybrid\"]"),
        "{text}"
    );
}

#[test]
fn write_with_no_matrix_saves_nothing() {
    use basamento_core::matrix::cli::write_winner as save;
    let dir = TempDir::new().expect("temp dir");
    fs::write(dir.path().join("basamento.toml"), "").expect("config");
    let mut row = row_labelled("parse.pdf=pdf-extract");
    row.settings = Vec::new();
    let outcome = Outcome {
        k: 5,
        questions: 10,
        weak: true,
        invalid: Vec::new(),
        rows: vec![row],
        winner: Some(0),
    };
    assert!(save(dir.path(), &outcome).expect("write").is_none());
    assert_eq!(
        fs::read_to_string(dir.path().join("basamento.toml")).expect("read"),
        ""
    );
}

#[test]
fn write_when_the_winner_is_the_current_recipe_saves_nothing() {
    use basamento_core::matrix::cli::write_winner as save;
    let dir = TempDir::new().expect("temp dir");
    fs::write(dir.path().join("basamento.toml"), "").expect("config");
    // The defaults already hold `retrieve.mode = "hybrid"`.
    let mut row = row_labelled("retrieve.mode=hybrid parse.pdf=pdf-extract");
    row.settings = vec![("retrieve.mode".to_owned(), text("hybrid"))];
    let outcome = Outcome {
        k: 5,
        questions: 10,
        weak: true,
        invalid: Vec::new(),
        rows: vec![row],
        winner: Some(0),
    };
    assert!(save(dir.path(), &outcome).expect("write").is_none());
    assert_eq!(
        fs::read_to_string(dir.path().join("basamento.toml")).expect("read"),
        ""
    );
}

#[test]
fn the_settings_column_is_never_narrower_than_its_header() {
    let outcome = Outcome {
        k: 5,
        questions: 30,
        weak: false,
        invalid: Vec::new(),
        rows: vec![row_labelled("a=b")],
        winner: None,
    };
    let text = render(&outcome);
    let header = text.lines().next().expect("a header line");
    assert!(header.starts_with("    settings "), "{text}");
    let widths: Vec<usize> = text.lines().map(|line| line.chars().count()).collect();
    assert!(widths.iter().all(|width| *width == widths[0]), "{text}");
}

/// A fake embedder that counts the queries it embeds, so a test sees how often a combination is
/// searched.
struct Counting {
    inner: FakeEmbedder,
    queries: Rc<Cell<usize>>,
}

impl Embedder for Counting {
    fn model_id(&self) -> &str {
        self.inner.model_id()
    }

    fn dimensions(&self) -> usize {
        self.inner.dimensions()
    }

    fn embed_passages(&mut self, texts: &[&str]) -> basamento_core::Result<Vec<Vec<f32>>> {
        self.inner.embed_passages(texts)
    }

    fn embed_query(&mut self, text: &str) -> basamento_core::Result<Vec<f32>> {
        self.queries.set(self.queries.get() + 1);
        self.inner.embed_query(text)
    }

    fn count_tokens(&self, text: &str) -> basamento_core::Result<usize> {
        self.inner.count_tokens(text)
    }
}

/// Runs `values` over a fresh copy of the fixture with counting fake embedders. Returns the
/// outcome and the number of queries embedded.
#[cfg(test)]
fn run_counting(values: &BTreeMap<String, Vec<Value>>, resume: &[Record]) -> (Outcome, usize) {
    let dir = synced();
    let qa = qa_text(dir.path());
    let plan = plan(dir.path(), None, QA_FILE, &qa, values, None).expect("plan");
    let folder = dir.path().join(".basamento/matrix").join(&plan.hash);
    fs::create_dir_all(&folder).expect("folder");
    for record in resume {
        record::append(&folder, record).expect("record");
    }
    let queries = Rc::new(Cell::new(0));
    let mut progress = |_: basamento_core::Progress| {};
    let mut embed =
        |_: &basamento_core::config::Embed| -> basamento_core::Result<Box<dyn Embedder>> {
            Ok(Box::new(Counting {
                inner: FakeEmbedder::new(),
                queries: Rc::clone(&queries),
            }))
        };
    let mut rerank = no_reranker;
    let deps = Deps {
        embedder: &mut embed,
        reranker: &mut rerank,
        progress: &mut progress,
        assume_yes: true,
        approve: &mut |_| basamento_core::prompt::Answer::NoTerminal,
    };
    let outcome = run(dir.path(), None, &plan, 5, deps).expect("run");
    (outcome, queries.get())
}

#[test]
fn strategies_with_the_same_passages_are_measured_once() {
    let one = run_counting(&matrix(&[("chunk.strategy", vec![text("markdown")])]), &[]);
    let two = run_counting(
        &matrix(&[("chunk.strategy", vec![text("markdown"), text("recursive")])]),
        &[],
    );
    assert_eq!(two.0.rows.len(), 2);
    let copy = two
        .0
        .rows
        .iter()
        .find(|row| row.same_as.is_some())
        .expect("the second strategy copies the first");
    let measured = two
        .0
        .rows
        .iter()
        .find(|row| row.same_as.is_none())
        .expect("the first strategy is measured");
    assert_eq!(copy.same_as.as_deref(), Some(measured.label.as_str()));
    assert_eq!(copy.ndcg, one.0.rows[0].ndcg);
    assert_eq!(copy.index_bytes, one.0.rows[0].index_bytes);
    assert_eq!(two.1, one.1, "the copy is never searched");
    assert_eq!(two.0.winner, Some(0), "the winner is the measured row");
    assert!(render(&two.0).contains(&format!("same passages as {}", measured.label)));
}

#[test]
fn passages_that_differ_are_each_measured() {
    let values = matrix(&[("chunk.strategy", vec![text("markdown"), text("fixed")])]);
    let (outcome, _) = run_counting(&values, &[]);
    assert_eq!(outcome.rows.len(), 2);
    assert!(
        outcome.rows.iter().all(|row| row.same_as.is_none()),
        "{outcome:?}"
    );
}

#[test]
fn a_resumed_matrix_keeps_the_copy_of_a_saved_measurement() {
    let values = matrix(&[("chunk.strategy", vec![text("markdown"), text("recursive")])]);
    let dir = synced();
    let qa = qa_text(dir.path());
    let plan = plan(dir.path(), None, QA_FILE, &qa, &values, None).expect("plan");
    let config = &plan.grid.valid[0].config;
    let digest = passages_digest(
        dir.path(),
        config,
        &mut FakeEmbedder::new(),
        &pdf_runner().expect("runner"),
    )
    .expect("digest");
    let key =
        serde_json::to_string(&(&config.embed, &config.retrieve, &config.store)).expect("key");
    let label = grid::combo_label(&plan.grid.valid[0]);
    let saved = Record {
        settings: label.clone(),
        recall: 0.5,
        mrr: 0.5,
        ndcg: 0.25,
        per_question: vec![0.25; 10],
        times: vec![1.0],
        passages: 7,
        index_bytes: 4096,
        passages_hash: Some(digest),
        settings_key: Some(key),
        same_as: None,
    };
    let (outcome, queries) = run_counting(&values, &[saved]);
    assert_eq!(queries, 0, "the saved measurement is not searched again");
    let copy = outcome
        .rows
        .iter()
        .find(|row| row.same_as.is_some())
        .expect("a copy");
    assert_eq!(copy.same_as.as_deref(), Some(label.as_str()));
    assert_eq!(copy.ndcg, 0.25);
}

#[test]
fn the_json_names_a_copy_and_only_a_copy() {
    let mut copy = row_labelled("chunk.strategy=recursive");
    copy.same_as = Some("chunk.strategy=markdown".to_owned());
    let measured = row_labelled("chunk.strategy=markdown");
    let outcome = Outcome {
        k: 5,
        questions: 30,
        weak: false,
        invalid: Vec::new(),
        rows: vec![measured, copy],
        winner: Some(0),
    };
    let json = table::to_json(&outcome, false);
    assert!(json["combinations"][0].get("same_as").is_none());
    assert_eq!(
        json["combinations"][1]["same_as"],
        "chunk.strategy=markdown"
    );
    assert_eq!(json["json_version"], 2);
}

/// A weak outcome whose winner would change the file, for the `--write` refusal tests.
#[cfg(test)]
fn weak_outcome_wanting(value: &str, questions: usize, weak: bool) -> Outcome {
    let mut row = row_labelled(&format!("retrieve.mode={value}"));
    row.settings = vec![("retrieve.mode".to_owned(), text(value))];
    Outcome {
        k: 5,
        questions,
        weak,
        invalid: Vec::new(),
        rows: vec![row],
        winner: Some(0),
    }
}

#[test]
fn a_weak_write_with_a_new_winner_is_refused_and_leaves_the_file_alone() {
    use basamento_core::matrix::cli::{refusal_message, write_refused};
    let dir = TempDir::new().expect("temp dir");
    let path = dir.path().join("basamento.toml");
    fs::write(&path, "").expect("config");
    let outcome = weak_outcome_wanting("words", 10, true);
    let before = fs::read(&path).expect("read");
    let reason = write_refused(dir.path(), &outcome, true, false)
        .expect("refusal check")
        .expect("a weak write with a new winner is refused");
    assert!(reason.contains("10 questions"), "{reason}");
    assert!(reason.contains("20 more needed to reach 30"), "{reason}");
    assert!(reason.contains("--force"), "{reason}");
    assert_eq!(refusal_message(&outcome), reason);
    assert_eq!(
        fs::read(&path).expect("read"),
        before,
        "the file is byte for byte unchanged"
    );
}

#[test]
fn force_writes_a_weak_winner() {
    use basamento_core::matrix::cli::{write_refused, write_winner as save};
    let dir = TempDir::new().expect("temp dir");
    let path = dir.path().join("basamento.toml");
    fs::write(&path, "").expect("config");
    let outcome = weak_outcome_wanting("words", 10, true);
    assert!(
        write_refused(dir.path(), &outcome, true, true)
            .expect("refusal check")
            .is_none(),
        "--force writes anyway"
    );
    assert!(
        save(dir.path(), &outcome).expect("write").is_some(),
        "a new winner is saved"
    );
    let saved = fs::read_to_string(&path).expect("read");
    assert!(saved.contains("words"), "{saved}");
}

#[test]
fn thirty_questions_write_without_force() {
    use basamento_core::matrix::cli::write_refused;
    let dir = TempDir::new().expect("temp dir");
    fs::write(dir.path().join("basamento.toml"), "").expect("config");
    let outcome = weak_outcome_wanting("words", 30, false);
    assert!(
        write_refused(dir.path(), &outcome, true, false)
            .expect("refusal check")
            .is_none(),
        "30 questions are not weak"
    );
}

#[test]
fn a_weak_write_with_the_current_winner_is_not_refused() {
    use basamento_core::matrix::cli::{write_refused, write_winner as save};
    let dir = TempDir::new().expect("temp dir");
    let path = dir.path().join("basamento.toml");
    fs::write(&path, "").expect("config");
    // The defaults already hold `retrieve.mode = "hybrid"`.
    let outcome = weak_outcome_wanting("hybrid", 10, true);
    assert!(
        write_refused(dir.path(), &outcome, true, false)
            .expect("refusal check")
            .is_none(),
        "there is nothing to save"
    );
    assert!(
        save(dir.path(), &outcome).expect("write").is_none(),
        "the winner is already what the file holds"
    );
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "",
        "the file is unchanged"
    );
}

#[test]
fn the_json_says_whether_the_winner_was_written() {
    let outcome = weak_outcome_wanting("words", 10, true);
    let written = table::to_json(&outcome, true);
    assert_eq!(written["json_version"], 2);
    assert_eq!(written["written"], true);
    let refused = table::to_json(&outcome, false);
    assert_eq!(refused["json_version"], 2);
    assert_eq!(refused["written"], false);
}
