//! The `init` wizard: asks the recipe questions on the terminal, one per screen, and writes
//! the collection only after the person confirms the summary in words.

use std::path::{Path, PathBuf};

use basamento::output;
use basamento_core::embed::remote::OllamaTags;
use basamento_core::recipe::{
    self, Answers, Cost, FileType, Goal, Language, OptionItem, Question, Runtime, WIZARD_QUESTIONS,
};
use basamento_core::{rerank, Error, Result};

/// Said when nothing is written because the person cancelled or declined.
pub const CANCELLED: &str = "Cancelled; folder untouched.";

/// Keys that drive the prompts, shown under each question.
pub const SELECT_HELP: &str = "↑↓ move · Enter chooses · Esc cancels";
/// Keys that drive a yes-or-no prompt, shown under it.
pub const CONFIRM_HELP: &str = "y/n · Enter confirms · Esc cancels";
/// Keys that drive a free-text prompt, shown under it.
pub const TEXT_HELP: &str = "Type answer · Enter confirms · Esc cancels";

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
    /// Asks `question` with `options`, preselecting `current` (or the recommended option when
    /// `prefer_recommended` is true) while keeping the `(current)` label on `current`.
    fn select_options(
        &mut self,
        question: Question,
        options: &[OptionItem],
        current: Option<&str>,
        _prefer_recommended: bool,
    ) -> Result<Option<usize>> {
        self.select_with_default(question, options, current)
    }
    /// Asks `question` as step `step` of `total`.
    fn select_step(
        &mut self,
        step: usize,
        total: usize,
        question: Question,
        options: &[OptionItem],
        current: Option<&str>,
        prefer_recommended: bool,
    ) -> Result<Option<usize>> {
        let _ = (step, total);
        match current {
            Some(id) => self.select_options(question, options, Some(id), prefer_recommended),
            None => self.select(question, options),
        }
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
    /// Whether `written`'s folder holds at least one file the collection would index.
    fn has_indexable_files(&self, written: &WizardWritten) -> bool {
        folder_has_indexable_files(&written.root)
    }
}

/// Render config for wizard prompts: respects `NO_COLOR` and echoes answers on a new line so
/// narrow terminals never overflow the prompt row.
fn wizard_render_config() -> inquire::ui::RenderConfig<'static> {
    let mut config = if std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()) {
        inquire::ui::RenderConfig::empty()
    } else {
        inquire::ui::RenderConfig::default_colored()
    };
    config.answer_from_new_line = true;
    config
}

/// Asks through `inquire`: the recommended option preselected, each with its cost.
pub struct InquirePrompts;

impl WizardPrompts for InquirePrompts {
    fn select(&mut self, question: Question, options: &[OptionItem]) -> Result<Option<usize>> {
        select_inquire(question.label(), options, None, false)
    }

    fn select_with_default(
        &mut self,
        question: Question,
        options: &[OptionItem],
        current: Option<&str>,
    ) -> Result<Option<usize>> {
        select_inquire(question.label(), options, current, false)
    }

    fn select_options(
        &mut self,
        question: Question,
        options: &[OptionItem],
        current: Option<&str>,
        prefer_recommended: bool,
    ) -> Result<Option<usize>> {
        select_inquire(question.label(), options, current, prefer_recommended)
    }

    fn select_step(
        &mut self,
        step: usize,
        total: usize,
        question: Question,
        options: &[OptionItem],
        current: Option<&str>,
        prefer_recommended: bool,
    ) -> Result<Option<usize>> {
        let prompt = format!("{step}/{total} {}", question.label());
        select_inquire(&prompt, options, current, prefer_recommended)
    }

    fn confirm(&mut self, prompt: &str) -> Result<Option<bool>> {
        confirm_inquire(prompt, true)
    }

    fn confirm_default(&mut self, prompt: &str, default: bool) -> Result<Option<bool>> {
        confirm_inquire(prompt, default)
    }

