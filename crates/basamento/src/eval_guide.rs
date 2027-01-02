//! `eval --guide`: walks the person through picking what to compare, runs the same matrix
//! measurement as `eval --matrix`, explains the result in plain words, and offers to save the
//! winner and/or keep `[eval.matrix]` in `basamento.toml`.

use std::path::{Path, PathBuf};

use basamento::output::{self, out_line};
use basamento::progress::ProgressPrinter;
use basamento::prompt::ask;
use basamento_core::config::{self, Config, CONFIG_FILE};
use basamento_core::embed::load_for_collection;
use basamento_core::matrix::cli::{self, Request};
use basamento_core::matrix::guide::{self, Axis, Matrix};
use basamento_core::matrix::{self, grid, table, Outcome, Plan, LIMIT, WEAK_BELOW};
use basamento_core::{collection_root, eval, eval_add, pipeline, recipe, Error, Result};

use super::compare_cmd::qa_source;
use super::eval_wizard::{self, InquireEvalPrompts};
use super::init_wizard::CONFIRM_HELP;

/// Keys that drive a multi-select prompt, shown under it.
pub const MULTI_SELECT_HELP: &str = "↑↓ move · Space toggles · Enter confirms · Esc cancels";

/// Said when the guide stops before running or changing anything.
const CANCELLED: &str = "Cancelled; nothing was run or changed.";

/// Context needed to run the guided comparison assistant.
pub struct GuideCtx<'a> {
    /// Folder of the collection.
    pub root: &'a Path,
    /// Questions file to count, grow, and measure against.
    pub qa_path: &'a Path,
    /// Name of the questions file, for messages.
    pub source: &'a str,
    /// Cutoff: how many results count.
    pub k: usize,
    /// Environment whose index is measured, if set.
    pub env: Option<&'a str>,
    /// Whether both stdin and stdout are attached to a terminal.
    pub terminal: bool,
}

/// Prompts used by the guide. Returning `None` means the person cancelled (Esc or Ctrl-C).
pub trait GuidePrompts {
    /// Asks the person to toggle any number of items from `options`, returning their indices.
    fn multi_select(&mut self, prompt: &str, options: &[String]) -> Result<Option<Vec<usize>>>;
    /// Asks a yes-or-no question with `default` preselected.
    fn confirm(&mut self, prompt: &str, default: bool) -> Result<Option<bool>>;
    /// Shows `text` on the terminal.
    fn emit(&mut self, text: &str) -> Result<()>;
    /// Shows preformatted `text` on the terminal exactly as given, without wrapping, for
    /// the comparison table whose columns wrapping would split.
    fn emit_pre(&mut self, text: &str) -> Result<()> {
        self.emit(text)
    }
}

/// Side effects performed by the guide, separated so tests drive it without models or TTYs.
pub trait GuideEffects {
    /// Counts the questions currently in `qa_path`.
    fn count_questions(&self, qa_path: &Path) -> Result<usize>;
    /// Runs the add-questions assistant and returns the new total question count.
    fn add_questions(&self, root: &Path, qa_path: &Path) -> Result<usize>;
    /// Loads the collection's configuration for `env`.
    fn load_config(&self, root: &Path, env: Option<&str>) -> Result<Config>;
    /// Reads the raw text of `qa_path`.
    fn read_qa(&self, qa_path: &Path) -> Result<String>;
    /// Runs the matrix via `matrix::cli::run_with_matrix`.
    fn run_matrix(
        &self,
        request: &Request<'_>,
        matrix: &Matrix,
        before: &mut dyn FnMut(&Plan),
    ) -> Result<Outcome>;
    /// Saves the winning recipe to `basamento.toml`. Returns its label, or `None` if current.
    fn write_winner(&self, root: &Path, outcome: &Outcome) -> Result<Option<String>>;
    /// Saves the chosen `[eval.matrix]` to `basamento.toml`.
    fn write_matrix(&self, root: &Path, matrix: &Matrix) -> Result<()>;
}

/// Terminal prompts backed by `inquire`, matching the init wizard's style.
pub struct InquireGuidePrompts;

