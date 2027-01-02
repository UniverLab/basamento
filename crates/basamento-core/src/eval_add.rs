//! `eval --add-questions`: grow `eval/qa.jsonl` by asking the person for questions.
//!
//! The loop asks for a question, searches the index as it is, and lets the person pick the
//! passages that answer it. Each accepted question is appended at once; existing lines are
//! never rewritten. No language model generates or judges anything.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use serde_json::{json, Value};

use crate::config::Config;
use crate::contract::{Hit, Store};
use crate::embed::Embedder;
use crate::error::{Error, Result};
use crate::eval::{self, Source, QA_EXAMPLE};
use crate::filter::Filter;
use crate::query::{query_at, Ask, Mode, Models};

/// Questions that make a comparison worth trusting; the loop counts towards this number.
pub const TARGET_QUESTIONS: usize = 30;

/// Results shown for each question before the person picks the ones that answer it.
pub const SHOWN_RESULTS: usize = 8;

/// How the loop talks to the person; the binary asks on the terminal, tests answer from a
/// script. Each method returns `None` when the person cancels that prompt.
pub trait EvalPrompts {
    /// Asks for a question; an empty answer ends the loop.
    fn ask_question(&mut self) -> Result<Option<String>>;
    /// Shows `rendered` (the results) and asks which answer the question: numbers like
    /// `1,3`, a file path, `none`, or `skip`.
    fn pick_sources(&mut self, rendered: &str) -> Result<Option<String>>;
    /// Shows `text` on the terminal.
    fn emit(&mut self, text: &str) -> Result<()>;
}

/// What `run_add` needs, already opened: the collection, its questions file, and its index.
pub struct AddCtx<'a> {
    /// The collection's folder.
    pub root: &'a Path,
    /// The questions file, usually `eval/qa.jsonl` under `root`.
    pub qa_path: &'a Path,
    /// The open index, read through the `Store` contract only.
    pub store: &'a dyn Store,
    /// The collection's settings.
    pub config: &'a Config,
    /// The embedding model, for the hybrid search of each question.
    pub embedder: &'a mut dyn Embedder,
    /// Whether a terminal is attached; without one nothing is asked.
    pub terminal: bool,
}

/// Asks questions until an empty one, appending each accepted one to the questions file.
/// Returns how many questions were added. Existing lines are never rewritten.
pub fn run_add(ctx: AddCtx<'_>, prompts: &mut dyn EvalPrompts) -> Result<usize> {
    let AddCtx {
        root,
        qa_path,
        store,
        config,
        embedder,
        terminal,
    } = ctx;
    if !terminal {
        prompts.emit(&format!(
            "Questions are asked on the terminal, and there is none here, so nothing was added. Each line of the questions file is one JSON question, for example: {QA_EXAMPLE}"
        ))?;
        return Ok(eval::load_questions(qa_path)?.len());
    }
    if !eval::is_indexed(store)? {
        prompts.emit(
            "The collection has no passages in the index yet, so there is nothing to ask about. Run `basamento sync` to index it, then add questions.",
        )?;
        return Ok(0);
    }
    prompts.emit(
        "Write each question in your own words, as you would ask it — not copied from the passage.",
    )?;
    let mut added = 0;
    loop {
        let known = eval::load_questions(qa_path)?;
        let Some(question) = trimmed(prompts.ask_question()?)? else {
            break;
        };
        if is_duplicate(&known, &question) {
            prompts.emit("That question is already asked; ask another one.")?;
            continue;
        }
        let hits = search(root, store, config, embedder, &question)?;
        let shown = head(&hits);
        prompts.emit(&render_hits(shown))?;
        match pick_answer(prompts, shown)? {
            Pick::Skip => prompts.emit("Skipped; nothing was added.")?,
            Pick::NoSources => {
                append_question(qa_path, &question, &[])?;
                added += 1;
                prompts.emit(&count_line(known.len() + 1))?;
            }
            Pick::Sources(sources) => {
                append_question(qa_path, &question, &sources)?;
                added += 1;
                prompts.emit(&count_line(known.len() + 1))?;
            }
        }
    }
    let total = eval::load_questions(qa_path)?.len();
    prompts.emit(&format!("Done: added {added}; {total} questions in total."))?;
    Ok(added)
}

/// Trims an answer; `None` (cancelled) and an empty answer both mean the loop ends.
fn trimmed(answer: Option<String>) -> Result<Option<String>> {
    match answer {
        None => Ok(None),
        Some(text) if text.trim().is_empty() => Ok(None),
        Some(text) => Ok(Some(text.trim().to_owned())),
    }
}

