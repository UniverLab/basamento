use super::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs;

use basamento_core::embed::remote::OllamaModel;
use basamento_core::recipe::{
    file_type_options, goal_options, language_options, mode_options, model_options, runtime_options,
};
use tempfile::TempDir;

struct FakeTags;

impl OllamaTags for FakeTags {
    fn list(&self, _url: &str) -> Result<Vec<OllamaModel>> {
        Ok(vec![OllamaModel {
            name: "nomic-embed-text".to_owned(),
            size: 274_000_000,
        }])
    }
}

/// Answers from a script: `None` cancels that prompt.
struct ScriptedPrompts {
    selects: VecDeque<Option<usize>>,
    confirms: VecDeque<Option<bool>>,
    texts: VecDeque<Option<String>>,
    asked: Vec<String>,
}

impl WizardPrompts for ScriptedPrompts {
    fn select(&mut self, question: Question, options: &[OptionItem]) -> Result<Option<usize>> {
        self.asked.push(question.label().to_owned());
        let picked = self.selects.pop_front().expect("scripted select");
        if let Some(index) = picked {
            assert!(index < options.len(), "scripted pick out of range");
        }
        Ok(picked)
    }

    fn confirm(&mut self, _prompt: &str) -> Result<Option<bool>> {
        Ok(self.confirms.pop_front().expect("scripted confirm"))
    }

    fn text(&mut self, _prompt: &str) -> Result<Option<String>> {
        Ok(self.texts.pop_front().expect("scripted text"))
    }
}

/// Records the wizard's effects and writes a real `basamento.toml`, without models.
struct FakeEffects {
    emitted: RefCell<Vec<String>>,
    syncs: Cell<usize>,
    questions: RefCell<Vec<String>>,
    has_files: Option<bool>,
}

impl WizardEffects for FakeEffects {
    fn emit(&self, text: &str) -> Result<()> {
        self.emitted.borrow_mut().push(text.to_owned());
        Ok(())
    }

    fn write_new(
        &self,
        root: &Path,
        name: Option<&str>,
        answers: &Answers,
    ) -> Result<WizardWritten> {
        fs::create_dir_all(root).map_err(|source| Error::Io {
            path: root.to_path_buf(),
            source,
        })?;
        let config = recipe::write_answers(root, answers)?;
        let index = root.join(".basamento");
        fs::create_dir_all(&index).map_err(|source| Error::Io {
            path: index.clone(),
            source,
        })?;
        fs::write(index.join(".gitignore"), "*\n").map_err(|source| Error::Io {
            path: index.join(".gitignore"),
            source,
        })?;
        let described = basamento_core::model_info::describe(root, &config, root);
        let models = basamento_core::model_info::render_short(&described.model, &described.rerank);
        Ok(WizardWritten {
            root: root.to_path_buf(),
            name: name.unwrap_or("test").to_owned(),
            newly: true,
            models,
            answers: answers.clone(),
        })
    }

    fn sync_now(&self, _written: &WizardWritten) -> Result<()> {
        self.syncs.set(self.syncs.get() + 1);
        Ok(())
    }

    fn ask_once(&self, _written: &WizardWritten, question: &str) -> Result<()> {
        self.questions.borrow_mut().push(question.to_owned());
        Ok(())
    }

    fn has_indexable_files(&self, written: &WizardWritten) -> bool {
        self.has_files
            .unwrap_or_else(|| folder_has_indexable_files(&written.root))
    }
}

fn fake_effects() -> FakeEffects {
    FakeEffects {
        emitted: RefCell::new(Vec::new()),
        syncs: Cell::new(0),
        questions: RefCell::new(Vec::new()),
        has_files: Some(true),
    }
}

fn fake_effects_scanning() -> FakeEffects {
    FakeEffects {
        has_files: None,
        ..fake_effects()
    }
}

