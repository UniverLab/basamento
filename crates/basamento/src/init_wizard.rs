//! The `init` wizard: asks the recipe questions on the terminal, one per screen, and writes
//! the collection only after the person confirms the summary in words.

use std::path::{Path, PathBuf};

use basamento_core::embed::remote::OllamaTags;
use basamento_core::recipe::{
    self, Answers, Cost, FileType, Goal, Language, OptionItem, Question, Runtime, QUESTIONS,
};
use basamento_core::status::size_text;
use basamento_core::{Error, Result};

/// Said when nothing is written because the person cancelled or declined.
pub const CANCELLED: &str = "Cancelled; folder untouched.";

/// Keys that drive the prompts, shown under each question.
pub const SELECT_HELP: &str = "↑↓ move · Enter chooses · Esc cancels";
/// Keys that drive a yes-or-no prompt, shown under it.
pub const CONFIRM_HELP: &str = "y for yes, n for no · Enter confirms · Esc cancels";
/// Keys that drive a free-text prompt, shown under it.
pub const TEXT_HELP: &str = "Type the answer · Enter confirms · Esc cancels";

/// What `run_wizard` wrote: the folder, its name, and whether it was just registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WizardWritten {
    /// The collection's folder.
    pub root: PathBuf,
    /// The name the collection is registered as.
    pub name: String,
    /// Whether the folder was just registered.
    pub newly: bool,
    /// The two lines saying which model the collection uses and why.
    pub models: String,
    /// The answers the collection was written with.
    pub answers: Answers,
}

/// How `run_wizard` ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WizardOutcome {
    /// The person cancelled or declined: nothing was written.
    Cancelled,
    /// The collection was written, with the post-write offers done.
    Written(Box<WizardWritten>),
}

/// Answers the wizard's questions. Each method returns `None` when the person cancels that
/// prompt with Esc or Ctrl-C.
pub trait WizardPrompts {
    /// Asks `question` with `options`; the recommended one is preselected.
    fn select(&mut self, question: Question, options: &[OptionItem]) -> Result<Option<usize>>;
    /// Asks `question` with `options`, preselecting the option whose id is `current` when
    /// present and labelling it `current`.
    fn select_with_default(
        &mut self,
        question: Question,
        options: &[OptionItem],
        _current: Option<&str>,
    ) -> Result<Option<usize>> {
        self.select(question, options)
    }
    /// Asks a yes-or-no `prompt`.
    fn confirm(&mut self, prompt: &str) -> Result<Option<bool>>;
    /// Asks a yes-or-no `prompt` with `default` preselected.
    fn confirm_default(&mut self, prompt: &str, _default: bool) -> Result<Option<bool>> {
        self.confirm(prompt)
    }
    /// Asks for a line of text.
    fn text(&mut self, prompt: &str) -> Result<Option<String>>;
}

/// The wizard's side effects, so tests answer without touching models or the network.
pub trait WizardEffects {
    /// Shows `text` on the terminal.
    fn emit(&self, text: &str) -> Result<()>;
    /// Writes `answers` into a new collection at `root` and registers it.
    fn write_new(
        &self,
        root: &Path,
        name: Option<&str>,
        answers: &Answers,
    ) -> Result<WizardWritten>;
    /// Indexes the written collection now.
    fn sync_now(&self, written: &WizardWritten) -> Result<()>;
    /// Asks `question` on the written collection and shows the passages.
    fn ask_once(&self, written: &WizardWritten, question: &str) -> Result<()>;
}

/// Asks through `inquire`: the recommended option preselected, each with its cost.
pub struct InquirePrompts;

impl WizardPrompts for InquirePrompts {
    fn select(&mut self, question: Question, options: &[OptionItem]) -> Result<Option<usize>> {
        select_inquire(question, options, None)
    }

    fn select_with_default(
        &mut self,
        question: Question,
        options: &[OptionItem],
        current: Option<&str>,
    ) -> Result<Option<usize>> {
        select_inquire(question, options, current)
    }

