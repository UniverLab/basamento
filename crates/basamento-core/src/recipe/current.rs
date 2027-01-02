//! Reading the current recipe from an existing collection, diffing it against new answers,
//! explaining what the next sync must redo, and writing only the settings that changed.

use std::fs;
use std::path::Path;

use toml::Value;

use crate::config::{self, Config};
use crate::error::{Error, Result};
use crate::rerank;
use crate::scan::IGNORE_FILE;

use super::{Answers, FileType, Goal, Language, Redo, Runtime, OPENAI_KEY_ENV};

/// One changed recipe setting, with its old and new values in plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Setting name (`file_types`, `runtime`, `model`, `base_url`, `mode`, or `rerank`).
    pub field: &'static str,
    /// Value before the change.
    pub from: String,
    /// Value after the change.
    pub to: String,
}

/// Builds the current [`Answers`] from an existing collection folder and its loaded `config`.
#[must_use]
pub fn answers_from_config(root: &Path, config: &Config) -> Answers {
    let ignore_path = root.join(IGNORE_FILE);
    let excluded_text = if ignore_path.is_file() {
        fs::read_to_string(&ignore_path).unwrap_or_default()
    } else {
        String::new()
    };
    let file_types = FileType::ALL
        .iter()
        .copied()
        .filter(|ft| {
            !excluded_text
                .lines()
                .any(|line| line.trim() == ft.ignore_pattern())
        })
        .collect();
    let runtime = match runtime_option_id(&config.embed.provider) {
        Some("ollama") => Runtime::Ollama,
        Some("openai") => Runtime::OpenAi,
        _ => Runtime::Onnx,
    };
    let goal = if config.retrieve.rerank == rerank::NONE {
        Goal::Speed
    } else {
        Goal::Quality
    };
    Answers {
        file_types,
        language: Language::Same,
        goal,
        runtime,
        model: config.embed.model.clone(),
        base_url: config.embed.base_url.clone(),
        api_key_env: config.embed.api_key_env.clone(),
        mode: config.retrieve.mode.clone(),
        rerank: config.retrieve.rerank.clone(),
    }
}

/// Returns the wizard option id matching `provider`, or `None` for a value the wizard does
/// not offer (for example a hand-written provider), which the wizard offers back as
/// `keep what is there` instead.
#[must_use]
pub fn runtime_option_id(provider: &str) -> Option<&'static str> {
    match provider {
        "onnx" => Some("onnx"),
        "ollama" => Some("ollama"),
        "openai" => Some("openai"),
        _ => None,
    }
}

/// Returns the wizard option id matching `file_types`, or `None` for a subset the wizard does
/// not offer directly (for example Markdown and PDF without plain text).
#[must_use]
pub fn file_types_option_id(file_types: &[FileType]) -> Option<&'static str> {
    let has_md = file_types.contains(&FileType::Markdown);
    let has_txt = file_types.contains(&FileType::Text);
    let has_pdf = file_types.contains(&FileType::Pdf);
    match (has_md, has_txt, has_pdf) {
        (true, true, true) => Some("all"),
        (true, false, false) => Some("markdown"),
        (false, true, false) => Some("text"),
        (false, false, true) => Some("pdf"),
        _ => None,
    }
}

/// Readable label for a list of file types, in canonical [`FileType::ALL`] order.
#[must_use]
pub fn file_types_label(file_types: &[FileType]) -> String {
    let mut names: Vec<&str> = FileType::ALL
        .iter()
        .copied()
        .filter(|ft| file_types.contains(ft))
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

fn canonical_file_types(file_types: &[FileType]) -> Vec<FileType> {
    FileType::ALL
        .iter()
        .copied()
        .filter(|ft| file_types.contains(ft))
        .collect()
}

fn runtime_name(runtime: Runtime) -> &'static str {
    match runtime {
        Runtime::Onnx => "onnx",
        Runtime::Ollama => "ollama",
        Runtime::OpenAi => "openai",
    }
}

fn optional_text(value: Option<&str>) -> String {
    value.unwrap_or("default").to_owned()
}

/// Lists the differences between `before` and `after` across `file_types`, `runtime`, `model`,
/// `base_url`, `mode` and `rerank`.
#[must_use]
pub fn changes(before: &Answers, after: &Answers) -> Vec<Change> {
    changes_with_provider(before, after, None)
}

/// Lists the differences between `before` and `after`, recording a `runtime` change when
/// `replaced_provider` names an unrecognized provider that the user replaced.
#[must_use]
pub fn changes_with_provider(
    before: &Answers,
    after: &Answers,
    replaced_provider: Option<&str>,
) -> Vec<Change> {
    let mut diff = Vec::new();
    if canonical_file_types(&before.file_types) != canonical_file_types(&after.file_types) {
        diff.push(Change {
            field: "file_types",
            from: file_types_label(&before.file_types),
            to: file_types_label(&after.file_types),
        });
    }
    if let Some(old) = replaced_provider {
        diff.push(Change {
            field: "runtime",
            from: old.to_owned(),
            to: runtime_name(after.runtime).to_owned(),
        });
    } else if before.runtime != after.runtime {
        diff.push(Change {
            field: "runtime",
            from: runtime_name(before.runtime).to_owned(),
            to: runtime_name(after.runtime).to_owned(),
        });
    }
    if before.model != after.model {
        diff.push(Change {
            field: "model",
            from: before.model.clone(),
            to: after.model.clone(),
        });
    }
    if before.base_url != after.base_url {
        diff.push(Change {
            field: "base_url",
            from: optional_text(before.base_url.as_deref()),
            to: optional_text(after.base_url.as_deref()),
        });
    }
    if before.mode != after.mode {
        diff.push(Change {
            field: "mode",
            from: before.mode.clone(),
            to: after.mode.clone(),
        });
    }
    if before.rerank != after.rerank {
        diff.push(Change {
            field: "rerank",
            from: before.rerank.clone(),
            to: after.rerank.clone(),
        });
    }
    diff
}