/// The recommended index of each wizard question in order, for the on-device recipe.
fn recommended_picks() -> Vec<usize> {
    let tags = FakeTags;
    [
        file_type_options(),
        language_options(),
        goal_options(),
        runtime_options(),
        model_options(Runtime::Onnx, Goal::Speed, None, &tags).expect("models"),
        mode_options(Language::Same),
    ]
    .iter()
    .map(|options| {
        options
            .iter()
            .position(|option| option.recommended)
            .expect("recommended")
    })
    .collect()
}

fn scripted(
    selects: Vec<Option<usize>>,
    confirms: Vec<Option<bool>>,
    texts: Vec<Option<String>>,
) -> ScriptedPrompts {
    ScriptedPrompts {
        selects: selects.into(),
        confirms: confirms.into(),
        texts: texts.into(),
        asked: Vec::new(),
    }
}

fn run_test_wizard(
    dir: &TempDir,
    prompts: &mut ScriptedPrompts,
    effects: &FakeEffects,
) -> Result<WizardOutcome> {
    run_wizard(dir.path(), None, prompts, &FakeTags, dir.path(), effects)
}

#[test]
fn each_question_recommended_default() {
    let dir = TempDir::new().expect("temp dir");
    let picks: Vec<Option<usize>> = recommended_picks().into_iter().map(Some).collect();
    let mut prompts = scripted(picks, vec![Some(true), Some(false), Some(false)], vec![]);
    let effects = fake_effects();
    let outcome = run_test_wizard(&dir, &mut prompts, &effects).expect("wizard");
    let WizardOutcome::Written(written) = outcome else {
        panic!("wizard wrote nothing");
    };
    assert_eq!(written.answers, Answers::recommended());
    assert_eq!(
        prompts.asked,
        WIZARD_QUESTIONS
            .iter()
            .map(|question| question.label().to_owned())
            .collect::<Vec<_>>()
    );
    assert_eq!(prompts.asked.len(), 6);
    assert!(!prompts.asked.contains(&Question::Rerank.label().to_owned()));
    let emitted = effects.emitted.borrow().join("\n");
    assert!(
        !emitted.contains("> step"),
        "step counter belongs in prompt: {emitted}"
    );
}

#[test]
fn quality_goal_enables_second_pass_and_summary_reports_it() {
    let dir = TempDir::new().expect("temp dir");
    let mut picks = recommended_picks();
    picks[2] = 1; // Quality
    let picks: Vec<Option<usize>> = picks.into_iter().map(Some).collect();
    let mut prompts = scripted(picks, vec![Some(true), Some(false), Some(false)], vec![]);
    let effects = fake_effects();
    let outcome = run_test_wizard(&dir, &mut prompts, &effects).expect("wizard");
    let WizardOutcome::Written(written) = outcome else {
        panic!("wizard wrote nothing");
    };
    assert_eq!(written.answers.goal, Goal::Quality);
    assert_eq!(written.answers.rerank, rerank::MODEL_NAME);
    let emitted = effects.emitted.borrow().join("\n");
    assert!(emitted.contains("with the second pass"), "{emitted}");
    assert_eq!(emitted.matches(recipe::EVAL_HINT).count(), 1, "{emitted}");
}

#[test]
fn one_download_shows_the_same_size_figure_in_options_and_summary() {
    use basamento_core::embed::MODEL_ID;
    use basamento_core::status::size_text;
    let home = TempDir::new().expect("home");
    let options =
        model_options(Runtime::Onnx, Goal::Speed, None, &FakeTags).expect("model options");
    let small = options
        .iter()
        .find(|option| option.id == MODEL_ID)
        .expect("default model option");
    let bytes = small
        .cost
        .download_bytes
        .expect("the default model downloads");
    assert_eq!(bytes, 470_268_510 + 17_082_730);
    assert_eq!(size_text(bytes), "464.7 MB");
    let shown = display_option_with(small, false);
    assert_eq!(shown.matches("464.7 MB").count(), 1, "{shown}");
    let summary = recipe::describe_answers(&Answers::recommended(), home.path());
    let downloads = summary
        .lines()
        .find(|line| line.starts_with("Downloads"))
        .expect("downloads line");
    assert!(
        downloads.contains("464.7 MB") && !downloads.contains("470 MB"),
        "{downloads}"
    );
}

