//! `eval --add-questions`: asks for questions on the terminal, with the init wizard's look.
//!
//! The loop itself lives in the library; this only asks and prints.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use basamento::output::{self, out_line};
use basamento_core::eval::QA_FILE;
use basamento_core::eval_add::EvalPrompts;
use basamento_core::{Error, Result};

use super::init_wizard::TEXT_HELP;

/// Keys that drive the pick prompt, shown under it.
pub const PICK_HELP: &str =
    "Type numbers like 1,3, a file path, none or skip · Enter confirms · Esc skips";

/// Asks through `inquire`, with the init wizard's help lines.
pub struct InquireEvalPrompts;

impl EvalPrompts for InquireEvalPrompts {
    fn ask_question(&mut self) -> Result<Option<String>> {
        let width = output::terminal_width();
        let prompt = output::wrap_words("Question (an empty answer ends)", width);
        let help = output::wrap_words(TEXT_HELP, width);
        match inquire::Text::new(&prompt)
            .with_help_message(&help)
            .prompt()
        {
            Ok(answer) => Ok(Some(answer)),
            Err(
                inquire::InquireError::OperationCanceled
                | inquire::InquireError::OperationInterrupted,
            ) => Ok(None),
            Err(other) => Err(Error::Internal(format!(
                "the setup question failed: {other}"
            ))),
        }
    }

    fn pick_sources(&mut self, rendered: &str) -> Result<Option<String>> {
        let width = output::terminal_width();
        let prompt = output::wrap_words(rendered, width);
        let help = output::wrap_words(PICK_HELP, width);
        match inquire::Text::new(&prompt)
            .with_help_message(&help)
            .prompt()
        {
            Ok(answer) => Ok(Some(answer)),
            Err(
                inquire::InquireError::OperationCanceled
                | inquire::InquireError::OperationInterrupted,
            ) => Ok(None),
            Err(other) => Err(Error::Internal(format!(
                "the setup question failed: {other}"
            ))),
        }
    }

    fn emit(&mut self, text: &str) -> Result<()> {
        out_line(output::wrap_words(text, output::terminal_width()))
    }
}