/// Whether `question` is already asked (whitespace aside).
fn is_duplicate(known: &[eval::Question], question: &str) -> bool {
    known.iter().any(|asked| asked.query.trim() == question)
}

/// Searches the index as it is, best first, for what might answer `question`.
fn search(
    root: &Path,
    store: &dyn Store,
    config: &Config,
    embedder: &mut dyn Embedder,
    question: &str,
) -> Result<Vec<Hit>> {
    let ask = Ask {
        text: question,
        mode: Mode::Hybrid,
        filter: &Filter::default(),
        limit: SHOWN_RESULTS,
        by_document: false,
    };
    let models = Models {
        embedder: Some(embedder),
        reranker: None,
    };
    query_at(root, store, config, ask, models)
}

/// At most the first page of results: never more than the person is shown.
fn head(hits: &[Hit]) -> &[Hit] {
    let end = hits.len().min(SHOWN_RESULTS);
    hits.get(..end).unwrap_or(hits)
}

/// The results for a person, or where else the answer may be named when none matched.
fn render_hits(hits: &[Hit]) -> String {
    if hits.is_empty() {
        return "No passage matched. Name the file that answers it, or say none.".to_owned();
    }
    hits.iter()
        .enumerate()
        .map(|(index, hit)| eval::format_hit(index + 1, hit))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What the pick answer means: nothing to add, or the sources it names.
enum Pick {
    Skip,
    NoSources,
    Sources(Vec<Source>),
}

/// Reads picks until one parses: numbers into `hits`, a file path, `none` or `skip`.
fn pick_answer(prompts: &mut dyn EvalPrompts, hits: &[Hit]) -> Result<Pick> {
    loop {
        let rendered = pick_prompt(hits.len());
        match parse_pick(prompts.pick_sources(&rendered)?, hits) {
            Ok(pick) => return Ok(pick),
            Err(hint) => prompts.emit(&hint)?,
        }
    }
}

/// The line under the results telling the person what to type.
fn pick_prompt(shown: usize) -> String {
    if shown == 0 {
        "Which file answers it: a file path, or none.".to_owned()
    } else {
        format!("Which answer it: numbers like 1,3 · a file path · none · skip (1-{shown} shown)")
    }
}

/// Reads one pick answer: `None` (cancelled) and `skip` add nothing, `none` adds an unanswered
/// question, numbers pick
/// results, anything else names a file.
fn parse_pick(answer: Option<String>, hits: &[Hit]) -> std::result::Result<Pick, String> {
    let text = match answer {
        None => return Ok(Pick::Skip),
        Some(text) => text.trim().to_owned(),
    };
    if text.is_empty() || is_word(&text, "skip") {
        return Ok(Pick::Skip);
    }
    if is_word(&text, "none") {
        return Ok(Pick::NoSources);
    }
    match parse_indices(&text, hits.len()) {
        Indices::Numbers(numbers) => Ok(Pick::Sources(sources_of(hits, &numbers))),
        Indices::NotNumbers => Ok(Pick::Sources(vec![Source {
            path: text,
            heading: None,
            page: None,
        }])),
        Indices::OutOfRange => Err(out_of_range(hits.len())),
    }
}

/// Whether `text` is `word` in any case.
fn is_word(text: &str, word: &str) -> bool {
    text.eq_ignore_ascii_case(word)
}

/// What a comma- or space-separated answer holds.
enum Indices {
    /// Every part is a result number.
    Numbers(Vec<usize>),
    /// Some part is not a number: the answer names a file.
    NotNumbers,
    /// A number outside what is shown.
    OutOfRange,
}

/// Reads the result numbers of an answer; anything else names a file.
fn parse_indices(text: &str, shown: usize) -> Indices {
    let mut numbers = Vec::new();
    for part in text.split([',', ' ', '\t']).filter(|part| !part.is_empty()) {
        match part.parse::<usize>() {
            Ok(number) if (1..=shown).contains(&number) => numbers.push(number),
            Ok(_) => return Indices::OutOfRange,
            Err(_) => return Indices::NotNumbers,
        }
    }
    if numbers.is_empty() {
        Indices::NotNumbers
    } else {
        Indices::Numbers(numbers)
    }
}

/// The hint when a number is outside what is shown.
fn out_of_range(shown: usize) -> String {
    if shown == 0 {
        "There is nothing numbered to pick: name a file path, or say none.".to_owned()
    } else {
        format!("Pick numbers between 1 and {shown}, a file path, none, or skip.")
    }
}

/// The sources of the picked results, each once: the file, and its heading or page when named.
fn sources_of(hits: &[Hit], numbers: &[usize]) -> Vec<Source> {
    let mut sources = Vec::new();
    for number in numbers {
        if let Some(hit) = hits.get(number - 1) {
            let source = source_of(hit);
            if !sources.contains(&source) {
                sources.push(source);
            }
        }
    }
    sources
}

/// The source a picked result names: its file, and its heading or page when it has one.
fn source_of(hit: &Hit) -> Source {
    let passage = &hit.entry.passage;
    if passage.heading_path.is_empty() {
        Source {
            path: hit.entry.file.clone(),
            heading: None,
            page: passage.page_start,
        }
    } else {
        Source {
            path: hit.entry.file.clone(),
            heading: Some(passage.heading_path.clone()),
            page: None,
        }
    }
}

/// Appends one question line to the questions file, creating its folder when needed. The file
/// is only appended to: existing lines are never read back for writing, only counted.
fn append_question(qa_path: &Path, question: &str, sources: &[Source]) -> Result<()> {
    if let Some(parent) = qa_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|source| Error::Io {
                path: parent.to_owned(),
                source,
            })?;
        }
    }
    let expected: Vec<Value> = sources
        .iter()
        .map(|source| {
            let mut cited = serde_json::Map::new();
            cited.insert("path".to_owned(), json!(source.path));
            if let Some(heading) = &source.heading {
                cited.insert("heading".to_owned(), json!(heading));
            }
            if let Some(page) = source.page {
                cited.insert("page".to_owned(), json!(page));
            }
            Value::Object(cited)
        })
        .collect();
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(qa_path)
        .map_err(|source| Error::Io {
            path: qa_path.to_owned(),
            source,
        })?;
    writeln!(
        file,
        "{}",
        json!({"query": question, "expected_sources": expected})
    )
    .map_err(|source| Error::Io {
        path: qa_path.to_owned(),
        source,
    })
}