#[test]
fn summary_privacy_lines() {
    let home = TempDir::new().expect("home");
    let local = recipe::describe_answers(&Answers::recommended(), home.path());
    assert!(local.contains("Reads"), "{local}");
    assert!(local.contains("Embedding model"), "{local}");
    assert!(local.contains("Downloads"), "{local}");
    assert!(local.contains("Search"), "{local}");
    assert!(local.contains("stays on this machine"), "{local}");

    let cloud = Answers {
        runtime: Runtime::OpenAi,
        model: "text-embedding-3-small".to_owned(),
        api_key_env: Some("OPENAI_API_KEY".to_owned()),
        ..Answers::recommended()
    };
    let summary = recipe::describe_answers(&cloud, home.path());
    assert!(summary.contains("leaves this machine"), "{summary}");
    assert!(summary.contains("OpenAI"), "{summary}");

    let remote = Answers {
        runtime: Runtime::Ollama,
        model: "nomic-embed-text".to_owned(),
        base_url: Some("http://example.com:11434".to_owned()),
        ..Answers::recommended()
    };
    let summary = recipe::describe_answers(&remote, home.path());
    assert!(summary.contains("leaves this machine"), "{summary}");
    assert!(summary.contains("http://example.com:11434"), "{summary}");
}

#[test]
fn wizard_points_to_eval_matrix_once_and_does_not_repeat_try_meaning_hint() {
    let dir = TempDir::new().expect("temp dir");
    let picks: Vec<Option<usize>> = recommended_picks().into_iter().map(Some).collect();
    let mut prompts = scripted(picks, vec![Some(true), Some(false), Some(false)], vec![]);
    let effects = fake_effects();
    run_test_wizard(&dir, &mut prompts, &effects).expect("wizard");
    let emitted = effects.emitted.borrow().join("\n");
    assert_eq!(emitted.matches(recipe::EVAL_HINT).count(), 1, "{emitted}");
    assert!(!emitted.contains(recipe::TRY_MEANING_HINT), "{emitted}");

    let dir = TempDir::new().expect("temp dir");
    let mut different_picks = recommended_picks();
    different_picks[1] = 1;
    let picks: Vec<Option<usize>> = different_picks.into_iter().map(Some).collect();
    let mut prompts = scripted(picks, vec![Some(true), Some(false), Some(false)], vec![]);
    let effects = fake_effects();
    let outcome = run_test_wizard(&dir, &mut prompts, &effects).expect("wizard");
    let WizardOutcome::Written(written) = outcome else {
        panic!("wizard wrote nothing");
    };
    assert_eq!(written.answers.language, Language::Different);
    let emitted = effects.emitted.borrow().join("\n");
    assert_eq!(emitted.matches(recipe::EVAL_HINT).count(), 1, "{emitted}");
    assert!(
        !emitted.contains(recipe::TRY_MEANING_HINT),
        "hint stays in hybrid option only: {emitted}"
    );
    let hybrid = mode_options(Language::Different)
        .into_iter()
        .find(|o| o.id == "hybrid")
        .expect("hybrid");
    assert!(hybrid.label.contains(recipe::TRY_MEANING_HINT));
}

#[test]
fn options_place_tags_after_name_before_description() {
    let speed = OptionItem {
        id: "speed".to_owned(),
        label: "Speed: faster sync and queries".to_owned(),
        recommended: true,
        cost: Cost::unmeasured(None),
        warning: None,
        env_var: None,
    };
    assert_eq!(
        display_option_with(&speed, true),
        "Speed (recommended) (current): faster sync and queries"
    );
    let md = OptionItem {
        id: "markdown".to_owned(),
        label: "Markdown (.md)".to_owned(),
        recommended: false,
        cost: Cost::unmeasured(None),
        warning: None,
        env_var: None,
    };
    assert_eq!(display_option_with(&md, true), "Markdown (current) (.md)");
    let dash = OptionItem {
        id: "dash".to_owned(),
        label: "Option — details".to_owned(),
        recommended: true,
        cost: Cost::unmeasured(None),
        warning: None,
        env_var: None,
    };
    assert_eq!(
        display_option_with(&dash, false),
        "Option (recommended) — details"
    );
}