    fn confirm(&mut self, prompt: &str) -> Result<Option<bool>> {
        confirm_inquire(prompt, true)
    }

    fn confirm_default(&mut self, prompt: &str, default: bool) -> Result<Option<bool>> {
        confirm_inquire(prompt, default)
    }

    fn text(&mut self, prompt: &str) -> Result<Option<String>> {
        match inquire::Text::new(prompt)
            .with_help_message(TEXT_HELP)
            .prompt()
        {
            Ok(answer) => Ok(Some(answer)),
            Err(
                inquire::InquireError::OperationCanceled
                | inquire::InquireError::OperationInterrupted,
            ) => Ok(None),
            Err(other) => Err(wizard_error(other)),
        }
    }
}

fn select_inquire(
    question: Question,
    options: &[OptionItem],
    current: Option<&str>,
) -> Result<Option<usize>> {
    let display: Vec<String> = options
        .iter()
        .map(|option| display_option_with(option, current.is_some_and(|id| option.id == id)))
        .collect();
    let start = current
        .and_then(|id| options.iter().position(|option| option.id == id))
        .or_else(|| options.iter().position(|option| option.recommended))
        .unwrap_or_default();
    match inquire::Select::new(question.label(), display)
        .with_starting_cursor(start)
        .with_help_message(SELECT_HELP)
        .without_filtering()
        .raw_prompt()
    {
        Ok(choice) => Ok(Some(choice.index)),
        Err(
            inquire::InquireError::OperationCanceled | inquire::InquireError::OperationInterrupted,
        ) => Ok(None),
        Err(other) => Err(wizard_error(other)),
    }
}

fn confirm_inquire(prompt: &str, default: bool) -> Result<Option<bool>> {
    match inquire::Confirm::new(prompt)
        .with_default(default)
        .with_help_message(CONFIRM_HELP)
        .prompt()
    {
        Ok(answer) => Ok(Some(answer)),
        Err(
            inquire::InquireError::OperationCanceled | inquire::InquireError::OperationInterrupted,
        ) => Ok(None),
        Err(other) => Err(wizard_error(other)),
    }
}

/// An `inquire` failure that is not a cancel, as a library error.
fn wizard_error(failure: inquire::InquireError) -> Error {
    Error::Internal(format!("the setup question failed: {failure}"))
}

/// The cost of an option in words: its download, and the measured memory and time when known.
fn cost_text(cost: &Cost) -> String {
    let mut text = match cost.download_bytes {
        Some(bytes) => size_text(bytes),
        None => "no download".to_owned(),
    };
    if cost.machine.is_some() {
        text.push_str(&format!("; {} · {}", cost.memory, cost.time));
    }
    text
}

/// Formats one option, adding `(current)` when it matches the existing collection's value.
pub fn display_option_with(option: &OptionItem, is_current: bool) -> String {
    let mut text = option.label.clone();
    if option.recommended {
        text.push_str(" (recommended)");
    }
    if is_current {
        text.push_str(" (current)");
    }
    text.push_str(" — ");
    text.push_str(&cost_text(&option.cost));
    if let Some(warning) = &option.warning {
        text.push_str(". ");
        text.push_str(warning);
    }
    if let Some(env) = option.env_var {
        text.push_str(&format!(" Uses ${env}."));
    }
    text
}

/// Adds a `keep what is there` option when `current_id` is not already among `options`.
pub fn with_current_option(options: &mut Vec<OptionItem>, current_id: &str, label: &str) {
    if !options.iter().any(|option| option.id == current_id) {
        options.push(OptionItem {
            id: current_id.to_owned(),
            label: format!("keep what is there ({label})"),
            recommended: false,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        });
    }
}

/// The id of the picked option; a pick outside the list is a bug in the prompter.
fn picked_id(options: &[OptionItem], picked: usize) -> Result<String> {
    options
        .get(picked)
        .map(|option| option.id.clone())
        .ok_or_else(|| {
            Error::Internal("the setup answer was outside the offered options".to_owned())
        })
}

