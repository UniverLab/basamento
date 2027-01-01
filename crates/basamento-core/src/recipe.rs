//! Recipe choices for setup wizards: the questions in order, their plain-language labels,
//! download sizes and measured costs, writing answers into `basamento.toml` and `.ragignore`,
//! and reporting what the next sync must redo.
//!
//! This module knows nothing about terminals or prompts and never prints.

pub mod current;

use std::fs;
use std::path::Path;

use toml::Value;

use crate::config::{self, Config};
use crate::embed::catalogue;
use crate::embed::fetch;
use crate::embed::remote::{self, OllamaTags};
use crate::embed::MODEL_ID;
use crate::error::{Error, Result};
use crate::rerank;
use crate::scan::IGNORE_FILE;
use crate::status::size_text;

/// Text used for memory or time when no measurement exists.
pub const NOT_MEASURED: &str = "not measured";

/// Machine on which the measured figures in this module were recorded.
pub const MEASURED_MACHINE: &str = "6-core 12-thread Ryzen 5 7500F";

/// Measured peak memory of the default recipe on 259 PDF papers.
pub const DEFAULT_MEMORY: &str = "peak 1.8 GB plus 2.2 GB for the PDF reader";

/// Measured first-sync time of the default recipe on 259 PDF papers.
pub const DEFAULT_TIME: &str = "about 29 minutes for the first sync on 259 PDF papers";

/// Measured per-question time of the second pass on [`MEASURED_MACHINE`].
pub const RERANK_TIME: &str = "about 4 seconds per question (14 with one thread)";

/// Environment variable name that holds the OpenAI API key (never the key itself).
pub const OPENAI_KEY_ENV: &str = "OPENAI_API_KEY";

/// Warning attached to OpenAI choices.
pub const OPENAI_WARNING: &str = "Text leaves this machine and is sent to OpenAI.";

/// OpenAI embedding models offered by the recipe wizard.
pub const OPENAI_MODELS: &[&str] = &["text-embedding-3-small", "text-embedding-3-large"];

/// Warning attached to word-only search when documents and questions use different languages.
pub const CROSS_LANG_WORDS_WARNING: &str =
    "Words only misses matches across different languages; use both or meaning instead.";

/// How to decide between the embedding models, the search modes and the second pass:
/// compare them on your own documents and questions.
pub const EVAL_HINT: &str = "The way to decide is to compare these options on your own documents and questions with `basamento eval --matrix` (or `eval --guide` on a terminal).";

/// What the small embedding model trades away against the medium one, in everyday words.
pub const MODEL_TRADEOFF_SMALL: &str =
    "The small one: quicker to index, but tends to find fewer of the right passages.";

/// What the medium embedding model trades away against the small one, in everyday words.
pub const MODEL_TRADEOFF_BASE: &str =
    "The medium one: downloads more and is slower to index, but tends to find better matches.";

/// What turning the second pass on costs, in everyday words; the measured figure and the
/// machine come from [`RERANK_TIME`] and [`MEASURED_MACHINE`] at each use site.
pub const SECOND_PASS_NOTE: &str = "The second pass adds seconds to every question";

/// Shown with the search mode choices when documents and questions use different languages.
pub const TRY_MEANING_HINT: &str = "When documents and questions are in different languages, also try `meaning` and compare it with `basamento eval --matrix`.";

/// Every question a setup wizard asks, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    /// Which file types in the folder to include.
    FileTypes,
    /// Whether documents and questions share a language.
    Language,
    /// Whether to favour speed or quality.
    Goal,
    /// Where the embedding model runs.
    Runtime,
    /// Which embedding model to use, by name and size.
    Model,
    /// Search mode: words, meaning, or both (`hybrid`).
    Mode,
    /// Whether to turn the second pass on or off.
    Rerank,
}

impl Question {
    /// Plain-language prompt for this question.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::FileTypes => "Which file types in the folder should be indexed?",
            Self::Language => "Are your documents and questions in the same language?",
            Self::Goal => "Do you prefer speed or quality?",
            Self::Runtime => "Where should the embedding model run?",
            Self::Model => "Which embedding model should be used?",
            Self::Mode => "How should searches match passages?",
            Self::Rerank => "Should the second pass (reranker) run on search results?",
        }
    }
}