impl GuidePrompts for InquireGuidePrompts {
    fn multi_select(&mut self, prompt: &str, options: &[String]) -> Result<Option<Vec<usize>>> {
        let width = output::terminal_width();
        let wrapped_prompt = output::wrap_words(prompt, width);
        let wrapped_help = output::wrap_words(MULTI_SELECT_HELP, width);
        match inquire::MultiSelect::new(&wrapped_prompt, options.to_vec())
            .with_help_message(&wrapped_help)
            .with_formatter(&|choices| {
                choices
                    .iter()
                    .map(|choice| recipe::format::option_name(choice.value))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .raw_prompt()
        {
            Ok(choices) => Ok(Some(choices.into_iter().map(|c| c.index).collect())),
            Err(
                inquire::InquireError::OperationCanceled
                | inquire::InquireError::OperationInterrupted,
            ) => Ok(None),
            Err(other) => Err(Error::Internal(format!(
                "the guide question failed: {other}"
            ))),
        }
    }

    fn confirm(&mut self, prompt: &str, default: bool) -> Result<Option<bool>> {
        let width = output::terminal_width();
        let wrapped_prompt = output::wrap_words(prompt, width);
        let wrapped_help = output::wrap_words(CONFIRM_HELP, width);
        match inquire::Confirm::new(&wrapped_prompt)
            .with_default(default)
            .with_help_message(&wrapped_help)
            .prompt()
        {
            Ok(answer) => Ok(Some(answer)),
            Err(
                inquire::InquireError::OperationCanceled
                | inquire::InquireError::OperationInterrupted,
            ) => Ok(None),
            Err(other) => Err(Error::Internal(format!(
                "the guide question failed: {other}"
            ))),
        }
    }

    fn emit(&mut self, text: &str) -> Result<()> {
        out_line(output::wrap_words(text, output::terminal_width()))
    }

    fn emit_pre(&mut self, text: &str) -> Result<()> {
        output::out(text)
    }
}

/// Real side effects wired to the collection, the matrix runner and `basamento.toml`.
pub struct LiveGuideEffects;

impl GuideEffects for LiveGuideEffects {
    fn count_questions(&self, qa_path: &Path) -> Result<usize> {
        Ok(eval::load_questions(qa_path)?.len())
    }

    fn add_questions(&self, root: &Path, qa_path: &Path) -> Result<usize> {
        let config = config::load(root)?;
        let store = pipeline::open_collection_store(root, None)?;
        let mut progress = ProgressPrinter::default();
        let mut embedder = load_for_collection(root, None, &config.embed, &mut |event| {
            progress.print(&event)
        })?;
        let mut prompts = InquireEvalPrompts;
        let ctx = eval_add::AddCtx {
            root,
            qa_path,
            store: store.as_ref(),
            config: &config,
            embedder: embedder.as_mut(),
            terminal: eval_wizard::terminal_present(),
        };
        eval_add::run_add(ctx, &mut prompts)?;
        Ok(eval::load_questions(qa_path)?.len())
    }

    fn load_config(&self, root: &Path, env: Option<&str>) -> Result<Config> {
        config::load_env(root, env)
    }

    fn read_qa(&self, qa_path: &Path) -> Result<String> {
        std::fs::read_to_string(qa_path).map_err(|source| Error::Io {
            path: qa_path.to_path_buf(),
            source,
        })
    }

    fn run_matrix(
        &self,
        request: &Request<'_>,
        matrix: &Matrix,
        before: &mut dyn FnMut(&Plan),
    ) -> Result<Outcome> {
        let mut progress = ProgressPrinter::default();
        cli::run_with_matrix(
            request,
            matrix,
            &mut |event| progress.print(&event),
            before,
            &mut ask,
        )
    }

    fn write_winner(&self, root: &Path, outcome: &Outcome) -> Result<Option<String>> {
        cli::write_winner(root, outcome)
    }

    fn write_matrix(&self, root: &Path, matrix: &Matrix) -> Result<()> {
        matrix::write::write_matrix(&root.join(CONFIG_FILE), matrix)
    }
}

/// Entry point for `basamento eval --guide`.
pub fn cmd_guide(set: Option<PathBuf>, k: usize, env: Option<&str>) -> Result<()> {
    let here = crate::cwd()?;
    let root = collection_root(&here)?;
    config::load_env(&root, env)?;
    let source = qa_source(set.as_ref());
    let qa_path = eval_wizard::qa_path_for(&root, set, &here);
    let ctx = GuideCtx {
        root: &root,
        qa_path: &qa_path,
        source: &source,
        k,
        env,
        terminal: eval_wizard::terminal_present(),
    };
    let mut prompts = InquireGuidePrompts;
    run_guide(&ctx, &mut prompts, &LiveGuideEffects)
}

/// Runs the guided comparison assistant.
pub fn run_guide(
    ctx: &GuideCtx<'_>,
    prompts: &mut dyn GuidePrompts,
    effects: &dyn GuideEffects,
) -> Result<()> {
    if !ctx.terminal {
        return Err(Error::Eval(
            "eval --guide needs a terminal; use `basamento eval --matrix` with [eval.matrix] in basamento.toml"
                .to_owned(),
        ));
    }
    if !ensure_questions(ctx, prompts, effects)? {
        return Ok(());
    }
    let Some(matrix) = choose_matrix(prompts)? else {
        return Ok(());
    };
    let combos = grid::count(&matrix)
        .ok_or_else(|| Error::Eval("the matrix has too many combinations to count".to_owned()))?;
    if combos > LIMIT {
        return Err(Error::Eval(format!(
            "the chosen settings give {combos} combinations, above the limit of {LIMIT}: select fewer values or run `basamento eval --matrix --max-combinations {combos}`"
        )));
    }
    let Some(true) = prompts.confirm(&format!("Run {combos} combinations now?"), true)? else {
        prompts.emit(CANCELLED)?;
        return Ok(());
    };
    let current = effects.load_config(ctx.root, ctx.env)?;
    let qa = effects.read_qa(ctx.qa_path)?;
    let request = Request {
        root: ctx.root,
        env: ctx.env,
        source: ctx.source,
        qa: &qa,
        k: ctx.k,
        max_combinations: None,
    };
    let mut shown = Ok(());
    let outcome = effects.run_matrix(&request, &matrix, &mut |plan| {
        if shown.is_ok() {
            shown = prompts.emit(&cli::describe(plan));
        }
    })?;
    shown?;
    prompts.emit_pre(&table::render_for_width(&outcome, output::terminal_width()))?;
    prompts.emit(&guide::summarize(&outcome, &current))?;
    if !offer_save_winner(ctx.root, &outcome, prompts, effects)? {
        return Ok(());
    }
    offer_keep_matrix(ctx.root, &matrix, prompts, effects)?;
    prompts.emit(recipe::EVAL_HINT)
}

/// Checks the question count and starts or offers the add-questions assistant.
/// Returns `false` when the guide should stop.
fn ensure_questions(
    ctx: &GuideCtx<'_>,
    prompts: &mut dyn GuidePrompts,
    effects: &dyn GuideEffects,
) -> Result<bool> {
    let count = effects.count_questions(ctx.qa_path)?;
    if count == 0 {
        prompts.emit("No questions yet; starting the add-questions assistant.")?;
        let after = effects.add_questions(ctx.root, ctx.qa_path)?;
        if after == 0 {
            prompts.emit("No questions were added, so there is nothing to compare.")?;
            return Ok(false);
        }
        return Ok(true);
    }
    if count < WEAK_BELOW {
        prompts.emit(&format!(
            "Only {count} questions (fewer than {WEAK_BELOW}): the comparison will be weak."
        ))?;
        match prompts.confirm("Add more questions before comparing?", true)? {
            None => {
                prompts.emit(CANCELLED)?;
                return Ok(false);
            }
            Some(true) => {
                let after = effects.add_questions(ctx.root, ctx.qa_path)?;
                if after == 0 {
                    prompts.emit("No questions available, so there is nothing to compare.")?;
                    return Ok(false);
                }
            }
            Some(false) => {}
        }
    }
    Ok(true)
}

/// Prompts for which axes and values to compare, returning `None` when cancelled or empty.
fn choose_matrix(prompts: &mut dyn GuidePrompts) -> Result<Option<Matrix>> {
    let axis_labels: Vec<String> = guide::ALL
        .iter()
        .map(|axis| guide::axis_label(*axis))
        .collect();
    let Some(selected_axes) = prompts.multi_select("What do you want to compare?", &axis_labels)?
    else {
        prompts.emit(CANCELLED)?;
        return Ok(None);
    };
    let axes: Vec<Axis> = selected_axes
        .into_iter()
        .filter_map(|index| guide::ALL.get(index).copied())
        .collect();
    if axes.is_empty() {
        prompts.emit("Nothing selected; nothing was run or changed.")?;
        return Ok(None);
    }
    let mut chosen = Vec::new();
    for axis in axes {
        let items = guide::choices(axis);
        let labels: Vec<String> = items.iter().map(|item| item.label.clone()).collect();
        let prompt = format!("Which values for {}?", guide::axis_key(axis));
        let Some(selected_values) = prompts.multi_select(&prompt, &labels)? else {
            prompts.emit(CANCELLED)?;
            return Ok(None);
        };
        let values: Vec<String> = selected_values
            .into_iter()
            .filter_map(|index| items.get(index).map(|item| item.value.clone()))
            .collect();
        chosen.push((axis, values));
    }
    let matrix = guide::build_matrix(&chosen);
    if matrix.is_empty() {
        prompts.emit("No values selected; nothing was run or changed.")?;
        return Ok(None);
    }
    Ok(Some(matrix))
}

/// Refuses saving under `WEAK_BELOW` questions (without offering force); otherwise offers to
/// save the winner. Returns `false` if the person cancelled.
fn offer_save_winner(
    root: &Path,
    outcome: &Outcome,
    prompts: &mut dyn GuidePrompts,
    effects: &dyn GuideEffects,
) -> Result<bool> {
    if outcome.winner.is_none() {
        return Ok(true);
    }
    if outcome.questions < WEAK_BELOW {
        prompts.emit(&guide::weak_save_refusal(outcome.questions))?;
        return Ok(true);
    }
    match prompts.confirm("Save the winning recipe to basamento.toml?", false)? {
        None => {
            prompts.emit("Cancelled; basamento.toml was not changed.")?;
            Ok(false)
        }
        Some(true) => {
            match effects.write_winner(root, outcome)? {
                Some(label) => prompts.emit(&format!("saved to basamento.toml: {label}"))?,
                None => prompts.emit("nothing changed: basamento.toml already holds the winner")?,
            }
            Ok(true)
        }
        Some(false) => Ok(true),
    }
}

/// Offers to save `[eval.matrix]` to `basamento.toml` (default: no).
fn offer_keep_matrix(
    root: &Path,
    matrix: &Matrix,
    prompts: &mut dyn GuidePrompts,
    effects: &dyn GuideEffects,
) -> Result<()> {
    match prompts.confirm(
        "Keep this [eval.matrix] in basamento.toml for future runs?",
        false,
    )? {
        Some(true) => {
            effects.write_matrix(root, matrix)?;
            prompts.emit("Saved [eval.matrix] to basamento.toml.")
        }
        Some(false) | None => prompts.emit("Left [eval.matrix] unchanged."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    use basamento_core::matrix::Row;
    use clap::Parser;

    struct ScriptedPrompts {
        multi: VecDeque<Option<Vec<usize>>>,
        confirms: VecDeque<Option<bool>>,
        confirm_prompts: Vec<String>,
        confirm_defaults: Vec<bool>,
        emitted: Vec<String>,
        multi_options: Vec<Vec<String>>,
    }

    impl ScriptedPrompts {
        fn new(multi: Vec<Option<Vec<usize>>>, confirms: Vec<Option<bool>>) -> Self {
            Self {
                multi: multi.into(),
                confirms: confirms.into(),
                confirm_prompts: Vec::new(),
                confirm_defaults: Vec::new(),
                emitted: Vec::new(),
                multi_options: Vec::new(),
            }
        }
    }

    impl GuidePrompts for ScriptedPrompts {
        fn multi_select(
            &mut self,
            _prompt: &str,
            options: &[String],
        ) -> Result<Option<Vec<usize>>> {
            self.multi_options.push(options.to_vec());
            Ok(self.multi.pop_front().unwrap_or(None))
        }

        fn confirm(&mut self, prompt: &str, default: bool) -> Result<Option<bool>> {
            self.confirm_prompts.push(prompt.to_owned());
            self.confirm_defaults.push(default);
            Ok(self.confirms.pop_front().unwrap_or(None))
        }

        fn emit(&mut self, text: &str) -> Result<()> {
            self.emitted.push(text.to_owned());
            Ok(())
        }
    }

    struct FakeEffects {
        initial_questions: usize,
        after_add_questions: usize,
        added_calls: RefCell<usize>,
        ran_matrix: RefCell<Option<Matrix>>,
        winner_saved: RefCell<usize>,
        matrix_saved: RefCell<Option<Matrix>>,
        outcome_questions: usize,
    }

    impl FakeEffects {
        fn new(initial: usize, after_add: usize, outcome_questions: usize) -> Self {
            Self {
                initial_questions: initial,
                after_add_questions: after_add,
                added_calls: RefCell::new(0),
                ran_matrix: RefCell::new(None),
                winner_saved: RefCell::new(0),
                matrix_saved: RefCell::new(None),
                outcome_questions,
            }
        }
    }

    impl GuideEffects for FakeEffects {
        fn count_questions(&self, _qa_path: &Path) -> Result<usize> {
            Ok(self.initial_questions)
        }

        fn add_questions(&self, _root: &Path, _qa_path: &Path) -> Result<usize> {
            *self.added_calls.borrow_mut() += 1;
            Ok(self.after_add_questions)
        }

        fn load_config(&self, _root: &Path, _env: Option<&str>) -> Result<Config> {
            Ok(Config::default())
        }

        fn read_qa(&self, _qa_path: &Path) -> Result<String> {
            Ok(String::new())
        }

        fn run_matrix(
            &self,
            _request: &Request<'_>,
            matrix: &Matrix,
            before: &mut dyn FnMut(&Plan),
        ) -> Result<Outcome> {
            *self.ran_matrix.borrow_mut() = Some(matrix.clone());
            before(&Plan {
                grid: grid::Grid {
                    valid: Vec::new(),
                    invalid: Vec::new(),
                },
                chunk_sets: 2,
                embed_sets: 1,
                tokens: 100,
                questions: Vec::new(),
                downloads: Vec::new(),
                hash: "abc".to_owned(),
            });
            let fixed = guide::build_matrix(&[(Axis::ChunkStrategy, vec!["fixed".to_owned()])])
                .remove("chunk.strategy")
                .and_then(|mut values| values.pop())
                .expect("fixed value");
            Ok(Outcome {
                k: 5,
                questions: self.outcome_questions,
                weak: self.outcome_questions < WEAK_BELOW,
                invalid: Vec::new(),
                rows: vec![Row {
                    settings: vec![("chunk.strategy".to_owned(), fixed)],
                    label: "chunk.strategy=fixed".to_owned(),
                    recall: 0.9,
                    mrr: 0.8,
                    ndcg: 0.85,
                    interval: (0.0, 0.0),
                    tied: true,
                    p50_ms: Some(12.0),
                    p95_ms: Some(15.0),
                    passages: 20,
                    index_bytes: 2048,
                    same_as: None,
                }],
                winner: Some(0),
            })
        }

        fn write_winner(&self, _root: &Path, _outcome: &Outcome) -> Result<Option<String>> {
            *self.winner_saved.borrow_mut() += 1;
            Ok(Some("chunk.strategy=fixed".to_owned()))
        }

        fn write_matrix(&self, _root: &Path, matrix: &Matrix) -> Result<()> {
            *self.matrix_saved.borrow_mut() = Some(matrix.clone());
            Ok(())
        }
    }

    fn ctx(dir: &Path, terminal: bool) -> GuideCtx<'_> {
        GuideCtx {
            root: dir,
            qa_path: dir,
            source: "eval/qa.jsonl",
            k: 5,
            env: None,
            terminal,
        }
    }

    fn eval_flag(args: &[&str]) -> std::result::Result<crate::Command, clap::Error> {
        let mut full = vec!["basamento", "eval"];
        full.extend(args);
        crate::Cli::try_parse_from(full).map(|cli| cli.command)
    }

    #[test]
    fn non_terminal_stops_and_names_eval_matrix() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let mut prompts = ScriptedPrompts::new(vec![], vec![]);
        let effects = FakeEffects::new(30, 30, 30);
        let err = run_guide(&ctx(dir.path(), false), &mut prompts, &effects)
            .expect_err("non-tty must error");
        assert!(err.to_string().contains("eval --matrix"), "{err}");
        assert!(effects.ran_matrix.borrow().is_none());
    }

    #[test]
    fn zero_questions_starts_add_assistant_and_stops_when_still_zero() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let mut prompts = ScriptedPrompts::new(vec![], vec![]);
        let effects = FakeEffects::new(0, 0, 0);
        run_guide(&ctx(dir.path(), true), &mut prompts, &effects).expect("stops cleanly");
        assert_eq!(*effects.added_calls.borrow(), 1);
        assert!(effects.ran_matrix.borrow().is_none());
        assert!(
            prompts
                .emitted
                .iter()
                .any(|line| line.contains("No questions were added")),
            "{:?}",
            prompts.emitted
        );
    }

    #[test]
    fn under_thirty_warns_offers_add_and_refuses_save_without_force() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        // Decline adding more, pick axis 0 (chunk.strategy), pick values [0, 2], run=true, keep_matrix=false
        let mut prompts = ScriptedPrompts::new(
            vec![Some(vec![0]), Some(vec![0, 2])],
            vec![Some(false), Some(true), Some(false)],
        );
        let effects = FakeEffects::new(10, 10, 10);
        run_guide(&ctx(dir.path(), true), &mut prompts, &effects).expect("runs");
        assert!(effects.ran_matrix.borrow().is_some());
        assert_eq!(*effects.winner_saved.borrow(), 0);
        assert!(effects.matrix_saved.borrow().is_none());
        assert!(
            prompts.emitted.iter().any(|line| line.contains("weak")),
            "{:?}",
            prompts.emitted
        );
        let refusal = prompts
            .emitted
            .iter()
            .find(|line| line.contains("Cannot save the winner"))
            .expect("weak save refusal emitted");
        assert!(refusal.contains("10 questions"), "{refusal}");
        assert!(refusal.contains("20 more"), "{refusal}");
        assert!(!refusal.to_ascii_lowercase().contains("force"), "{refusal}");
        assert!(
            !prompts
                .confirm_prompts
                .iter()
                .any(|p| p.contains("Save the winning recipe")),
            "must not ask to save under 30: {:?}",
            prompts.confirm_prompts
        );
    }

