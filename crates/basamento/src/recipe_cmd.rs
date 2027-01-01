//! The `recipe` command and the live setup wizard entry point.
//!
//! `basamento recipe [PATH]` reuses the `init` wizard screens with current values preselected,
//! explains what the next sync must redo, confirms (default no when re-indexing is needed),
//! updates only the changed keys while keeping comments, and offers to run `sync`.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use basamento::output::{self, out_line, with_wizard_wrap};
use basamento_core::config::Config;
use basamento_core::embed::remote::OllamaTags;
use basamento_core::recipe::{self, Answers};
use basamento_core::{collection_root, collections, InitOutcome, Result};

use crate::init_wizard::{
    self, AskOutcome, WizardEffects, WizardPrompts, WizardWritten, CANCELLED,
};
use crate::model_lines;

/// How [`run_recipe`] ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipeOutcome {
    /// The person cancelled or declined: nothing was written.
    Cancelled,
    /// The chosen recipe matched the existing one: nothing was written.
    Unchanged,
    /// The changed settings were written to `basamento.toml` (and `.ragignore` if needed).
    Written(Box<Answers>),
}

/// Side effects of changing an existing collection's recipe, separate so tests run without
/// touching models or the network.
pub trait RecipeEffects: WizardEffects {
    /// Writes only the settings that changed between `before` and `after` into `root`.
    /// `replaced_provider` names an unrecognized provider the user replaced.
    fn write_changes(
        &self,
        root: &Path,
        before: &Answers,
        after: &Answers,
        replaced_provider: Option<&str>,
    ) -> Result<Config>;
    /// Runs `sync` in `root`.
    fn sync_root(&self, root: &Path) -> Result<()>;
}

/// Runs the setup wizard for a new collection: banner first, then the questions, summary and
/// post-write offers.
pub fn cmd_init_wizard(dir: &Path) -> Result<()> {
    crate::banner::for_init()?;
    let home = basamento_core::embed::default_home()?;
    let tags = basamento_core::embed::remote::HttpOllamaTags::default();
    let mut prompts = init_wizard::InquirePrompts;
    init_wizard::run_wizard(dir, None, &mut prompts, &tags, &home, &LiveEffects).map(|_| ())
}

/// Runs `basamento recipe [PATH]`: on a terminal it walks through the wizard with current
/// values preselected; without a terminal it prints the current recipe in words and exits 0.
pub fn cmd_recipe(path: Option<PathBuf>) -> Result<()> {
    let start = match path {
        Some(path) => crate::cwd()?.join(path),
        None => crate::cwd()?,
    };
    let root = collection_root(&start)?;
    let config = basamento_core::config::load(&root)?;
    let home = basamento_core::embed::default_home()?;
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        let answers = recipe::current::answers_from_config(&root, &config);
        return out_line(recipe::describe_answers(&answers, &home));
    }
    let tags = basamento_core::embed::remote::HttpOllamaTags::default();
    let mut prompts = init_wizard::InquirePrompts;
    run_recipe(&root, &config, &mut prompts, &tags, &home, &LiveEffects).map(|_| ())
}