/// The setup questions in the order a wizard asks them.
pub const QUESTIONS: &[Question] = &[
    Question::FileTypes,
    Question::Language,
    Question::Goal,
    Question::Runtime,
    Question::Model,
    Question::Mode,
    Question::Rerank,
];

/// Built-in file types that a wizard toggles through `.ragignore`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileType {
    /// Markdown files (`*.md`).
    Markdown,
    /// Plain text files (`*.txt`).
    Text,
    /// PDF files (`*.pdf`).
    Pdf,
}

impl FileType {
    /// Every supported file type, in display order.
    pub const ALL: [Self; 3] = [Self::Markdown, Self::Text, Self::Pdf];

    /// Pattern written to `.ragignore` when this type is excluded.
    #[must_use]
    pub fn ignore_pattern(self) -> &'static str {
        match self {
            Self::Markdown => "*.md",
            Self::Text => "*.txt",
            Self::Pdf => "*.pdf",
        }
    }

    /// Plain-language label.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown (.md)",
            Self::Text => "Plain text (.txt)",
            Self::Pdf => "PDF (.pdf)",
        }
    }
}

/// Language relationship between documents and questions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    /// Documents and questions are in the same language.
    Same,
    /// Documents and questions are in different languages.
    Different,
}

/// Preference between speed and quality.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goal {
    /// Favour faster runs and lower resource use.
    Speed,
    /// Favour higher ranking quality by recommending the second pass.
    Quality,
}

/// Where the embedding model runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runtime {
    /// Built-in ONNX Runtime on this machine.
    Onnx,
    /// An Ollama server at the configured address (default `http://localhost:11434`).
    Ollama,
    /// The OpenAI API.
    OpenAi,
}

/// Resource cost of choosing an option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cost {
    /// Download size in bytes (or model size reported by Ollama); `None` when nothing downloads.
    pub download_bytes: Option<u64>,
    /// Measured peak memory, or [`NOT_MEASURED`].
    pub memory: &'static str,
    /// Measured time, or [`NOT_MEASURED`].
    pub time: &'static str,
    /// Machine where `memory` or `time` was measured, or `None` when neither was measured.
    pub machine: Option<&'static str>,
}

impl Cost {
    /// Cost with no measured memory or time figures.
    #[must_use]
    pub fn unmeasured(download_bytes: Option<u64>) -> Self {
        Self {
            download_bytes,
            memory: NOT_MEASURED,
            time: NOT_MEASURED,
            machine: None,
        }
    }
}

/// One selectable option for a setup question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionItem {
    /// Stable identifier for this choice.
    pub id: String,
    /// Plain-language label shown to the user.
    pub label: String,
    /// Whether this option is the recommended one given prior answers.
    pub recommended: bool,
    /// Download size and measured (or unmeasured) memory and time.
    pub cost: Cost,
    /// Optional caveat or privacy warning.
    pub warning: Option<String>,
    /// Name of an environment variable holding a secret (never the secret itself).
    pub env_var: Option<&'static str>,
}

/// Complete set of answers from the setup wizard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answers {
    /// File types kept indexed; omitted types are excluded via `.ragignore`.
    pub file_types: Vec<FileType>,
    /// Whether documents and questions share a language.
    pub language: Language,
    /// Speed or quality preference.
    pub goal: Goal,
    /// Where the embedding model runs.
    pub runtime: Runtime,
    /// Embedding model id or name.
    pub model: String,
    /// Optional custom server address for Ollama or OpenAI.
    pub base_url: Option<String>,
    /// Environment variable name holding the API key (OpenAI only).
    pub api_key_env: Option<String>,
    /// Search mode: `"words"`, `"meaning"`, or `"hybrid"`.
    pub mode: String,
    /// Second pass setting: `"none"` or [`rerank::MODEL_NAME`].
    pub rerank: String,
}