    #[test]
    fn over_limit_combinations_is_refused() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        // 4 strategies * 3 modes * 2 reranks * 3 models = 72 > 64
        let mut prompts = ScriptedPrompts::new(
            vec![
                Some(vec![0, 1, 2, 3]),
                Some(vec![0, 1, 2, 3]),
                Some(vec![0, 1, 2]),
                Some(vec![0, 1]),
                Some(vec![0, 1, 2]),
            ],
            vec![],
        );
        let effects = FakeEffects::new(30, 30, 30);
        let err = run_guide(&ctx(dir.path(), true), &mut prompts, &effects)
            .expect_err("72 combinations exceeds 64");
        assert!(err.to_string().contains("72"), "{err}");
        assert!(err.to_string().contains("64"), "{err}");
        assert!(effects.ran_matrix.borrow().is_none());
    }

    #[test]
    fn thirty_questions_runs_summarizes_and_saves_winner_and_matrix() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        // Pick chunk.strategy [0, 2]; confirm run=true, save_winner=true, keep_matrix=true
        let mut prompts = ScriptedPrompts::new(
            vec![Some(vec![0]), Some(vec![0, 2])],
            vec![Some(true), Some(true), Some(true)],
        );
        let effects = FakeEffects::new(30, 30, 30);
        run_guide(&ctx(dir.path(), true), &mut prompts, &effects).expect("runs");
        assert_eq!(*effects.winner_saved.borrow(), 1);
        assert!(effects.matrix_saved.borrow().is_some());
        assert_eq!(prompts.confirm_defaults.last(), Some(&false));
        assert!(
            prompts.emitted.iter().any(|l| l.contains("matrix:")),
            "emits describe: {:?}",
            prompts.emitted
        );
        assert!(
            prompts.emitted.iter().any(|l| l.contains("nDCG@5")),
            "emits table: {:?}",
            prompts.emitted
        );
        assert!(
            prompts
                .emitted
                .iter()
                .any(|l| l.contains("Winner: chunk.strategy=fixed")),
            "emits summary: {:?}",
            prompts.emitted
        );
        assert!(
            prompts
                .emitted
                .iter()
                .any(|l| l.contains("saved to basamento.toml")),
            "{:?}",
            prompts.emitted
        );
    }

    #[test]
    fn narrow_terminal_reflows_the_table_with_settings_above_figures() {
        use basamento::output::terminal_width;
        let dir = tempfile::TempDir::new().expect("temp dir");
        // Pick chunk.strategy [0, 2]; confirm run=true, save_winner=false, keep_matrix=false
        let mut prompts = ScriptedPrompts::new(
            vec![Some(vec![0]), Some(vec![0, 2])],
            vec![Some(true), Some(false), Some(false)],
        );
        let effects = FakeEffects::new(30, 30, 30);
        run_guide(&ctx(dir.path(), true), &mut prompts, &effects).expect("runs");
        let width = terminal_width();
        let table = prompts
            .emitted
            .iter()
            .find(|line| line.contains("nDCG@5"))
            .expect("table emitted");
        for line in table.lines() {
            assert!(
                line.chars().count() <= width,
                "width {width} exceeded by ({}): {line}",
                line.chars().count()
            );
        }
        assert!(
            table
                .lines()
                .any(|line| line.contains("chunk.strategy=fixed") && !line.contains("0.9")),
            "settings must sit on their own line:\n{table}"
        );
    }

    #[test]
    fn choosing_embed_model_shows_eval_hint_and_tradeoff_labels() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        // Pick the embedding model axis (index 3) with both compared values; run, skip saving.
        let mut prompts = ScriptedPrompts::new(
            vec![Some(vec![3]), Some(vec![0, 1])],
            vec![Some(true), Some(false), Some(false)],
        );
        let effects = FakeEffects::new(30, 30, 30);
        run_guide(&ctx(dir.path(), true), &mut prompts, &effects).expect("runs");
        assert_eq!(
            prompts
                .emitted
                .iter()
                .filter(|line| line.contains(recipe::EVAL_HINT))
                .count(),
            1,
            "{:?}",
            prompts.emitted
        );
        assert_eq!(
            prompts.emitted.last().map(String::as_str),
            Some(recipe::EVAL_HINT),
            "{:?}",
            prompts.emitted
        );
        let axes = prompts.multi_options.first().expect("axis options");
        assert!(
            axes.iter()
                .all(|label| !label.contains(recipe::MEASURED_MACHINE)),
            "{axes:?}"
        );
        let values = prompts.multi_options.get(1).expect("value options");
        assert!(
            values
                .iter()
                .any(|label| label.contains(recipe::MODEL_TRADEOFF_SMALL.trim_end_matches('.'))),
            "{values:?}"
        );
        assert!(
            values
                .iter()
                .any(|label| label.contains(recipe::MODEL_TRADEOFF_BASE.trim_end_matches('.'))),
            "{values:?}"
        );
        assert!(
            prompts.emitted.iter().any(|line| line.contains("Winner:")),
            "{:?}",
            prompts.emitted
        );
        assert!(effects.matrix_saved.borrow().is_none());
    }

    #[test]
    fn declining_keep_matrix_leaves_file_unchanged() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let toml_path = dir.path().join(CONFIG_FILE);
        let original = "[retrieve]\nmode = \"hybrid\"\n";
        std::fs::write(&toml_path, original).expect("write config");
        // Pick chunk.strategy [0, 2]; confirm run=true, save_winner=false, keep_matrix=false
        let mut prompts = ScriptedPrompts::new(
            vec![Some(vec![0]), Some(vec![0, 2])],
            vec![Some(true), Some(false), Some(false)],
        );
        let effects = FakeEffects::new(30, 30, 30);
        run_guide(&ctx(dir.path(), true), &mut prompts, &effects).expect("runs");
        assert_eq!(*effects.winner_saved.borrow(), 0);
        assert!(effects.matrix_saved.borrow().is_none());
        assert_eq!(std::fs::read_to_string(&toml_path).expect("read"), original);
    }

    #[test]
    fn guide_flag_parses_and_conflicts_with_other_eval_flags() {
        let crate::Command::Eval { guide, .. } = eval_flag(&["--guide"]).expect("parses") else {
            panic!("eval parses to eval");
        };
        assert!(guide);
        for args in [
            vec!["--guide", "--failures"],
            vec!["--guide", "--json"],
            vec!["--guide", "--min-recall", "0.5"],
            vec!["--guide", "--matrix"],
            vec!["--guide", "--compare", "local", "prod"],
            vec!["--guide", "--add-questions"],
        ] {
            assert!(eval_flag(&args).is_err(), "{args:?} must conflict");
        }
    }
}