    fn text(&mut self, prompt: &str) -> Result<Option<String>> {
        let width = output::terminal_width();
        let wrapped_prompt = output::wrap_words(prompt, width.saturating_sub(3));
        let wrapped_help = output::wrap_words(TEXT_HELP, width.saturating_sub(2));
        match inquire::Text::new(&wrapped_prompt)
            .with_render_config(wizard_render_config())
            .with_help_message(&wrapped_help)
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

/// Chooses the initial cursor index for a select prompt.
///
/// When `prefer_recommended` is true, the recommended option wins over `current`; otherwise
/// `current` wins over `recommended`.
#[must_use]
pub fn initial_cursor(
    options: &[OptionItem],
    current: Option<&str>,
    prefer_recommended: bool,
) -> usize {
    let by_current = || current.and_then(|id| options.iter().position(|option| option.id == id));
    let by_recommended = || options.iter().position(|option| option.recommended);
    let picked = if prefer_recommended {
        by_recommended().or_else(by_current)
    } else {
        by_current().or_else(by_recommended)
    };
    picked.unwrap_or_default()
}

fn select_inquire(
    prompt: &str,
    options: &[OptionItem],
    current: Option<&str>,
    prefer_recommended: bool,
) -> Result<Option<usize>> {
    let width = output::terminal_width();
    let wrapped_prompt = output::wrap_words(prompt, width.saturating_sub(2));
    let wrapped_help = output::wrap_words(SELECT_HELP, width.saturating_sub(2));
    let display: Vec<String> = options
        .iter()
        .map(|option| {
            let shown = display_option_with(option, current.is_some_and(|id| option.id == id));
            output::wrap_option(&shown, width)
        })
        .collect();
    let names: Vec<String> = options
        .iter()
        .map(|option| recipe::format::option_name(&option.label).to_owned())
        .collect();
    let start = initial_cursor(options, current, prefer_recommended);
    match inquire::Select::new(&wrapped_prompt, display)
        .with_render_config(wizard_render_config())
        .with_starting_cursor(start)
        .with_help_message(&wrapped_help)
        .with_formatter(&|choice| {
            names
                .get(choice.index)
                .cloned()
                .unwrap_or_else(|| recipe::format::option_name(choice.value).to_owned())
        })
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
    let width = output::terminal_width();
    let wrapped_prompt = output::wrap_words(prompt, width.saturating_sub(9));
    let wrapped_help = output::wrap_words(CONFIRM_HELP, width.saturating_sub(2));
    match inquire::Confirm::new(&wrapped_prompt)
        .with_render_config(wizard_render_config())
        .with_default(default)
        .with_help_message(&wrapped_help)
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

/// Formats one option, adding `(current)` when it matches the existing collection's value.
pub fn display_option_with(option: &OptionItem, is_current: bool) -> String {
    recipe::format::format_option(option, is_current)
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

/// Position of the current prompt inside the wizard.
#[derive(Debug, Clone, Copy)]
struct StepPos {
    index: usize,
    total: usize,
}

fn ask_select(
    prompts: &mut dyn WizardPrompts,
    pos: StepPos,
    question: Question,
    options: &[OptionItem],
    current_id: Option<&str>,
    prefer_recommended: bool,
) -> Result<Option<String>> {
    let picked = prompts.select_step(
        pos.index,
        pos.total,
        question,
        options,
        current_id,
        prefer_recommended,
    )?;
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
    pos: StepPos,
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
    let Some(id) = ask_select(
        prompts,
        pos,
        Question::FileTypes,
        &options,
        current_id,
        false,
    )?
    else {
        return Ok(None);
    };
    if id != "keep" {
        answers.file_types = file_types_of(&id);
    }
    Ok(Some(()))
}

fn ask_runtime(
    prompts: &mut dyn WizardPrompts,
    pos: StepPos,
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
    let Some(id) = ask_select(prompts, pos, Question::Runtime, &options, current_id, false)? else {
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
    pos: StepPos,
    tags: &dyn OllamaTags,
    answers: &mut Answers,
    current: Option<&Current<'_>>,
) -> Result<Option<()>> {
    if let Some(cur) = current.filter(|cur| cur.runtime_kept) {
        let mut options = Vec::new();
        with_current_option(&mut options, "keep", &cur.answers.model);
        return ask_select(prompts, pos, Question::Model, &options, Some("keep"), false)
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
    let prefer_rec = same_runtime && current.is_some_and(|cur| answers.goal != cur.answers.goal);
    let Some(id) = ask_select(
        prompts,
        pos,
        Question::Model,
        &options,
        current_id,
        prefer_rec,
    )?
    else {
        return Ok(None);
    };
    answers.model = id;
    Ok(Some(()))
}

fn ask_kept_select(
    prompts: &mut dyn WizardPrompts,
    pos: StepPos,
    question: Question,
    mut options: Vec<OptionItem>,
    current: Option<&str>,
    prefer_recommended: bool,
) -> Result<Option<String>> {
    if let Some(cur) = current {
        with_current_option(&mut options, cur, cur);
    }
    ask_select(
        prompts,
        pos,
        question,
        &options,
        current,
        prefer_recommended,
    )
}

/// Asks one question and records its answer. Returns `None` on cancel.
fn ask_question(
    prompts: &mut dyn WizardPrompts,
    pos: StepPos,
    tags: &dyn OllamaTags,
    question: Question,
    answers: &mut Answers,
    mut current: Option<&mut Current<'_>>,
) -> Result<Option<()>> {
    match question {
        Question::FileTypes => ask_file_types(prompts, pos, answers, current.as_deref()),
        Question::Language => {
            let cur = current.as_deref().map(|c| {
                if c.answers.language == Language::Different {
                    "different"
                } else {
                    "same"
                }
            });
            let Some(id) = ask_select(
                prompts,
                pos,
                question,
                &recipe::language_options(),
                cur,
                false,
            )?
            else {
                return Ok(None);
            };
            answers.language = if id == "different" {
                Language::Different
            } else {
                Language::Same
            };
            Ok(Some(()))
        }
        Question::Goal => ask_goal(prompts, pos, answers, current.as_deref()),
        Question::Runtime => ask_runtime(prompts, pos, answers, current.as_deref_mut()),
        Question::Model => ask_model(prompts, pos, tags, answers, current.as_deref()),
        Question::Mode => {
            let cur = current.as_deref().map(|c| c.answers.mode.as_str());
            let Some(id) = ask_kept_select(
                prompts,
                pos,
                question,
                recipe::mode_options(answers.language),
                cur,
                false,
            )?
            else {
                return Ok(None);
            };
            answers.mode = id;
            Ok(Some(()))
        }
        Question::Rerank => {
            let cur = current.as_deref().map(|c| c.answers.rerank.as_str());
            let prefer_rec = current
                .as_deref()
                .is_some_and(|c| answers.goal != c.answers.goal);
            let Some(id) = ask_kept_select(
                prompts,
                pos,
                question,
                recipe::rerank_options(answers.goal),
                cur,
                prefer_rec,
            )?
            else {
                return Ok(None);
            };
            answers.rerank = id;
            Ok(Some(()))
        }
    }
}

fn ask_goal(
    prompts: &mut dyn WizardPrompts,
    pos: StepPos,
    answers: &mut Answers,
    current: Option<&Current<'_>>,
) -> Result<Option<()>> {
    let prev_goal = current.map(|c| c.answers.goal);
    let cur = prev_goal.map(|g| {
        if g == Goal::Quality {
            "quality"
        } else {
            "speed"
        }
    });
    let Some(id) = ask_select(
        prompts,
        pos,
        Question::Goal,
        &recipe::goal_options(),
        cur,
        false,
    )?
    else {
        return Ok(None);
    };
    let chosen = if id == "quality" {
        Goal::Quality
    } else {
        Goal::Speed
    };
    answers.goal = chosen;
    match (prev_goal, current) {
        (Some(prev), Some(c)) if prev == chosen => answers.rerank.clone_from(&c.answers.rerank),
        _ => {
            answers.rerank = if chosen == Goal::Quality {
                rerank::MODEL_NAME.to_owned()
            } else {
                rerank::NONE.to_owned()
            };
        }
    }
    Ok(Some(()))
}

/// Asks every question in order, one per screen, optionally preselecting `current` answers.
/// `current_provider` carries the raw `embed.provider` behind `current` so a value the
/// wizard does not offer is kept as `keep what is there`; `None` asks without a current
/// collection.
pub fn ask_questions_with(
    prompts: &mut dyn WizardPrompts,
    tags: &dyn OllamaTags,
    _effects: &dyn WizardEffects,
    answers: &mut Answers,
    current: Option<&Answers>,
    current_provider: Option<&str>,
) -> Result<AskOutcome> {
    let mut state = current.map(|cur| Current {
        answers: cur,
        provider: current_provider,
        runtime_kept: false,
    });
    let total = WIZARD_QUESTIONS.len();
    for (step, question) in WIZARD_QUESTIONS.iter().enumerate() {
        let pos = StepPos {
            index: step + 1,
            total,
        };
        if ask_question(prompts, pos, tags, *question, answers, state.as_mut())?.is_none() {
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

/// Offers to sync now and says whether it did; declining prints the commands to do it later.
fn offer_sync(
    prompts: &mut dyn WizardPrompts,
    effects: &dyn WizardEffects,
    written: &WizardWritten,
) -> Result<bool> {
    if prompts.confirm("Sync now and index the files?")? == Some(true) {
        effects.sync_now(written)?;
        return Ok(true);
    }
    effects.emit(&format!(
        "Later: run `basamento sync` in {} to index the files, then ask with `basamento query \"...\"`.",
        written.root.display()
    ))?;
    Ok(false)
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

/// Whether `root` currently holds at least one file the collection would index.
#[must_use]
pub fn folder_has_indexable_files(root: &Path) -> bool {
    let config = basamento_core::config::load(root).unwrap_or_default();
    !basamento_core::scan::scan(root, &config.source)
        .0
        .is_empty()
}

/// Shown when the newly written collection has no files matching the chosen types.
#[must_use]
pub fn no_files_line(file_types: &[FileType]) -> String {
    format!(
        "No matching files yet. Put {}, then run `basamento sync`.",
        recipe::file_types_text(file_types)
    )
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
    if !effects.has_indexable_files(&written) {
        effects.emit(&no_files_line(&written.answers.file_types))?;
        return Ok(WizardOutcome::Written(Box::new(written)));
    }
    // Without an index a first question has nothing to search.
    if offer_sync(prompts, effects, &written)? {
        offer_question(prompts, effects, &written)?;
    }
    Ok(WizardOutcome::Written(Box::new(written)))
}

#[cfg(test)]
#[path = "init_wizard_tests.rs"]
mod init_wizard_tests;

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(
            !shown.contains("1 GB"),
            "memory belongs in summary: {shown}"
        );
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
        assert!(!shown.contains("no download"), "{shown}");
        assert!(!shown.contains(" — "), "{shown}");
        assert_eq!(shown, "Local");
    }
}