/// Plain-language sentence saying what the next `sync` must redo for `verdict`.
#[must_use]
pub fn redo_text(verdict: Redo) -> &'static str {
    match verdict {
        Redo::EmbedAgain => "The next sync embeds every passage again.",
        Redo::CutAgain => "The next sync cuts the files into passages again.",
        Redo::DownloadOnly => "The next sync only downloads a missing model.",
        Redo::Nothing => "The next sync does not need to redo or download anything.",
    }
}

/// Whether `verdict` requires re-indexing (`EmbedAgain` or `CutAgain`).
#[must_use]
pub fn needs_reindex(verdict: Redo) -> bool {
    matches!(verdict, Redo::EmbedAgain | Redo::CutAgain)
}

fn field_label(field: &'static str) -> &'static str {
    match field {
        "file_types" => "file types",
        "base_url" => "base URL",
        other => other,
    }
}

/// Formats `diff`, the `verdict` of the next sync, and how to compare options on your own
/// documents and questions for display before writing.
#[must_use]
pub fn describe_changes(diff: &[Change], verdict: Redo) -> String {
    let mut lines = vec!["Changes:".to_owned()];
    for change in diff {
        lines.push(format!(
            "- {}: {} -> {}",
            field_label(change.field),
            change.from,
            change.to
        ));
    }
    lines.push(redo_text(verdict).to_owned());
    lines.push(super::EVAL_HINT.to_owned());
    lines.join("\n")
}

fn changed_settings(
    before: &Answers,
    after: &Answers,
    replaced_provider: Option<&str>,
) -> (Vec<config::edit::Setting>, Vec<&'static str>) {
    let mut sets = Vec::new();
    let mut remove = Vec::new();
    if replaced_provider.is_some() || before.runtime != after.runtime {
        push_runtime_change(after, &mut sets, &mut remove);
    } else if before.base_url != after.base_url {
        match &after.base_url {
            Some(url) => sets.push(("embed.base_url".to_owned(), Value::String(url.clone()))),
            None => remove.push("embed.base_url"),
        }
    }
    if before.model != after.model {
        sets.push(("embed.model".to_owned(), Value::String(after.model.clone())));
    }
    if before.mode != after.mode {
        sets.push((
            "retrieve.mode".to_owned(),
            Value::String(after.mode.clone()),
        ));
    }
    if before.rerank != after.rerank {
        sets.push((
            "retrieve.rerank".to_owned(),
            Value::String(after.rerank.clone()),
        ));
    }
    (sets, remove)
}

fn push_runtime_change(
    after: &Answers,
    sets: &mut Vec<config::edit::Setting>,
    remove: &mut Vec<&'static str>,
) {
    let provider = runtime_name(after.runtime);
    sets.push((
        "embed.provider".to_owned(),
        Value::String(provider.to_owned()),
    ));
    match after.runtime {
        Runtime::Onnx => {
            remove.extend(["embed.api_key_env", "embed.base_url", "embed.dimensions"]);
        }
        Runtime::Ollama => {
            remove.extend(["embed.api_key_env", "embed.dimensions"]);
            match &after.base_url {
                Some(url) => sets.push(("embed.base_url".to_owned(), Value::String(url.clone()))),
                None => remove.push("embed.base_url"),
            }
        }
        Runtime::OpenAi => {
            let env_name = after
                .api_key_env
                .clone()
                .unwrap_or_else(|| OPENAI_KEY_ENV.to_owned());
            sets.push(("embed.api_key_env".to_owned(), Value::String(env_name)));
            match &after.base_url {
                Some(url) => sets.push(("embed.base_url".to_owned(), Value::String(url.clone()))),
                None => remove.push("embed.base_url"),
            }
        }
    }
}

/// Writes only the `[embed]` and `[retrieve]` keys that changed between `before` and `after`,
/// preserving comments and unrelated keys. Updates `.ragignore` only when `file_types` changed.
///
/// Stale provider keys are dropped only when the runtime changed. The resulting file is
/// validated with [`config::load`]; if validation fails, the previous file is restored.
pub fn write_changed_answers(root: &Path, before: &Answers, after: &Answers) -> Result<Config> {
    write_changed_answers_with_provider(root, before, after, None)
}

/// Like [`write_changed_answers`], also writing the new `embed.provider` and dropping stale
/// provider keys when `replaced_provider` names an unrecognized provider the user replaced.
pub fn write_changed_answers_with_provider(
    root: &Path,
    before: &Answers,
    after: &Answers,
    replaced_provider: Option<&str>,
) -> Result<Config> {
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

    let (sets, remove) = changed_settings(before, after, replaced_provider);
    if !sets.is_empty() || !remove.is_empty() {
        if let Err(err) = config::edit::write_settings(&path, &sets, &remove) {
            super::restore_config(&path, previous.as_deref());
            return Err(err);
        }
    }
    let loaded = match config::load(root) {
        Ok(cfg) => cfg,
        Err(err) => {
            super::restore_config(&path, previous.as_deref());
            return Err(err);
        }
    };
    if canonical_file_types(&before.file_types) != canonical_file_types(&after.file_types) {
        super::update_ragignore(root, &after.file_types)?;
    }
    Ok(loaded)
}