/// The file types kept for the option `id`.
fn file_types_of(id: &str) -> Vec<FileType> {
    match id {
        "markdown" => vec![FileType::Markdown],
        "text" => vec![FileType::Text],
        "pdf" => vec![FileType::Pdf],
        _ => FileType::ALL.to_vec(),
    }
}

fn runtime_id(runtime: Runtime) -> &'static str {
    match runtime {
        Runtime::Onnx => "onnx",
        Runtime::Ollama => "ollama",
        Runtime::OpenAi => "openai",
    }
}

fn ask_select(
    prompts: &mut dyn WizardPrompts,
    question: Question,
    options: &[OptionItem],
    current_id: Option<&str>,
) -> Result<Option<String>> {
    let picked = match current_id {
        Some(id) => prompts.select_with_default(question, options, Some(id))?,
        None => prompts.select(question, options)?,
    };
    let Some(index) = picked else {
        return Ok(None);
    };
    picked_id(options, index).map(Some)
}

/// Existing collection context passed through the wizard screens.
struct Current<'a> {
    answers: &'a Answers,
    provider: Option<&'a str>,
    runtime_kept: bool,
}

/// Outcome of asking the wizard questions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskOutcome {
    /// The person cancelled a prompt.
    Cancelled,
    /// All questions were answered. `runtime_kept` is `true` when an unrecognized
    /// provider was left untouched via `keep what is there`.
    Completed { runtime_kept: bool },
}

fn ask_file_types(
    prompts: &mut dyn WizardPrompts,
    answers: &mut Answers,
    current: Option<&Current<'_>>,
) -> Result<Option<()>> {
    let mut options = recipe::file_type_options();
    let current_id = current.map(|cur| {
        if let Some(id) = recipe::current::file_types_option_id(&cur.answers.file_types) {
            id
        } else {
            let label = recipe::current::file_types_label(&cur.answers.file_types);
            with_current_option(&mut options, "keep", &label);
            "keep"
        }
    });
    let Some(id) = ask_select(prompts, Question::FileTypes, &options, current_id)? else {
        return Ok(None);
    };
    if id != "keep" {
        answers.file_types = file_types_of(&id);
    }
    Ok(Some(()))
}

fn ask_runtime(
    prompts: &mut dyn WizardPrompts,
    answers: &mut Answers,
    current: Option<&mut Current<'_>>,
) -> Result<Option<()>> {
    let mut options = recipe::runtime_options();
    let (current_id, known_current) = match current.as_deref() {
        None => (None, true),
        Some(cur) => match cur.provider.map(recipe::current::runtime_option_id) {
            Some(Some(id)) => (Some(id), true),
            Some(None) => {
                let raw = cur.provider.unwrap_or_default();
                with_current_option(&mut options, "keep", raw);
                (Some("keep"), false)
            }
            None => (Some(runtime_id(cur.answers.runtime)), true),
        },
    };
    let Some(id) = ask_select(prompts, Question::Runtime, &options, current_id)? else {
        return Ok(None);
    };
    if id == "keep" {
        if let Some(cur) = current {
            cur.runtime_kept = true;
        }
        return Ok(Some(()));
    }
    let chosen = match id.as_str() {
        "ollama" => Runtime::Ollama,
        "openai" => Runtime::OpenAi,
        _ => Runtime::Onnx,
    };
    answers.runtime = chosen;
    if let Some(cur) = current {
        let same = known_current && chosen == cur.answers.runtime;
        answers.base_url = same.then(|| cur.answers.base_url.clone()).flatten();
        answers.api_key_env = same.then(|| cur.answers.api_key_env.clone()).flatten();
    }
    Ok(Some(()))
}