#[test]
fn summary_names_measured_machine_once_when_second_pass_is_on() {
    use basamento_core::recipe::{MEASURED_MACHINE, RERANK_TIME};
    let home = TempDir::new().expect("home");
    let quality = goal_options()
        .into_iter()
        .find(|option| option.id == "quality")
        .expect("quality");
    let shown = display_option_with(&quality, false);
    assert!(shown.contains("adds seconds to every question"), "{shown}");
    assert!(!shown.contains(MEASURED_MACHINE), "{shown}");

    let answers = Answers {
        goal: Goal::Quality,
        rerank: rerank::MODEL_NAME.to_owned(),
        ..Answers::recommended()
    };
    let summary = recipe::describe_answers(&answers, home.path());
    assert!(summary.contains(RERANK_TIME), "{summary}");
    assert_eq!(summary.matches(MEASURED_MACHINE).count(), 1, "{summary}");
}

#[test]
fn initial_cursor_respects_prefer_recommended() {
    let options = vec![
        OptionItem {
            id: "a".to_owned(),
            label: "A".to_owned(),
            recommended: false,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
        OptionItem {
            id: "b".to_owned(),
            label: "B".to_owned(),
            recommended: true,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
        OptionItem {
            id: "c".to_owned(),
            label: "C".to_owned(),
            recommended: false,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
    ];
    assert_eq!(initial_cursor(&options, Some("c"), false), 2);
    assert_eq!(initial_cursor(&options, Some("c"), true), 1);
    assert_eq!(initial_cursor(&options, Some("missing"), false), 1);
    assert_eq!(initial_cursor(&options, None, false), 1);
    assert_eq!(initial_cursor(&options, None, true), 1);

    let none_rec = vec![options[0].clone(), options[2].clone()];
    assert_eq!(initial_cursor(&none_rec, Some("c"), true), 1);
    assert_eq!(initial_cursor(&none_rec, Some("missing"), true), 0);
}

#[test]
fn decline_prints_commands() {
    let dir = TempDir::new().expect("temp dir");
    let picks: Vec<Option<usize>> = recommended_picks().into_iter().map(Some).collect();
    let mut prompts = scripted(picks, vec![Some(true), Some(false), Some(false)], vec![]);
    let effects = fake_effects();
    let outcome = run_test_wizard(&dir, &mut prompts, &effects).expect("wizard");
    assert!(matches!(outcome, WizardOutcome::Written(_)));
    assert_eq!(effects.syncs.get(), 0);
    assert!(effects.questions.borrow().is_empty());
    let emitted = effects.emitted.borrow().join("\n");
    assert!(emitted.contains("basamento sync"), "{emitted}");
    assert!(emitted.contains("basamento query"), "{emitted}");
}

#[test]
fn declining_the_sync_ends_without_offering_a_question() {
    let dir = TempDir::new().expect("temp dir");
    let picks: Vec<Option<usize>> = recommended_picks().into_iter().map(Some).collect();
    // A yes and a question are waiting: neither may be consumed.
    let mut prompts = scripted(
        picks,
        vec![Some(true), Some(false), Some(true)],
        vec![Some("anything".to_owned())],
    );
    let effects = fake_effects();
    run_test_wizard(&dir, &mut prompts, &effects).expect("wizard");
    assert_eq!(effects.syncs.get(), 0);
    assert!(effects.questions.borrow().is_empty());
    let emitted = effects.emitted.borrow();
    let last = emitted.last().expect("last line");
    assert!(last.contains("basamento sync"), "{last}");
}

#[test]
fn wizard_cancel_writes_nothing() {
    // Cancel on the first question.
    let dir = TempDir::new().expect("temp dir");
    let mut prompts = scripted(vec![None], vec![], vec![]);
    let effects = fake_effects();
    let outcome = run_test_wizard(&dir, &mut prompts, &effects).expect("wizard");
    assert_eq!(outcome, WizardOutcome::Cancelled);
    assert_cancelled(&dir, &effects);

    // Answer everything, then decline the write.
    let dir = TempDir::new().expect("temp dir");
    let picks: Vec<Option<usize>> = recommended_picks().into_iter().map(Some).collect();
    let mut prompts = scripted(picks, vec![Some(false)], vec![]);
    let effects = fake_effects();
    let outcome = run_test_wizard(&dir, &mut prompts, &effects).expect("wizard");
    assert_eq!(outcome, WizardOutcome::Cancelled);
    assert_cancelled(&dir, &effects);
}

fn assert_cancelled(dir: &TempDir, effects: &FakeEffects) {
    assert!(!dir.path().join("basamento.toml").exists());
    assert!(!dir.path().join(".basamento").exists());
    let emitted = effects.emitted.borrow().join("\n");
    assert!(emitted.contains("folder untouched"), "{emitted}");
}

#[test]
fn wizard_prints_the_model_lines_once_across_write_sync_and_question() {
    let dir = TempDir::new().expect("temp dir");
    let picks: Vec<Option<usize>> = recommended_picks().into_iter().map(Some).collect();
    let mut prompts = scripted(
        picks,
        vec![Some(true), Some(true), Some(true)],
        vec![Some("how often to check?".to_owned())],
    );
    let effects = fake_effects();
    let outcome = run_test_wizard(&dir, &mut prompts, &effects).expect("wizard");
    let WizardOutcome::Written(written) = outcome else {
        panic!("wizard wrote nothing");
    };
    assert_eq!(effects.syncs.get(), 1);
    assert_eq!(effects.questions.borrow().len(), 1);
    let emitted = effects.emitted.borrow().join("\n");
    for line in written.models.lines() {
        assert_eq!(
            emitted.lines().filter(|seen| *seen == line).count(),
            1,
            "model line must print once, not again when the sync starts: {emitted}"
        );
    }
    assert_eq!(emitted.matches("I embed with ").count(), 1, "{emitted}");
    assert!(
        emitted.contains(basamento_core::embed::MODEL_ID),
        "{emitted}"
    );
    assert!(emitted.contains("this machine"), "{emitted}");
    assert!(emitted.contains("464.7 MB"), "{emitted}");
    assert!(emitted.contains("[embed] model"), "{emitted}");
    assert!(emitted.contains("My second pass is off"), "{emitted}");
    assert!(!emitted.contains("dimensions"), "{emitted}");
    assert!(!emitted.contains("tokens"), "{emitted}");
}

#[test]
fn wizard_full_flow_writes_toml() {
    let dir = TempDir::new().expect("temp dir");
    let picks: Vec<Option<usize>> = recommended_picks().into_iter().map(Some).collect();
    let mut prompts = scripted(
        picks,
        vec![Some(true), Some(true), Some(true)],
        vec![Some("how often to check?".to_owned())],
    );
    let effects = fake_effects();
    let outcome = run_test_wizard(&dir, &mut prompts, &effects).expect("wizard");
    let WizardOutcome::Written(written) = outcome else {
        panic!("wizard wrote nothing");
    };
    let config = fs::read_to_string(dir.path().join("basamento.toml")).expect("toml");
    assert!(config.contains("hybrid"), "{config}");
    assert!(config.contains(&written.answers.model), "{config}");
    assert!(dir.path().join(".basamento").is_dir());
    assert_eq!(effects.syncs.get(), 1);
    assert_eq!(
        effects.questions.borrow().as_slice(),
        ["how often to check?"]
    );
    let emitted = effects.emitted.borrow().join("\n");
    assert!(emitted.contains("Created basamento.toml"), "{emitted}");
}

#[test]
fn empty_folder_ends_with_no_files_line_and_skips_offers() {
    let dir = TempDir::new().expect("temp dir");
    let picks: Vec<Option<usize>> = recommended_picks().into_iter().map(Some).collect();
    // Only the write confirm may be consumed; sync/question values wait unused.
    let mut prompts = scripted(
        picks,
        vec![Some(true), Some(true), Some(true)],
        vec![Some("ignored?".to_owned())],
    );
    let effects = fake_effects_scanning();
    let outcome = run_test_wizard(&dir, &mut prompts, &effects).expect("wizard");
    assert!(matches!(outcome, WizardOutcome::Written(_)));
    assert!(dir.path().join("basamento.toml").is_file());
    assert!(dir.path().join(".basamento").is_dir());
    assert_eq!(effects.syncs.get(), 0);
    assert!(effects.questions.borrow().is_empty());
    assert_eq!(prompts.confirms.len(), 2, "sync/question not offered");
    let emitted = effects.emitted.borrow();
    let last = emitted.last().expect("last line");
    assert_eq!(last, &no_files_line(&FileType::ALL));
    assert!(last.contains("Markdown (.md)"), "{last}");
    assert!(last.contains("Plain text (.txt)"), "{last}");
    assert!(last.contains("PDF (.pdf)"), "{last}");
    assert!(last.contains("basamento sync"), "{last}");
}

#[test]
fn excluded_only_folder_ends_with_no_files_line_for_chosen_types() {
    // Only an unindexed extension (.png).
    let dir = TempDir::new().expect("temp dir");
    fs::write(dir.path().join("image.png"), [0x89, b'P', b'N', b'G']).expect("png");
    let picks: Vec<Option<usize>> = recommended_picks().into_iter().map(Some).collect();
    let mut prompts = scripted(picks, vec![Some(true)], vec![]);
    let effects = fake_effects_scanning();
    let outcome = run_test_wizard(&dir, &mut prompts, &effects).expect("wizard");
    assert!(matches!(outcome, WizardOutcome::Written(_)));
    assert_eq!(effects.syncs.get(), 0);
    assert!(effects.questions.borrow().is_empty());
    assert_eq!(
        effects.emitted.borrow().last().expect("last line"),
        &no_files_line(&FileType::ALL)
    );

    // Only .md present while PDF-only is chosen (.ragignore excludes *.md).
    let dir = TempDir::new().expect("temp dir");
    fs::write(dir.path().join("note.md"), "# Note\n").expect("md");
    let mut picks = recommended_picks();
    picks[0] = 3; // PDF only
    let picks: Vec<Option<usize>> = picks.into_iter().map(Some).collect();
    let mut prompts = scripted(picks, vec![Some(true)], vec![]);
    let effects = fake_effects_scanning();
    let outcome = run_test_wizard(&dir, &mut prompts, &effects).expect("wizard");
    assert!(matches!(outcome, WizardOutcome::Written(_)));
    assert_eq!(effects.syncs.get(), 0);
    assert!(effects.questions.borrow().is_empty());
    let emitted = effects.emitted.borrow();
    let last = emitted.last().expect("last line");
    assert_eq!(last, &no_files_line(&[FileType::Pdf]));
    assert!(!last.contains("Markdown"), "{last}");
    assert!(last.contains("PDF (.pdf)"), "{last}");
    assert!(last.contains("basamento sync"), "{last}");
}

fn assert_wrapped_between_words(label: &str, original: &str, wrapped: &str, max_width: usize) {
    let orig_words: Vec<&str> = original.split_whitespace().collect();
    let wrap_words: Vec<&str> = wrapped.split_whitespace().collect();
    assert_eq!(wrap_words, orig_words, "{label} split a word:\n{wrapped}");
    for line in wrapped.lines() {
        let len = line.chars().count();
        if len > max_width {
            let trimmed = line.trim();
            assert!(
                !trimmed.contains(' ') && (trimmed.contains('/') || trimmed.contains("://")),
                "{label} exceeded {max_width} ({len}): {line}"
            );
        }
    }
}

fn assert_wizard_options_fit(width: usize) {
    let tags = FakeTags;
    let groups = [
        file_type_options(),
        language_options(),
        goal_options(),
        runtime_options(),
        model_options(Runtime::Onnx, Goal::Speed, None, &tags).expect("onnx"),
        model_options(
            Runtime::Ollama,
            Goal::Speed,
            Some("http://example.com:11434"),
            &tags,
        )
        .expect("ollama"),
        model_options(Runtime::OpenAi, Goal::Speed, None, &tags).expect("openai"),
        mode_options(Language::Same),
        mode_options(Language::Different),
    ];
    for group in &groups {
        for option in group {
            for is_current in [false, true] {
                let shown = display_option_with(option, is_current);
                let wrapped = output::wrap_option(&shown, width);
                let orig_words: Vec<&str> = shown.split_whitespace().collect();
                let wrap_words: Vec<&str> = wrapped.split_whitespace().collect();
                assert_eq!(wrap_words, orig_words, "option({width}) split:\n{wrapped}");
                for (index, line) in wrapped.lines().enumerate() {
                    let max = if index == 0 {
                        width.saturating_sub(2)
                    } else {
                        assert!(line.starts_with("  "), "option({width}): {line}");
                        width
                    };
                    let len = line.chars().count();
                    if len > max {
                        let trimmed = line.trim();
                        assert!(
                            !trimmed.contains(' ')
                                && (trimmed.contains('/') || trimmed.contains("://")),
                            "option({width}) exceeded {max} ({len}): {line}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn wizard_text_wraps_cleanly_at_45_to_60_80_and_100() {
    let home = TempDir::new().expect("home");
    let total = WIZARD_QUESTIONS.len();
    let written = WizardWritten {
        root: PathBuf::from("/tmp/my-notes"),
        name: "my-notes".to_owned(),
        newly: true,
        models: "I embed with intfloat/multilingual-e5-small (default).\nMy second pass is off."
            .to_owned(),
        answers: Answers::recommended(),
    };
    let summaries = [
        recipe::describe_answers(&Answers::recommended(), home.path()),
        recipe::describe_answers(
            &Answers {
                goal: Goal::Quality,
                rerank: rerank::MODEL_NAME.to_owned(),
                ..Answers::recommended()
            },
            home.path(),
        ),
        recipe::describe_answers(
            &Answers {
                runtime: Runtime::Ollama,
                model: "nomic-embed-text".to_owned(),
                base_url: Some("http://example.com:11434".to_owned()),
                ..Answers::recommended()
            },
            home.path(),
        ),
        written_text(&written),
        no_files_line(&FileType::ALL),
        no_files_line(&[FileType::Pdf]),
    ];
    let confirms = [
        "Write this collection with these settings?",
        "Sync now and index the files?",
        "Ask a first question now?",
    ];
    let widths: Vec<usize> = (45..=60).chain([80, 100]).collect();
    for width in widths {
        for (i, q) in WIZARD_QUESTIONS.iter().enumerate() {
            let prompt = format!("{}/{total} {}", i + 1, q.label());
            let wrapped = output::wrap_words(&prompt, width.saturating_sub(2));
            assert_wrapped_between_words("prompt", &prompt, &wrapped, width.saturating_sub(2));
        }
        assert_wizard_options_fit(width);
        for help in [SELECT_HELP, CONFIRM_HELP, TEXT_HELP] {
            let wrapped = output::wrap_words(help, width.saturating_sub(2));
            assert_wrapped_between_words("help", help, &wrapped, width.saturating_sub(2));
        }
        for confirm in confirms {
            let wrapped = output::wrap_words(confirm, width.saturating_sub(9));
            assert_wrapped_between_words("confirm", confirm, &wrapped, width.saturating_sub(9));
        }
        let text_q = "Your question:";
        let wrapped = output::wrap_words(text_q, width.saturating_sub(3));
        assert_wrapped_between_words("text", text_q, &wrapped, width.saturating_sub(3));
        for summary in &summaries {
            let wrapped = output::wrap_words(summary, width);
            assert_wrapped_between_words("summary", summary, &wrapped, width);
        }
    }
}