/// Whether questions can be asked here: a terminal on both sides, as for `init`.
#[must_use]
pub fn terminal_present() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// The questions file `--add-questions` appends to: `--set` when given, else the
/// collection's own `eval/qa.jsonl`. A relative `--set` is read from the current folder.
#[must_use]
pub fn qa_path_for(root: &Path, set: Option<PathBuf>, cwd: &Path) -> PathBuf {
    match set {
        Some(path) if path.is_absolute() => path,
        Some(path) => cwd.join(path),
        None => root.join(QA_FILE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashSet, VecDeque};

    use basamento_core::chunk::Passage;
    use basamento_core::contract::{
        Commit, Counts, Entry, FieldSummary, FileRecord, Found, MODEL_KEY,
    };
    use basamento_core::embed::fake::FakeEmbedder;
    use basamento_core::embed::DIMENSIONS;
    use basamento_core::filter::Filter;
    use basamento_core::migrate::Layout;
    use basamento_core::{config, eval_add};
    use clap::Parser;

    /// A store of two canned passages: every search finds both.
    struct FakeStore {
        model: Option<String>,
    }

    fn fake_entry(file: &str) -> Entry {
        Entry {
            file: file.to_owned(),
            passage: Passage {
                heading_path: "Topic".to_owned(),
                start_line: 1,
                end_line: 2,
                page_start: None,
                page_end: None,
                text: format!("{file} first line\n{file} second line"),
                sections: Vec::new(),
            },
            context: String::new(),
        }
    }

    impl basamento_core::contract::Store for FakeStore {
        fn location(&self) -> String {
            "fake".to_owned()
        }
        fn apply(&mut self, _commit: &Commit) -> basamento_core::Result<()> {
            Ok(())
        }
        fn files(&self) -> basamento_core::Result<Vec<FileRecord>> {
            Ok(["notes/a.md", "notes/b.md"]
                .iter()
                .map(|path| FileRecord {
                    path: path.to_string(),
                    size: 0,
                    mtime_ns: 0,
                    sha256: String::new(),
                    skipped: None,
                    fields_ok: true,
                })
                .collect())
        }
        fn search_words(
            &self,
            _text: &str,
            _filter: &Filter,
            limit: usize,
        ) -> basamento_core::Result<Vec<i64>> {
            Ok((1..=2_i64).take(limit).collect())
        }
        fn search_vector(
            &self,
            _vector: &[f32],
            _filter: &Filter,
            limit: usize,
        ) -> basamento_core::Result<Vec<i64>> {
            Ok((1..=2_i64).take(limit).collect())
        }
        fn all_ids(&self, _filter: &Filter) -> basamento_core::Result<Vec<i64>> {
            Ok(vec![1, 2])
        }
        fn vectors_of(&self, ids: &[i64]) -> basamento_core::Result<Vec<(i64, Vec<f32>)>> {
            Ok(ids.iter().map(|id| (*id, vec![1.0; DIMENSIONS])).collect())
        }
        fn passages(&self, ids: &[i64]) -> basamento_core::Result<Vec<Found>> {
            Ok(ids
                .iter()
                .map(|id| Found {
                    id: *id,
                    entry: fake_entry(if *id == 1 { "notes/a.md" } else { "notes/b.md" }),
                })
                .collect())
        }
        fn parents(&self, _ids: &[i64]) -> basamento_core::Result<Vec<Found>> {
            Ok(Vec::new())
        }
        fn parent_ids(&self, ids: &[i64]) -> basamento_core::Result<Vec<Option<i64>>> {
            Ok(ids.iter().map(|_| None).collect())
        }
        fn cached_hashes(&self, _model: &str) -> basamento_core::Result<HashSet<String>> {
            Ok(HashSet::new())
        }
        fn store_vectors(
            &mut self,
            _model: &str,
            _items: &[(&str, &[f32])],
        ) -> basamento_core::Result<()> {
            Ok(())
        }
        fn meta_get(&self, key: &str) -> basamento_core::Result<Option<String>> {
            Ok(if key == MODEL_KEY {
                self.model.clone()
            } else {
                None
            })
        }
        fn meta_set(&mut self, _key: &str, _value: &str) -> basamento_core::Result<()> {
            Ok(())
        }
        fn counts(&self) -> basamento_core::Result<Counts> {
            Ok(Counts {
                files: 2,
                passages: 2,
            })
        }
        fn layout(&self) -> basamento_core::Result<Layout> {
            Ok(Layout::Current)
        }
        fn empty_files(&self) -> basamento_core::Result<Vec<String>> {
            Ok(Vec::new())
        }
        fn fields_summary(&self) -> basamento_core::Result<Vec<FieldSummary>> {
            Ok(Vec::new())
        }
        fn field_exists(&self, _name: &str) -> basamento_core::Result<bool> {
            Ok(false)
        }
        fn unreadable_count(&self) -> basamento_core::Result<usize> {
            Ok(0)
        }
    }

    /// Scripted answers: `None` is a cancelled prompt.
    struct Scripted {
        questions: VecDeque<Option<String>>,
        picks: VecDeque<Option<String>>,
    }

    impl EvalPrompts for Scripted {
        fn ask_question(&mut self) -> basamento_core::Result<Option<String>> {
            Ok(self.questions.pop_front().flatten())
        }
        fn pick_sources(&mut self, _rendered: &str) -> basamento_core::Result<Option<String>> {
            Ok(self.picks.pop_front().flatten())
        }
        fn emit(&mut self, _text: &str) -> basamento_core::Result<()> {
            Ok(())
        }
    }

    fn eval_flag(args: &[&str]) -> std::result::Result<crate::Command, clap::Error> {
        let mut full = vec!["basamento", "eval"];
        full.extend(args);
        crate::Cli::try_parse_from(full).map(|cli| cli.command)
    }

    #[test]
    fn add_questions_stands_alone() {
        let crate::Command::Eval { add_questions, .. } =
            eval_flag(&["--add-questions"]).expect("parses")
        else {
            panic!("eval parses to eval");
        };
        assert!(add_questions, "--add-questions is set");
    }

    #[test]
    fn add_questions_conflicts_with_report_flags() {
        for args in [
            vec!["--add-questions", "--matrix"],
            vec!["--add-questions", "--failures"],
            vec!["--add-questions", "--min-recall", "0.5"],
            vec!["--add-questions", "--compare", "local", "prod"],
        ] {
            assert!(eval_flag(&args).is_err(), "{args:?} conflicts");
        }
    }

    #[test]
    fn qa_path_defaults_to_the_collection_file() {
        let root = Path::new("/collections/notes");
        let cwd = Path::new("/elsewhere");
        assert_eq!(
            qa_path_for(root, None, cwd),
            Path::new("/collections/notes/eval/qa.jsonl")
        );
        assert_eq!(
            qa_path_for(root, Some(PathBuf::from("mine.jsonl")), cwd),
            Path::new("/elsewhere/mine.jsonl")
        );
        assert_eq!(
            qa_path_for(root, Some(PathBuf::from("/abs/q.jsonl")), cwd),
            Path::new("/abs/q.jsonl")
        );
    }

    #[test]
    fn add_questions_appends_without_rewriting_existing_lines() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let qa = dir.path().join("qa.jsonl");
        let seed =
            "{\"query\": \"seed question\", \"expected_sources\": [{\"path\": \"notes/a.md\"}]}\n";
        std::fs::write(&qa, seed).expect("seed");
        let config = config::Config::default();
        let model = basamento_core::embed::identity(&config.embed).ok();
        let store = FakeStore { model };
        let mut embedder = FakeEmbedder::new();
        let mut prompts = Scripted {
            questions: [Some("new question".to_owned()), None].into(),
            picks: [Some("1".to_owned())].into(),
        };
        let ctx = eval_add::AddCtx {
            root: dir.path(),
            qa_path: &qa,
            store: &store,
            config: &config,
            embedder: &mut embedder,
            terminal: true,
        };
        assert_eq!(eval_add::run_add(ctx, &mut prompts).expect("run"), 1);
        let text = std::fs::read_to_string(&qa).expect("qa written");
        assert!(text.starts_with(seed), "existing lines kept: {text}");
        assert_eq!(text.lines().count(), 2, "one line appended: {text}");
    }
}