fn ask_model(
    prompts: &mut dyn WizardPrompts,
    tags: &dyn OllamaTags,
    answers: &mut Answers,
    current: Option<&Current<'_>>,
) -> Result<Option<()>> {
    if let Some(cur) = current.filter(|cur| cur.runtime_kept) {
        let mut options = Vec::new();
        with_current_option(&mut options, "keep", &cur.answers.model);
        return ask_select(prompts, Question::Model, &options, Some("keep"))
            .map(|picked| picked.map(|_| ()));
    }
    let same_runtime = current.is_some_and(|cur| {
        cur.provider
            .is_none_or(|p| recipe::current::runtime_option_id(p).is_some())
            && cur.answers.runtime == answers.runtime
    });
    let base_url = same_runtime
        .then_some(answers.base_url.as_deref())
        .flatten();
    let mut options = recipe::model_options(answers.runtime, answers.goal, base_url, tags)?;
    let current_id = same_runtime.then_some(current).flatten().map(|cur| {
        with_current_option(&mut options, &cur.answers.model, &cur.answers.model);
        cur.answers.model.as_str()
    });
    let Some(id) = ask_select(prompts, Question::Model, &options, current_id)? else {
        return Ok(None);
    };
    answers.model = id;
    Ok(Some(()))
}

fn ask_kept_select(
    prompts: &mut dyn WizardPrompts,
    question: Question,
    mut options: Vec<OptionItem>,
    current: Option<&str>,
) -> Result<Option<String>> {
    if let Some(cur) = current {
        with_current_option(&mut options, cur, cur);
    }
    ask_select(prompts, question, &options, current)
}

/// Asks one question and records its answer. Returns `None` on cancel.
fn ask_question(
    prompts: &mut dyn WizardPrompts,
    tags: &dyn OllamaTags,
    question: Question,
    answers: &mut Answers,
    mut current: Option<&mut Current<'_>>,
) -> Result<Option<()>> {
    match question {
        Question::FileTypes => ask_file_types(prompts, answers, current.as_deref()),
        Question::Language => {
            let cur = current.as_deref().map(|c| {
                if c.answers.language == Language::Different {
                    "different"
                } else {
                    "same"
                }
            });
            let Some(id) = ask_select(prompts, question, &recipe::language_options(), cur)? else {
                return Ok(None);
            };
            answers.language = if id == "different" {
                Language::Different
            } else {
                Language::Same
            };
            Ok(Some(()))
        }
        Question::Goal => {
            let cur = current.as_deref().map(|c| {
                if c.answers.goal == Goal::Quality {
                    "quality"
                } else {
                    "speed"
                }
            });
            let Some(id) = ask_select(prompts, question, &recipe::goal_options(), cur)? else {
                return Ok(None);
            };
            answers.goal = if id == "quality" {
                Goal::Quality
            } else {
                Goal::Speed
            };
            Ok(Some(()))
        }
        Question::Runtime => ask_runtime(prompts, answers, current.as_deref_mut()),
        Question::Model => ask_model(prompts, tags, answers, current.as_deref()),
        Question::Mode => {
            let cur = current.as_deref().map(|c| c.answers.mode.as_str());
            let Some(id) = ask_kept_select(
                prompts,
                question,
                recipe::mode_options(answers.language),
                cur,
            )?
            else {
                return Ok(None);
            };
            answers.mode = id;
            Ok(Some(()))
        }
        Question::Rerank => {
            let cur = current.as_deref().map(|c| c.answers.rerank.as_str());
            let Some(id) =
                ask_kept_select(prompts, question, recipe::rerank_options(answers.goal), cur)?
            else {
                return Ok(None);
            };
            answers.rerank = id;
            Ok(Some(()))
        }
    }
}