impl Answers {
    /// Recommended answers on a new folder. Writing these gives the same effective settings as
    /// `init` today.
    #[must_use]
    pub fn recommended() -> Self {
        Self {
            file_types: FileType::ALL.to_vec(),
            language: Language::Same,
            goal: Goal::Speed,
            runtime: Runtime::Onnx,
            model: MODEL_ID.to_owned(),
            base_url: None,
            api_key_env: None,
            mode: "hybrid".to_owned(),
            rerank: rerank::NONE.to_owned(),
        }
    }
}

/// What the next `sync` must do after moving from current settings to new ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redo {
    /// Vectors must be computed again (provider, model or dimensions changed).
    EmbedAgain,
    /// Documents must be cut into passages again (chunking text changed).
    CutAgain,
    /// Only missing model files need to be downloaded.
    DownloadOnly,
    /// Nothing needs to be redone or downloaded.
    Nothing,
}

/// Options for [`Question::FileTypes`].
#[must_use]
pub fn file_type_options() -> Vec<OptionItem> {
    vec![
        OptionItem {
            id: "all".to_owned(),
            label: "All supported types (Markdown, plain text and PDF)".to_owned(),
            recommended: true,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
        OptionItem {
            id: "markdown".to_owned(),
            label: FileType::Markdown.label().to_owned(),
            recommended: false,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
        OptionItem {
            id: "text".to_owned(),
            label: FileType::Text.label().to_owned(),
            recommended: false,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
        OptionItem {
            id: "pdf".to_owned(),
            label: FileType::Pdf.label().to_owned(),
            recommended: false,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
    ]
}

/// Options for [`Question::Language`].
#[must_use]
pub fn language_options() -> Vec<OptionItem> {
    vec![
        OptionItem {
            id: "same".to_owned(),
            label: "Same language for documents and questions".to_owned(),
            recommended: true,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
        OptionItem {
            id: "different".to_owned(),
            label: "Different languages for documents and questions".to_owned(),
            recommended: false,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
    ]
}

/// Options for [`Question::Goal`].
#[must_use]
pub fn goal_options() -> Vec<OptionItem> {
    vec![
        OptionItem {
            id: "speed".to_owned(),
            label: "Speed: faster sync and queries, default model without second pass".to_owned(),
            recommended: true,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
        OptionItem {
            id: "quality".to_owned(),
            label: "Quality: turn on the second pass for better result ordering".to_owned(),
            recommended: false,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
    ]
}

/// Options for [`Question::Runtime`].
#[must_use]
pub fn runtime_options() -> Vec<OptionItem> {
    vec![
        OptionItem {
            id: "onnx".to_owned(),
            label: "This machine (built-in ONNX Runtime)".to_owned(),
            recommended: true,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
        OptionItem {
            id: "ollama".to_owned(),
            label: "Ollama (local or configured server)".to_owned(),
            recommended: false,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
        OptionItem {
            id: "openai".to_owned(),
            label: "OpenAI (cloud API; text leaves this machine)".to_owned(),
            recommended: false,
            cost: Cost::unmeasured(None),
            warning: Some(OPENAI_WARNING.to_owned()),
            env_var: Some(OPENAI_KEY_ENV),
        },
    ]
}

/// Options for [`Question::Model`] for the chosen runtime and goal.
///
/// For [`Runtime::Ollama`], queries `ollama_url` (or [`remote::OLLAMA_URL`]) through `tags` and
/// returns an error naming the address if the server does not answer.
pub fn model_options(
    runtime: Runtime,
    _goal: Goal,
    ollama_url: Option<&str>,
    tags: &dyn OllamaTags,
) -> Result<Vec<OptionItem>> {
    match runtime {
        Runtime::Onnx => Ok(onnx_model_options()),
        Runtime::Ollama => ollama_model_options(ollama_url.unwrap_or(remote::OLLAMA_URL), tags),
        Runtime::OpenAi => Ok(openai_model_options()),
    }
}

/// Id of the medium embedding model the wizard compares against the small default.
const BASE_MODEL_ID: &str = "intfloat/multilingual-e5-base";

/// The embedding-model tradeoff for `id`, if it names one of the two compared models.
#[must_use]
pub fn model_tradeoff(id: &str) -> Option<&'static str> {
    if id == MODEL_ID {
        Some(MODEL_TRADEOFF_SMALL)
    } else if id == BASE_MODEL_ID {
        Some(MODEL_TRADEOFF_BASE)
    } else {
        None
    }
}

/// The second-pass cost in one sentence, with the measured figure and machine.
#[must_use]
pub fn second_pass_sentence() -> String {
    format!("{SECOND_PASS_NOTE}: {RERANK_TIME}, measured on a {MEASURED_MACHINE}.")
}

fn onnx_model_options() -> Vec<OptionItem> {
    catalogue::CATALOGUE
        .iter()
        .map(|entry| {
            let bytes = entry.model.bytes + entry.tokenizer.bytes;
            let is_default = entry.id == MODEL_ID;
            let cost = if is_default {
                Cost {
                    download_bytes: Some(bytes),
                    memory: DEFAULT_MEMORY,
                    time: DEFAULT_TIME,
                    machine: Some(MEASURED_MACHINE),
                }
            } else {
                Cost::unmeasured(Some(bytes))
            };
            let label = match model_tradeoff(entry.id) {
                Some(tradeoff) => format!(
                    "{} ({}) — {} {}",
                    entry.id,
                    size_text(bytes),
                    entry.description,
                    tradeoff
                ),
                None => format!(
                    "{} ({}) — {}",
                    entry.id,
                    size_text(bytes),
                    entry.description
                ),
            };
            OptionItem {
                id: entry.id.to_owned(),
                label,
                recommended: is_default,
                cost,
                warning: None,
                env_var: None,
            }
        })
        .collect()
}

fn ollama_model_options(url: &str, tags: &dyn OllamaTags) -> Result<Vec<OptionItem>> {
    let models = tags.list(url)?;
    let remote_warning = (!remote::is_this_machine(url))
        .then(|| format!("Text leaves this machine and is sent to {url}."));
    Ok(models
        .into_iter()
        .enumerate()
        .map(|(index, model)| OptionItem {
            id: model.name.clone(),
            label: format!("{} ({})", model.name, size_text(model.size)),
            recommended: index == 0,
            cost: Cost::unmeasured(Some(model.size)),
            warning: remote_warning.clone(),
            env_var: None,
        })
        .collect())
}

fn openai_model_options() -> Vec<OptionItem> {
    OPENAI_MODELS
        .iter()
        .enumerate()
        .map(|(index, name)| OptionItem {
            id: (*name).to_owned(),
            label: format!("{name} (remote API, no local download)"),
            recommended: index == 0,
            cost: Cost::unmeasured(None),
            warning: Some(OPENAI_WARNING.to_owned()),
            env_var: Some(OPENAI_KEY_ENV),
        })
        .collect()
}

/// Options for [`Question::Mode`], tuned for the language choice.
#[must_use]
pub fn mode_options(language: Language) -> Vec<OptionItem> {
    let different = language == Language::Different;
    let hybrid_label = if different {
        format!(
            "Both words and meaning (recommended across languages; meaning also works well). {TRY_MEANING_HINT}"
        )
    } else {
        "Both words and meaning".to_owned()
    };
    vec![
        OptionItem {
            id: "words".to_owned(),
            label: "Words only (exact word matching)".to_owned(),
            recommended: false,
            cost: Cost::unmeasured(None),
            warning: different.then(|| CROSS_LANG_WORDS_WARNING.to_owned()),
            env_var: None,
        },
        OptionItem {
            id: "meaning".to_owned(),
            label: "Meaning only (vector similarity)".to_owned(),
            recommended: false,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
        OptionItem {
            id: "hybrid".to_owned(),
            label: hybrid_label.to_owned(),
            recommended: true,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
    ]
}

/// Options for [`Question::Rerank`], tuned for the speed/quality goal.
#[must_use]
pub fn rerank_options(goal: Goal) -> Vec<OptionItem> {
    let rerank_bytes = rerank::MODEL.bytes + rerank::TOKENIZER.bytes;
    vec![
        OptionItem {
            id: rerank::NONE.to_owned(),
            label: "Off (skip the second pass)".to_owned(),
            recommended: goal == Goal::Speed,
            cost: Cost::unmeasured(None),
            warning: None,
            env_var: None,
        },
        OptionItem {
            id: rerank::MODEL_NAME.to_owned(),
            label: format!(
                "On ({}, {}) — {}",
                rerank::MODEL_NAME,
                size_text(rerank_bytes),
                second_pass_sentence()
            ),
            recommended: goal == Goal::Quality,
            cost: Cost {
                download_bytes: Some(rerank_bytes),
                memory: NOT_MEASURED,
                time: RERANK_TIME,
                machine: Some(MEASURED_MACHINE),
            },
            warning: None,
            env_var: None,
        },
    ]
}

/// Writes `answers` into `basamento.toml` (seeding [`config::TEMPLATE`] if missing) and updates
/// `.ragignore` for excluded built-in file types.
///
/// Only documented keys under `[embed]` and `[retrieve]` are written; comments and unrelated
/// keys are preserved, and stale keys from another provider are removed. The resulting file is
/// validated with [`config::load`]; if validation fails, the previous file is restored.
pub fn write_answers(root: &Path, answers: &Answers) -> Result<Config> {
    let path = root.join(config::CONFIG_FILE);
    let previous = if path.is_file() {
        Some(fs::read_to_string(&path).map_err(|source| Error::Io {
            path: path.clone(),
            source,
        })?)
    } else {
        fs::write(&path, config::TEMPLATE).map_err(|source| Error::Io {
            path: path.clone(),
            source,
        })?;
        None
    };

    let (sets, remove) = settings_diff(answers);
    if let Err(err) = config::edit::write_settings(&path, &sets, &remove) {
        restore_config(&path, previous.as_deref());
        return Err(err);
    }
    let loaded = match config::load(root) {
        Ok(cfg) => cfg,
        Err(err) => {
            restore_config(&path, previous.as_deref());
            return Err(err);
        }
    };
    update_ragignore(root, &answers.file_types)?;
    Ok(loaded)
}

pub(super) fn restore_config(path: &Path, previous: Option<&str>) {
    match previous {
        Some(text) => {
            let _ = fs::write(path, text);
        }
        None => {
            let _ = fs::remove_file(path);
        }
    }
}

fn settings_diff(answers: &Answers) -> (Vec<config::edit::Setting>, Vec<&'static str>) {
    let mut sets = Vec::new();
    let mut remove = Vec::new();
    let provider = match answers.runtime {
        Runtime::Onnx => {
            remove.extend(["embed.api_key_env", "embed.base_url", "embed.dimensions"]);
            "onnx"
        }
        Runtime::Ollama => {
            remove.extend(["embed.api_key_env", "embed.dimensions"]);
            match &answers.base_url {
                Some(url) => sets.push(("embed.base_url".to_owned(), Value::String(url.clone()))),
                None => remove.push("embed.base_url"),
            }
            "ollama"
        }
        Runtime::OpenAi => {
            let env_name = answers
                .api_key_env
                .clone()
                .unwrap_or_else(|| OPENAI_KEY_ENV.to_owned());
            sets.push(("embed.api_key_env".to_owned(), Value::String(env_name)));
            match &answers.base_url {
                Some(url) => sets.push(("embed.base_url".to_owned(), Value::String(url.clone()))),
                None => remove.push("embed.base_url"),
            }
            "openai"
        }
    };
    sets.push((
        "embed.provider".to_owned(),
        Value::String(provider.to_owned()),
    ));
    sets.push((
        "embed.model".to_owned(),
        Value::String(answers.model.clone()),
    ));
    sets.push((
        "retrieve.mode".to_owned(),
        Value::String(answers.mode.clone()),
    ));
    sets.push((
        "retrieve.rerank".to_owned(),
        Value::String(answers.rerank.clone()),
    ));
    (sets, remove)
}

fn is_managed_pattern(line: &str) -> bool {
    FileType::ALL.iter().any(|ft| ft.ignore_pattern() == line)
}

pub(super) fn update_ragignore(root: &Path, file_types: &[FileType]) -> Result<()> {
    let path = root.join(IGNORE_FILE);
    let excluded: Vec<&'static str> = FileType::ALL
        .iter()
        .copied()
        .filter(|ft| !file_types.contains(ft))
        .map(FileType::ignore_pattern)
        .collect();
    let existed = path.is_file();
    if !existed && excluded.is_empty() {
        return Ok(());
    }
    let existing = if existed {
        fs::read_to_string(&path).map_err(|source| Error::Io {
            path: path.clone(),
            source,
        })?
    } else {
        String::new()
    };
    let had_managed = existing.lines().any(|line| is_managed_pattern(line.trim()));
    if excluded.is_empty() && !had_managed {
        return Ok(());
    }
    let mut lines: Vec<String> = existing
        .lines()
        .filter(|line| !is_managed_pattern(line.trim()))
        .map(str::to_owned)
        .collect();
    for pattern in excluded {
        lines.push(pattern.to_owned());
    }
    let has_content = lines.iter().any(|line| !line.trim().is_empty());
    if !has_content {
        if existed {
            fs::remove_file(&path).map_err(|source| Error::Io { path, source })?;
        }
        return Ok(());
    }
    let mut output = lines.join("\n");
    output.push('\n');
    fs::write(&path, output).map_err(|source| Error::Io { path, source })
}

/// Applies `answers` to `current` in memory, matching what [`write_answers`] stores.
#[must_use]
pub fn apply_answers(current: &Config, answers: &Answers) -> Config {
    let mut next = current.clone();
    match answers.runtime {
        Runtime::Onnx => {
            next.embed.provider = "onnx".to_owned();
            next.embed.api_key_env = None;
            next.embed.base_url = None;
            next.embed.dimensions = None;
        }
        Runtime::Ollama => {
            next.embed.provider = "ollama".to_owned();
            next.embed.api_key_env = None;
            next.embed.base_url = answers.base_url.clone();
            next.embed.dimensions = None;
        }
        Runtime::OpenAi => {
            next.embed.provider = "openai".to_owned();
            next.embed.api_key_env = Some(
                answers
                    .api_key_env
                    .clone()
                    .unwrap_or_else(|| OPENAI_KEY_ENV.to_owned()),
            );
            next.embed.base_url = answers.base_url.clone();
        }
    }
    next.embed.model = answers.model.clone();
    next.retrieve.mode = answers.mode.clone();
    next.retrieve.rerank = answers.rerank.clone();
    next
}

/// Reports what the next sync must redo when moving from `current` to `next`, given model files
/// stored under `home`.
#[must_use]
pub fn redo(current: &Config, next: &Config, home: &Path) -> Redo {
    if current.embed.provider != next.embed.provider
        || current.embed.model != next.embed.model
        || current.embed.dimensions != next.embed.dimensions
    {
        return Redo::EmbedAgain;
    }
    if config::chunking_text(&current.chunk) != config::chunking_text(&next.chunk) {
        return Redo::CutAgain;
    }
    if needs_download(next, home) {
        return Redo::DownloadOnly;
    }
    Redo::Nothing
}

fn needs_download(config: &Config, home: &Path) -> bool {
    let dir = fetch::models_dir(home);
    if config.embed.provider == "onnx" {
        if let Some(entry) = catalogue::find(&config.embed.model) {
            if !dir.join(entry.model.file).is_file() || !dir.join(entry.tokenizer.file).is_file() {
                return true;
            }
        }
    }
    if config.retrieve.rerank != rerank::NONE
        && (!dir.join(rerank::MODEL.file).is_file() || !dir.join(rerank::TOKENIZER.file).is_file())
    {
        return true;
    }
    false
}

/// Whether answering with `answers` sends text to another machine: the OpenAI API, or an
/// Ollama server that is not on this machine.
#[must_use]
pub fn text_leaves_machine(answers: &Answers) -> bool {
    match answers.runtime {
        Runtime::Onnx => false,
        Runtime::OpenAi => true,
        Runtime::Ollama => {
            let url = answers.base_url.as_deref().unwrap_or(remote::OLLAMA_URL);
            !remote::is_this_machine(url)
        }
    }
}

/// Where the embedding model of `answers` runs, in words.
#[must_use]
fn model_where(answers: &Answers) -> String {
    match answers.runtime {
        Runtime::Onnx => "on this machine (built-in ONNX Runtime)".to_owned(),
        Runtime::OpenAi => "on the OpenAI API".to_owned(),
        Runtime::Ollama => format!(
            "on {}",
            answers.base_url.as_deref().unwrap_or(remote::OLLAMA_URL)
        ),
    }
}

/// The readable list of the file types `answers` keeps, joined with commas and `and`.
#[must_use]
fn file_types_text(answers: &Answers) -> String {
    let mut names: Vec<&str> = answers
        .file_types
        .iter()
        .copied()
        .map(FileType::label)
        .collect();
    match names.len() {
        0 => "no file types".to_owned(),
        1 => names.remove(0).to_owned(),
        _ => {
            let last = names.pop().unwrap_or_default();
            format!("{} and {last}", names.join(", "))
        }
    }
}

/// One download entry: its name, size and whether it is already on this machine.
fn download_entry(name: &str, bytes: u64, present: bool, entries: &mut Vec<String>) {
    let state = if present {
        "already on this machine"
    } else {
        "downloaded on the first sync"
    };
    entries.push(format!("{} ({}, {state})", name, size_text(bytes)));
}

/// What the first sync of `answers` downloads, in words.
#[must_use]
fn downloads_text(answers: &Answers, home: &Path) -> String {
    let dir = fetch::models_dir(home);
    let mut entries = Vec::new();
    if answers.runtime == Runtime::Onnx {
        if let Some(entry) = catalogue::find(&answers.model) {
            let present =
                dir.join(entry.model.file).is_file() && dir.join(entry.tokenizer.file).is_file();
            download_entry(
                &answers.model,
                entry.model.bytes + entry.tokenizer.bytes,
                present,
                &mut entries,
            );
        }
    }
    if answers.rerank == rerank::MODEL_NAME {
        let present =
            dir.join(rerank::MODEL.file).is_file() && dir.join(rerank::TOKENIZER.file).is_file();
        download_entry(
            rerank::MODEL_NAME,
            rerank::MODEL.bytes + rerank::TOKENIZER.bytes,
            present,
            &mut entries,
        );
    }
    if entries.is_empty() {
        return "nothing".to_owned();
    }
    let last = entries.pop().unwrap_or_default();
    if entries.is_empty() {
        return last;
    }
    format!("{} and {last}", entries.join(", "))
}

/// How searching with `answers` works, in words: the match and the second pass.
#[must_use]
fn search_text(answers: &Answers) -> String {
    let matched = match answers.mode.as_str() {
        "words" => "matches words only",
        "meaning" => "matches meaning only",
        _ => "combines words and meaning",
    };
    let second = if answers.rerank == rerank::NONE {
        "with no second pass".to_owned()
    } else {
        format!("with the second pass ({})", answers.rerank)
    };
    format!("{matched} {second}")
}

/// Where text goes with `answers`, in words.
#[must_use]
fn privacy_text(answers: &Answers) -> String {
    if !text_leaves_machine(answers) {
        return "Text stays on this machine.".to_owned();
    }
    match answers.runtime {
        Runtime::OpenAi => "Text leaves this machine and is sent to OpenAI.".to_owned(),
        _ => format!(
            "Text leaves this machine and is sent to {}.",
            answers.base_url.as_deref().unwrap_or(remote::OLLAMA_URL)
        ),
    }
}

/// A plain-words summary of `answers`: what is read, which model runs where, what the first
/// sync downloads, how search works, whether text leaves this machine, and how to decide
/// between the options.
#[must_use]
pub fn describe_answers(answers: &Answers, home: &Path) -> String {
    format!(
        "Reads {}.\nEmbedding model {} runs {}.\nDownloads {}.\nSearch {}.\n{}\n{EVAL_HINT}",
        file_types_text(answers),
        answers.model,
        model_where(answers),
        downloads_text(answers, home),
        search_text(answers),
        privacy_text(answers)
    )
}