/// Runs the recipe editor against `root` and `current_config`.
pub fn run_recipe(
    root: &Path,
    current_config: &Config,
    prompts: &mut dyn WizardPrompts,
    tags: &dyn OllamaTags,
    home: &Path,
    effects: &dyn RecipeEffects,
) -> Result<RecipeOutcome> {
    let before = recipe::current::answers_from_config(root, current_config);
    let mut after = before.clone();
    let AskOutcome::Completed { runtime_kept } = init_wizard::ask_questions_with(
        prompts,
        tags,
        effects,
        &mut after,
        Some(&before),
        Some(current_config.embed.provider.as_str()),
    )?
    else {
        effects.emit(CANCELLED)?;
        return Ok(RecipeOutcome::Cancelled);
    };
    let raw_provider = current_config.embed.provider.as_str();
    let replaced_provider = (!runtime_kept
        && recipe::current::runtime_option_id(raw_provider).is_none())
    .then_some(raw_provider);
    let diff = recipe::current::changes_with_provider(&before, &after, replaced_provider);
    if diff.is_empty() {
        effects.emit("No changes; basamento.toml was not changed.")?;
        effects.emit(recipe::EVAL_HINT)?;
        return Ok(RecipeOutcome::Unchanged);
    }
    let mut next_config = recipe::apply_answers(current_config, &after);
    if runtime_kept {
        next_config.embed = current_config.embed.clone();
    }
    let verdict = recipe::redo(current_config, &next_config, home);
    effects.emit(&recipe::current::describe_changes(&diff, verdict))?;
    let default_yes = !recipe::current::needs_reindex(verdict);
    let prompt = if default_yes {
        "Write these changes to basamento.toml?"
    } else {
        "This needs re-indexing on the next sync. Write these changes to basamento.toml?"
    };
    match prompts.confirm_default(prompt, default_yes)? {
        Some(true) => {}
        _ => {
            effects.emit(CANCELLED)?;
            return Ok(RecipeOutcome::Cancelled);
        }
    }
    let config = effects.write_changes(root, &before, &after, replaced_provider)?;
    effects.emit(&format!("Updated basamento.toml in {}.", root.display()))?;
    // The short model lines: the wizard prints them once here, and the sync it offers
    // skips its own copy (see `with_wizard_wrap`).
    {
        let described = basamento_core::model_info::describe(root, &config, home);
        let short = basamento_core::model_info::render_short(&described.model, &described.rerank);
        effects.emit(short.trim_end())?;
    }
    offer_sync(prompts, effects, root)?;
    Ok(RecipeOutcome::Written(Box::new(after)))
}

fn offer_sync(
    prompts: &mut dyn WizardPrompts,
    effects: &dyn RecipeEffects,
    root: &Path,
) -> Result<()> {
    match prompts.confirm_default("Sync now?", true)? {
        Some(true) => effects.sync_root(root),
        _ => effects.emit(&format!(
            "Later: run `basamento sync` in {} to apply the changes.",
            root.display()
        )),
    }
}

/// The wizard's side effects on the real machine: terminal output, files, sync and query.
pub struct LiveEffects;

impl WizardEffects for LiveEffects {
    fn emit(&self, text: &str) -> Result<()> {
        out_line(output::wrap_words(text, output::terminal_width()))
    }

    fn write_new(
        &self,
        root: &Path,
        name: Option<&str>,
        answers: &Answers,
    ) -> Result<WizardWritten> {
        let mut registry = crate::load_registry()?;
        let (outcome, name, newly) = collections::init_collection(root, name, &mut registry)?;
        let (InitOutcome::Created { root } | InitOutcome::AlreadyExists { root }) = outcome;
        let config = recipe::write_answers(&root, answers)?;
        // The short lines: the wizard prints them once after the confirm, and the sync
        // it offers skips its own copy (see `with_wizard_wrap`).
        let models = model_lines::for_config_short(&root, &config).unwrap_or_default();
        Ok(WizardWritten {
            root,
            name,
            newly,
            models,
            answers: answers.clone(),
        })
    }

    fn sync_now(&self, written: &WizardWritten) -> Result<()> {
        // Wizard context: sync prose wraps to the terminal and skips the model lines the
        // wizard already printed once; a sync outside the wizard prints as before.
        with_wizard_wrap(|| crate::run_sync(&written.root, None, false, false, false, false))
    }

    fn ask_once(&self, written: &WizardWritten, question: &str) -> Result<()> {
        let search = crate::Search {
            text: question.to_owned(),
            json: false,
            limit: None,
            mode: None,
            no_sync: false,
            no_rerank: false,
            filter: None,
            names: Vec::new(),
            all: false,
            env: None,
            by_document: false,
        };
        let selection = vec![(written.name.clone(), written.root.clone())];
        // Wizard context: the answer wraps to the terminal; a query outside the wizard
        // prints as before.
        with_wizard_wrap(|| crate::run_search(&written.root, &selection, &search)).map(|_| ())
    }
}

impl RecipeEffects for LiveEffects {
    fn write_changes(
        &self,
        root: &Path,
        before: &Answers,
        after: &Answers,
        replaced_provider: Option<&str>,
    ) -> Result<Config> {
        recipe::current::write_changed_answers_with_provider(root, before, after, replaced_provider)
    }

    fn sync_root(&self, root: &Path) -> Result<()> {
        // Wizard context: sync prose wraps to the terminal, and it skips the model lines
        // the recipe already printed once above; a sync outside the wizard prints as before.
        with_wizard_wrap(|| crate::run_sync(root, None, false, false, false, false))
    }
}

#[cfg(test)]
#[path = "recipe_cmd_tests.rs"]
mod tests;