/// Asks every question in order, one per screen, optionally preselecting `current` answers.
/// `current_provider` carries the raw `embed.provider` behind `current` so a value the
/// wizard does not offer is kept as `keep what is there`; `None` asks without a current
/// collection.
pub fn ask_questions_with(
    prompts: &mut dyn WizardPrompts,
    tags: &dyn OllamaTags,
    effects: &dyn WizardEffects,
    answers: &mut Answers,
    current: Option<&Answers>,
    current_provider: Option<&str>,
) -> Result<AskOutcome> {
    let mut state = current.map(|cur| Current {
        answers: cur,
        provider: current_provider,
        runtime_kept: false,
    });
    let total = QUESTIONS.len();
    for (step, question) in QUESTIONS.iter().enumerate() {
        effects.emit(&format!(
            "> step {}/{}: {}",
            step + 1,
            total,
            question.label()
        ))?;
        if matches!(
            question,
            Question::Model | Question::Mode | Question::Rerank
        ) {
            effects.emit(recipe::EVAL_HINT)?;
        }
        if *question == Question::Mode && answers.language == Language::Different {
            effects.emit(recipe::TRY_MEANING_HINT)?;
        }
        if ask_question(prompts, tags, *question, answers, state.as_mut())?.is_none() {
            return Ok(AskOutcome::Cancelled);
        }
    }
    Ok(AskOutcome::Completed {
        runtime_kept: state.is_some_and(|s| s.runtime_kept),
    })
}

/// Asks every question in order, one per screen. Returns `false` on cancel.
fn ask_questions(
    prompts: &mut dyn WizardPrompts,
    tags: &dyn OllamaTags,
    effects: &dyn WizardEffects,
    answers: &mut Answers,
) -> Result<bool> {
    ask_questions_with(prompts, tags, effects, answers, None, None)
        .map(|outcome| outcome != AskOutcome::Cancelled)
}

/// Shows the summary and writes on confirm. Returns `None` on cancel or decline.
fn confirm_and_write(
    root: &Path,
    name: Option<&str>,
    prompts: &mut dyn WizardPrompts,
    effects: &dyn WizardEffects,
    home: &Path,
    answers: &Answers,
) -> Result<Option<WizardWritten>> {
    effects.emit(&recipe::describe_answers(answers, home))?;
    match prompts.confirm("Write this collection with these settings?")? {
        Some(true) => Ok(Some(effects.write_new(root, name, answers)?)),
        _ => Ok(None),
    }
}

/// What writing `written` did: the created folder, its registration, and its models.
fn written_text(written: &WizardWritten) -> String {
    let registration = if written.newly {
        format!("Registered it as {}.", written.name)
    } else {
        format!("It is registered as {}.", written.name)
    };
    format!(
        "Created basamento.toml and .basamento/ in {}.\n{registration}\n{}",
        written.root.display(),
        written.models.trim_end()
    )
}

/// Offers to sync now; declining prints the command to do it later.
fn offer_sync(
    prompts: &mut dyn WizardPrompts,
    effects: &dyn WizardEffects,
    written: &WizardWritten,
) -> Result<()> {
    match prompts.confirm("Sync now and index the files?")? {
        Some(true) => effects.sync_now(written),
        _ => effects.emit(&format!(
            "Later: run `basamento sync` in {} to index the files.",
            written.root.display()
        )),
    }
}

/// Offers to ask a first question; declining prints the commands to do it later.
fn offer_question(
    prompts: &mut dyn WizardPrompts,
    effects: &dyn WizardEffects,
    written: &WizardWritten,
) -> Result<()> {
    let later = format!(
        "Later: ask with `basamento query \"...\"` in {} to see the passages.",
        written.root.display()
    );
    match prompts.confirm("Ask a first question now?")? {
        Some(true) => match prompts.text("Your question:")? {
            Some(question) if !question.trim().is_empty() => {
                effects.ask_once(written, question.trim())
            }
            _ => effects.emit(&later),
        },
        _ => effects.emit(&later),
    }
}