/// The count after an accepted question, and how many are missing to reach the target.
fn count_line(total: usize) -> String {
    if total >= TARGET_QUESTIONS {
        format!("{total} questions; 30 reached, so the comparison is no longer weak.")
    } else {
        format!(
            "{total} questions ({} more to reach 30).",
            TARGET_QUESTIONS - total
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashSet, VecDeque};

    use crate::chunk::Passage;
    use crate::contract::{Commit, Counts, Entry, FieldSummary, FileRecord, Found, MODEL_KEY};
    use crate::embed::fake::FakeEmbedder;
    use crate::embed::DIMENSIONS;
    use crate::migrate::Layout;

    /// A store of canned passages: every word and vector search finds all of them.
    struct FakeStore {
        entries: Vec<Entry>,
        model: Option<String>,
    }

    fn entry(file: &str, heading: &str, text: &str) -> Entry {
        Entry {
            file: file.to_owned(),
            passage: Passage {
                heading_path: heading.to_owned(),
                start_line: 1,
                end_line: 2,
                page_start: None,
                page_end: None,
                text: text.to_owned(),
                sections: Vec::new(),
            },
            context: String::new(),
        }
    }

    fn record(path: &str) -> FileRecord {
        FileRecord {
            path: path.to_owned(),
            size: 0,
            mtime_ns: 0,
            sha256: String::new(),
            skipped: None,
            fields_ok: true,
        }
    }

    impl Store for FakeStore {
        fn location(&self) -> String {
            "fake".to_owned()
        }
        fn apply(&mut self, _commit: &Commit) -> Result<()> {
            Ok(())
        }
        fn files(&self) -> Result<Vec<FileRecord>> {
            let mut seen = HashSet::new();
            let mut out = Vec::new();
            for entry in &self.entries {
                if seen.insert(entry.file.clone()) {
                    out.push(record(&entry.file));
                }
            }
            Ok(out)
        }
        fn search_words(&self, _text: &str, _filter: &Filter, limit: usize) -> Result<Vec<i64>> {
            Ok(ids(&self.entries, limit))
        }
        fn search_vector(
            &self,
            _vector: &[f32],
            _filter: &Filter,
            limit: usize,
        ) -> Result<Vec<i64>> {
            Ok(ids(&self.entries, limit))
        }
        fn all_ids(&self, _filter: &Filter) -> Result<Vec<i64>> {
            Ok(ids(&self.entries, usize::MAX))
        }
        fn vectors_of(&self, ids: &[i64]) -> Result<Vec<(i64, Vec<f32>)>> {
            Ok(ids.iter().map(|id| (*id, vec![1.0; DIMENSIONS])).collect())
        }
        fn passages(&self, ids: &[i64]) -> Result<Vec<Found>> {
            Ok(ids
                .iter()
                .filter_map(|id| {
                    self.entries.get(id_to_index(*id)).map(|entry| Found {
                        id: *id,
                        entry: entry.clone(),
                    })
                })
                .collect())
        }
        fn parents(&self, _ids: &[i64]) -> Result<Vec<Found>> {
            Ok(Vec::new())
        }
        fn parent_ids(&self, ids: &[i64]) -> Result<Vec<Option<i64>>> {
            Ok(ids.iter().map(|_| None).collect())
        }
        fn cached_hashes(&self, _model: &str) -> Result<HashSet<String>> {
            Ok(HashSet::new())
        }
        fn store_vectors(&mut self, _model: &str, _items: &[(&str, &[f32])]) -> Result<()> {
            Ok(())
        }
        fn meta_get(&self, key: &str) -> Result<Option<String>> {
            Ok(if key == MODEL_KEY {
                self.model.clone()
            } else {
                None
            })
        }
        fn meta_set(&mut self, _key: &str, _value: &str) -> Result<()> {
            Ok(())
        }
        fn counts(&self) -> Result<Counts> {
            Ok(Counts {
                files: self.files()?.len(),
                passages: self.entries.len(),
            })
        }
        fn layout(&self) -> Result<Layout> {
            Ok(Layout::Current)
        }
        fn empty_files(&self) -> Result<Vec<String>> {
            Ok(Vec::new())
        }
        fn fields_summary(&self) -> Result<Vec<FieldSummary>> {
            Ok(Vec::new())
        }
        fn field_exists(&self, _name: &str) -> Result<bool> {
            Ok(false)
        }
        fn unreadable_count(&self) -> Result<usize> {
            Ok(0)
        }
    }

    fn ids(entries: &[Entry], limit: usize) -> Vec<i64> {
        (0..entries.len().min(limit)).map(index_to_id).collect()
    }

    fn index_to_id(index: usize) -> i64 {
        i64::try_from(index + 1).unwrap_or(i64::MAX)
    }

    fn id_to_index(id: i64) -> usize {
        usize::try_from(id).unwrap_or(1).saturating_sub(1)
    }

    /// Scripted answers: `None` is a cancelled prompt.
    struct FakePrompts {
        questions: VecDeque<Option<String>>,
        picks: VecDeque<Option<String>>,
        emitted: Vec<String>,
        rendered: Vec<String>,
    }

    impl FakePrompts {
        fn new(questions: &[Option<&str>], picks: &[Option<&str>]) -> Self {
            Self {
                questions: questions
                    .iter()
                    .map(|answer| answer.map(str::to_owned))
                    .collect(),
                picks: picks
                    .iter()
                    .map(|answer| answer.map(str::to_owned))
                    .collect(),
                emitted: Vec::new(),
                rendered: Vec::new(),
            }
        }
    }

    impl EvalPrompts for FakePrompts {
        fn ask_question(&mut self) -> Result<Option<String>> {
            Ok(self.questions.pop_front().flatten())
        }
        fn pick_sources(&mut self, rendered: &str) -> Result<Option<String>> {
            self.rendered.push(rendered.to_owned());
            Ok(self.picks.pop_front().flatten())
        }
        fn emit(&mut self, text: &str) -> Result<()> {
            self.emitted.push(text.to_owned());
            Ok(())
        }
    }

    struct Setup {
        dir: tempfile::TempDir,
        store: FakeStore,
        config: Config,
        embedder: FakeEmbedder,
    }

    impl Setup {
        fn with_entries(entries: Vec<Entry>) -> Self {
            let config = Config::default();
            let model = crate::embed::identity(&config.embed).ok();
            Self {
                dir: tempfile::TempDir::new().expect("temp dir"),
                store: FakeStore { entries, model },
                config,
                embedder: FakeEmbedder::new(),
            }
        }

        fn qa(&self) -> std::path::PathBuf {
            self.dir.path().join("eval").join("qa.jsonl")
        }

        fn run(
            &mut self,
            terminal: bool,
            prompts: &mut FakePrompts,
        ) -> (Result<usize>, std::path::PathBuf) {
            let qa = self.qa();
            let ctx = AddCtx {
                root: self.dir.path(),
                qa_path: &qa,
                store: &self.store,
                config: &self.config,
                embedder: &mut self.embedder,
                terminal,
            };
            (run_add(ctx, prompts), qa)
        }
    }

    fn two_entries() -> Vec<Entry> {
        vec![
            entry(
                "notes/scale.md",
                "Lab > Calibration",
                "check the balance daily\nsecond line\nthird line",
            ),
            entry("notes/other.md", "", "unrelated text here\nmore text"),
        ]
    }

    fn ten_entries() -> Vec<Entry> {
        (1..=10)
            .map(|number| {
                entry(
                    &format!("notes/n{number}.md"),
                    "Topic",
                    &format!("passage {number} first line\npassage {number} second line"),
                )
            })
            .collect()
    }

    fn qa_line(query: &str) -> String {
        serde_json::json!({"query": query, "expected_sources": [{"path": "notes/scale.md"}]})
            .to_string()
    }

    fn shown_numbers(rendered: &str) -> usize {
        rendered
            .lines()
            .filter(|line| {
                line.split_once(". ")
                    .is_some_and(|(number, _)| number.parse::<usize>().is_ok())
            })
            .count()
    }

    #[test]
    fn accept_appends_one_line_and_shows_eight_at_most() {
        let mut setup = Setup::with_entries(ten_entries());
        let mut prompts = FakePrompts::new(
            &[Some("how often do I check the balance"), None],
            &[Some("1,2")],
        );
        let (result, qa) = setup.run(true, &mut prompts);
        assert_eq!(result.expect("run"), 1);
        assert!(
            prompts
                .emitted
                .iter()
                .any(|line| line.contains("own words")),
            "hints at own words: {:?}",
            prompts.emitted
        );
        let hits_text = prompts
            .emitted
            .iter()
            .find(|line| line.contains("notes/n1.md"))
            .expect("results are shown");
        assert_eq!(shown_numbers(hits_text), 8, "shows 8 at most");
        let text = std::fs::read_to_string(&qa).expect("qa written");
        assert_eq!(text.lines().count(), 1);
        let back: eval::Question =
            serde_json::from_str(text.lines().next().expect("one line")).expect("valid line");
        assert_eq!(back.query, "how often do I check the balance");
        assert_eq!(back.expected_sources.len(), 2);
        assert_eq!(back.expected_sources[0].path, "notes/n1.md");
        assert_eq!(back.expected_sources[0].heading.as_deref(), Some("Topic"));
        assert!(
            prompts
                .emitted
                .iter()
                .any(|line| line.contains("1 questions (29 more to reach 30)")),
            "counts to 30: {:?}",
            prompts.emitted
        );
    }

    #[test]
    fn accept_keeps_existing_lines_byte_for_byte() {
        let mut setup = Setup::with_entries(two_entries());
        let first = format!("{}\n", qa_line("first question"));
        std::fs::create_dir_all(setup.qa().parent().expect("parent")).expect("dir");
        std::fs::write(setup.qa(), &first).expect("seed");
        let mut prompts = FakePrompts::new(&[Some("second question"), None], &[Some("1")]);
        let (result, qa) = setup.run(true, &mut prompts);
        assert_eq!(result.expect("run"), 1);
        let text = std::fs::read_to_string(&qa).expect("qa written");
        assert!(text.starts_with(&first), "existing lines untouched: {text}");
        assert_eq!(text.lines().count(), 2);
    }

    #[test]
    fn duplicate_is_refused_and_nothing_is_appended() {
        let mut setup = Setup::with_entries(two_entries());
        let seed = format!("{}\n", qa_line("how often do I check"));
        std::fs::create_dir_all(setup.qa().parent().expect("parent")).expect("dir");
        std::fs::write(setup.qa(), &seed).expect("seed");
        let mut prompts = FakePrompts::new(&[Some("  how often do I check  "), None], &[]);
        let (result, qa) = setup.run(true, &mut prompts);
        assert_eq!(result.expect("run"), 0);
        assert!(
            prompts
                .emitted
                .iter()
                .any(|line| line.contains("already asked")),
            "refuses the repeat: {:?}",
            prompts.emitted
        );
        assert!(prompts.rendered.is_empty(), "never searches a repeat");
        assert_eq!(std::fs::read_to_string(&qa).expect("qa"), seed);
    }

    #[test]
    fn none_appends_unanswered_question_while_skip_and_empty_do_not() {
        let mut setup = Setup::with_entries(two_entries());
        let mut prompts = FakePrompts::new(
            &[Some("first"), Some("second"), Some(""), None],
            &[Some("none"), Some("skip")],
        );
        let (result, qa) = setup.run(true, &mut prompts);
        assert_eq!(result.expect("run"), 1);
        let lines = std::fs::read_to_string(&qa).expect("none is kept as an unanswered question");
        let question: eval::Question = serde_json::from_str(lines.trim()).expect("valid line");
        assert_eq!(question.query, "first");
        assert!(question.expected_sources.is_empty());
        assert_eq!(lines.lines().count(), 1, "skip does not append");
        assert!(
            prompts.emitted.iter().any(|line| line.contains("Skipped"))
                || prompts.emitted.len() >= 2,
            "says what happened: {:?}",
            prompts.emitted
        );
    }

    #[test]
    fn twenty_ninth_missing_one_reaches_thirty() {
        let mut setup = Setup::with_entries(two_entries());
        let seed: String = (1..=29)
            .map(|number| format!("{}\n", qa_line(&format!("seed question {number}"))))
            .collect();
        std::fs::create_dir_all(setup.qa().parent().expect("parent")).expect("dir");
        std::fs::write(setup.qa(), &seed).expect("seed");
        let mut prompts = FakePrompts::new(&[Some("the thirtieth"), None], &[Some("1")]);
        let (result, _) = setup.run(true, &mut prompts);
        assert_eq!(result.expect("run"), 1);
        assert!(
            prompts
                .emitted
                .iter()
                .any(|line| line.contains("30 questions; 30 reached")),
            "names the target: {:?}",
            prompts.emitted
        );
    }

    #[test]
    fn without_terminal_shows_the_format_and_adds_nothing() {
        let mut setup = Setup::with_entries(two_entries());
        let mut prompts = FakePrompts::new(&[Some("a question")], &[Some("1")]);
        let (result, qa) = setup.run(false, &mut prompts);
        assert_eq!(result.expect("run"), 0);
        assert!(
            prompts.emitted.iter().any(|line| line.contains(QA_EXAMPLE)),
            "shows the line format: {:?}",
            prompts.emitted
        );
        assert!(
            prompts.rendered.is_empty(),
            "asks nothing without a terminal"
        );
        assert!(!qa.exists(), "writes nothing without a terminal");
    }

    #[test]
    fn unindexed_collection_says_to_sync() {
        let mut setup = Setup::with_entries(Vec::new());
        let mut prompts = FakePrompts::new(&[Some("a question")], &[]);
        let (result, qa) = setup.run(true, &mut prompts);
        assert_eq!(result.expect("run"), 0);
        assert!(
            prompts
                .emitted
                .iter()
                .any(|line| line.contains("basamento sync")),
            "says to sync: {:?}",
            prompts.emitted
        );
        assert!(!qa.exists(), "writes nothing unindexed");
    }

    #[test]
    fn a_file_path_becomes_a_path_only_source() {
        let mut setup = Setup::with_entries(two_entries());
        let mut prompts = FakePrompts::new(
            &[Some("where is the answer"), None],
            &[Some("notes/named.md")],
        );
        let (result, qa) = setup.run(true, &mut prompts);
        assert_eq!(result.expect("run"), 1);
        let text = std::fs::read_to_string(&qa).expect("qa written");
        let back: eval::Question =
            serde_json::from_str(text.lines().next().expect("one line")).expect("valid line");
        assert_eq!(back.expected_sources.len(), 1);
        assert_eq!(back.expected_sources[0].path, "notes/named.md");
        assert_eq!(back.expected_sources[0].heading, None);
        assert_eq!(back.expected_sources[0].page, None);
    }

    #[test]
    fn an_out_of_range_number_asks_again() {
        let mut setup = Setup::with_entries(two_entries());
        let mut prompts = FakePrompts::new(
            &[Some("where is the answer"), None],
            &[Some("9"), Some("2")],
        );
        let (result, _) = setup.run(true, &mut prompts);
        assert_eq!(result.expect("run"), 1);
        assert!(
            prompts
                .emitted
                .iter()
                .any(|line| line.contains("between 1 and 2")),
            "guides the retry: {:?}",
            prompts.emitted
        );
    }
}
