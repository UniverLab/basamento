//! `eval --matrix` as the command line runs it: loads the models each combination names, runs
//! the matrix and describes the plan before it starts.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use super::{plan, run, table, Deps, Outcome, Plan, WEAK_BELOW};
use crate::config::{self, Embed, Retrieve};
use crate::embed::{load_for_collection, Embedder};
use crate::error::Result;
use crate::prompt::{Answer, Prompt};
use crate::rerank::{self, Reranker};
use crate::Progress;

/// What the command line asks for.
pub struct Request<'a> {
    /// Folder of the collection.
    pub root: &'a Path,
    /// Environment to use, if the config names several.
    pub env: Option<&'a str>,
    /// Name of the questions file, for messages.
    pub source: &'a str,
    /// Text of the questions file.
    pub qa: &'a str,
    /// How many hits to score per question.
    pub k: usize,
    /// Upper bound on combinations to try, if set.
    pub max_combinations: Option<usize>,
}

/// Runs the matrix of the collection's `[eval.matrix]`. `before` is told the plan first, so the
/// caller can say what will run; `progress` gets the loads and the syncs of each combination.
pub fn run_command(
    request: &Request<'_>,
    progress: &mut dyn FnMut(Progress),
    before: &mut dyn FnMut(&Plan),
    approve: &mut dyn FnMut(&Prompt) -> Answer,
) -> Result<Outcome> {
    let base = config::load_env(request.root, request.env)?;
    run_with_matrix(request, &base.eval.matrix, progress, before, approve)
}

/// Runs the given `matrix` over `request`. `before` is told the plan first, so the caller can
/// say what will run; `progress` gets the loads and the syncs of each combination.
pub fn run_with_matrix(
    request: &Request<'_>,
    matrix: &BTreeMap<String, Vec<toml::Value>>,
    progress: &mut dyn FnMut(Progress),
    before: &mut dyn FnMut(&Plan),
    approve: &mut dyn FnMut(&Prompt) -> Answer,
) -> Result<Outcome> {
    let Request {
        root,
        env,
        source,
        qa,
        k,
        max_combinations,
    } = *request;
    let plan = plan(root, env, source, qa, matrix, max_combinations)?;
    before(&plan);
    let shared = RefCell::new(progress);
    let mut relay = |event: Progress| (*shared.borrow_mut())(event);
    let mut embed_fn = |embed: &Embed| -> Result<Box<dyn Embedder>> {
        let loaded: Box<dyn Embedder> = load_for_collection(root, env, embed, &mut |event| {
            (*shared.borrow_mut())(event);
        })?;
        Ok(loaded)
    };
    let mut rerank_fn = |retrieve: &Retrieve| -> Result<Option<Box<dyn Reranker>>> {
        rerank::for_command(root, retrieve, false, &mut |event| {
            (*shared.borrow_mut())(event);
        })
    };
    let deps = Deps {
        embedder: &mut embed_fn,
        reranker: &mut rerank_fn,
        progress: &mut relay,
        assume_yes: false,
        approve,
    };
    run(root, env, &plan, k, deps)
}

/// The plan as one paragraph of text, printed before the matrix starts.
#[must_use]
pub fn describe(plan: &Plan) -> String {
    let invalid = plan.grid.invalid.len();
    let mut text = format!(
        "matrix: {} combinations ({invalid} invalid), {} chunking and {} embedding settings, each computed once and shared; about {} tokens to embed in all\n",
        plan.grid.valid.len() + invalid,
        plan.chunk_sets,
        plan.embed_sets,
        plan.tokens,
    );
    for (name, size) in &plan.downloads {
        text.push_str(&format!(
            "  download on first use: {name} ({size} bytes, not yet on this machine)\n"
        ));
    }
    for combo in &plan.grid.invalid {
        text.push_str(&format!(
            "  invalid: {} ({})\n",
            super::grid::label(&combo.settings),
            combo.reason
        ));
    }
    text
}

/// Saves the winner's settings into the `basamento.toml` of `root`, then checks that it still reads.
/// When the winner is already what the file holds (including an empty matrix, which measures the
/// current recipe), nothing is written and `None` is returned, so the caller says so.
pub fn write_winner(root: &Path, outcome: &Outcome) -> Result<Option<String>> {
    let Some(index) = outcome.winner else {
        return Ok(None);
    };
    let Some(row) = outcome.rows.get(index) else {
        return Ok(None);
    };
    if settings_are_current(root, &row.settings)? {
        return Ok(None);
    }
    super::write::write_winner(&root.join(config::CONFIG_FILE), &row.settings)?;
    config::load(root)?;
    // The row's label also names the PDF reader it read with, which is not written.
    Ok(Some(super::grid::label(&row.settings)))
}

/// Whether `--write` would leave the file alone: no winner, or the winner already matches
/// the file (an empty matrix always matches, since it measures the current recipe).
pub fn winner_is_current(root: &Path, outcome: &Outcome) -> Result<bool> {
    let Some(index) = outcome.winner else {
        return Ok(true);
    };
    let Some(row) = outcome.rows.get(index) else {
        return Ok(true);
    };
    settings_are_current(root, &row.settings)
}

/// Whether `settings` already match the file: applying them to the current settings changes
/// nothing (an empty matrix always matches, since it measures the current recipe).
fn settings_are_current(root: &Path, settings: &[super::grid::Setting]) -> Result<bool> {
    if settings.is_empty() {
        return Ok(true);
    }
    let base = config::load(root)?;
    let matrix: BTreeMap<String, Vec<toml::Value>> = settings
        .iter()
        .map(|(key, value)| (key.clone(), vec![value.clone()]))
        .collect();
    let grid = super::grid::expand(&root.join(config::CONFIG_FILE), &base, &matrix)?;
    let Some(combo) = grid.valid.first() else {
        return Ok(false);
    };
    let mut base = base;
    base.eval = crate::config::Eval::default();
    Ok(combo.config == base)
}

/// Why `eval --matrix --write` must leave `basamento.toml` alone: a weak comparison
/// (fewer than `WEAK_BELOW` questions) whose winner would change the file needs `--force`
/// to be saved. Returns the refusal to print, or `None` when the write may proceed (or
/// there is nothing to save, including a winner the file already holds).
pub fn write_refused(
    root: &Path,
    outcome: &Outcome,
    write: bool,
    force: bool,
) -> Result<Option<String>> {
    if !write || force || !outcome.weak {
        return Ok(None);
    }
    if winner_is_current(root, outcome)? {
        return Ok(None);
    }
    Ok(Some(refusal_message(outcome)))
}

/// The refusal of a weak `--write`: how many questions were asked, how many more reaching
/// `WEAK_BELOW` takes, and that `--force` writes anyway.
#[must_use]
pub fn refusal_message(outcome: &Outcome) -> String {
    let missing = WEAK_BELOW.saturating_sub(outcome.questions);
    format!(
        "refusing: {} questions, {missing} more needed to reach {WEAK_BELOW}; rerun with --force to write anyway",
        outcome.questions
    )
}

/// The table or the JSON document of `outcome`, as the command prints it. `written` says
/// whether `--write` saved the winner, for the `--json` document.
#[must_use]
pub fn rendered(outcome: &Outcome, json: bool, written: bool) -> String {
    if json {
        table::to_json(outcome, written).to_string()
    } else {
        table::render(outcome)
    }
}