/// Runs the wizard in `root`: the questions in order, the summary with a confirm, and the
/// post-write offers. Nothing is written before the confirm; a cancel leaves the folder
/// untouched and says so.
pub fn run_wizard(
    root: &Path,
    name: Option<&str>,
    prompts: &mut dyn WizardPrompts,
    tags: &dyn OllamaTags,
    home: &Path,
    effects: &dyn WizardEffects,
) -> Result<WizardOutcome> {
    let mut answers = Answers::recommended();
    if !ask_questions(prompts, tags, effects, &mut answers)? {
        effects.emit(CANCELLED)?;
        return Ok(WizardOutcome::Cancelled);
    }
    let Some(written) = confirm_and_write(root, name, prompts, effects, home, &answers)? else {
        effects.emit(CANCELLED)?;
        return Ok(WizardOutcome::Cancelled);
    };
    effects.emit(&written_text(&written))?;
    offer_sync(prompts, effects, &written)?;
    offer_question(prompts, effects, &written)?;
    Ok(WizardOutcome::Written(Box::new(written)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::fs;

    use basamento_core::embed::remote::OllamaModel;
    use basamento_core::recipe::{
        file_type_options, goal_options, language_options, mode_options, model_options,
        rerank_options, runtime_options,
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
            Ok(WizardWritten {
                root: root.to_path_buf(),
                name: name.unwrap_or("test").to_owned(),
                newly: true,
                models: format!("model {}", config.embed.model),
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
    }

    fn fake_effects() -> FakeEffects {
        FakeEffects {
            emitted: RefCell::new(Vec::new()),
            syncs: Cell::new(0),
            questions: RefCell::new(Vec::new()),
        }
    }

    /// The recommended index of each question in order, for the on-device recipe.
    fn recommended_picks() -> Vec<usize> {
        let tags = FakeTags;
        [
            file_type_options(),
            language_options(),
            goal_options(),
            runtime_options(),
            model_options(Runtime::Onnx, Goal::Speed, None, &tags).expect("models"),
            mode_options(Language::Same),
            rerank_options(Goal::Speed),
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
            QUESTIONS
                .iter()
                .map(|question| question.label().to_owned())
                .collect::<Vec<_>>()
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
    fn wizard_points_to_eval_matrix_and_suggests_meaning_across_languages() {
        let dir = TempDir::new().expect("temp dir");
        let picks: Vec<Option<usize>> = recommended_picks().into_iter().map(Some).collect();
        let mut prompts = scripted(picks, vec![Some(true), Some(false), Some(false)], vec![]);
        let effects = fake_effects();
        run_test_wizard(&dir, &mut prompts, &effects).expect("wizard");
        let emitted = effects.emitted.borrow().join("\n");
        assert_eq!(emitted.matches(recipe::EVAL_HINT).count(), 4, "{emitted}");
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
        assert_eq!(emitted.matches(recipe::EVAL_HINT).count(), 4, "{emitted}");
        assert!(emitted.contains(recipe::TRY_MEANING_HINT), "{emitted}");
    }

    #[test]
    fn options_show_recommended_mark_cost_warning_and_key() {
        let marked = OptionItem {
            id: "cloud".to_owned(),
            label: "Cloud".to_owned(),
            recommended: true,
            cost: Cost {
                download_bytes: Some(1024 * 1024),
                memory: "1 GB",
                time: "2 min",
                machine: Some("lab"),
            },
            warning: Some("Text leaves this machine.".to_owned()),
            env_var: Some("API_KEY"),
        };
        let shown = display_option_with(&marked, false);
        assert!(shown.contains("(recommended)"), "{shown}");
        assert!(shown.contains("1.0 MB"), "{shown}");
        assert!(shown.contains("1 GB"), "{shown}");
        assert!(shown.contains("Text leaves this machine."), "{shown}");
        assert!(shown.contains("$API_KEY"), "{shown}");

        let plain = OptionItem {
            id: "local".to_owned(),
            label: "Local".to_owned(),
            recommended: false,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        };
        let shown = display_option_with(&plain, false);
        assert!(!shown.contains("(recommended)"), "{shown}");
        assert!(shown.contains("no download"), "{shown}");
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
}
