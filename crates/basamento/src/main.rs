//! The `basamento` command: parses arguments and prints. All behaviour is in the library.
//!
//! Exit codes: 0 success, 1 error (under `--json`, the error is printed as JSON on
//! stdout), 2 wrong usage.

#![cfg_attr(
    test,
    allow(
        clippy::string_slice,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap
    )
)]

use std::cell::RefCell;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::SystemTime;

use basamento::mcp::config::{config_text, Client};
use basamento::mcp::{serve_stdio, CachedLoader};
use basamento::output::{
    err, err_line, is_stdout_error, out, out_line, stdout_exit, wizard_wrap, wrap_for_wizard,
};
use basamento::progress::ProgressPrinter;
use basamento::prompt::ask;
use basamento_core::canopy;
use basamento_core::embed::{load_for_collection, FreshLoader};
use basamento_core::eval;
use basamento_core::import;
use basamento_core::registry::{self, Registry};
use basamento_core::rerank;
use basamento_core::summary::sync_summary;
use basamento_core::{
    collection_root, collections, error_json, multi, problem_error_json, to_json, Error,
    InitOutcome, Mode, Result,
};
mod banner;
mod compare_cmd;
mod eval_guide;
mod eval_wizard;
mod init_wizard;
mod listing;
mod matrix_cmd;
mod model_lines;
mod recipe_cmd;
mod skill;
mod watch_cmd;
use clap::{Parser, Subcommand, ValueEnum};
use listing::{print_collections, print_freshness, print_hits};

#[derive(Parser)]
#[command(
    name = "basamento",
    version,
    about = "A declarative RAG engine whose recipes you compare with your own questions, from the terminal or from an agent."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum CacheAction {
    /// Remove the cache entries that no index of the collection uses, and say how much it freed
    Prune,
}

#[derive(Subcommand)]
enum Command {
    /// Start a collection in a folder: writes basamento.toml and .basamento/, and registers it
    #[command(alias = "init")]
    Setup {
        /// Folder to start in (default: the current folder)
        path: Option<PathBuf>,
        /// Name of the collection (default: the folder's name)
        #[arg(long)]
        name: Option<String>,
        /// Skip the setup wizard and write the default settings at once
        #[arg(long)]
        yes: bool,
    },
    /// Show or change the recipe of an existing collection
    Recipe {
        /// Folder of the collection (default: the current folder)
        path: Option<PathBuf>,
    },
    /// Keep the collections up to date while their files change, printing each update
    Watch {
        /// Collections to watch (default: every registered one)
        names: Vec<String>,
        /// Environment whose [env.NAME] source and store replace the base ones
        #[arg(long, value_name = "NAME")]
        env: Option<String>,
        /// Install a service of the user that runs `watch` at logon (systemd, launchd or a
        /// logon task); nothing is installed without this flag
        #[arg(long, conflicts_with_all = ["names", "env", "uninstall"])]
        install: bool,
        /// Stop and remove the service installed with --install
        #[arg(long, conflicts_with_all = ["names", "env"])]
        uninstall: bool,
    },
    /// Read the Markdown, text and PDF files of the collection and bring the index up to date
    Sync {
        /// Environment whose [env.NAME] source and store replace the base ones
        #[arg(long, value_name = "NAME")]
        env: Option<String>,
        /// Say what a sync would reuse and compute, and the tokens it would embed; write
        /// nothing and call no model
        #[arg(long)]
        dry_run: bool,
        /// Print the dry run as one JSON document (with --dry-run)
        #[arg(long, requires = "dry_run")]
        json: bool,
        /// Confirm sending the text to a remote embedding service without asking
        #[arg(long)]
        yes: bool,
        /// Let a remote source that lists no files remove the files the index holds
        #[arg(long)]
        allow_empty: bool,
    },
    /// Show what the cache holds per stage; `cache prune` removes the entries no index uses
    Cache {
        #[command(subcommand)]
        action: Option<CacheAction>,
    },
    /// Start a collection in each folder Canopy indexes, carry its exclusions over and sync
    /// them. Reads Canopy's folder only and asks before doing anything. Safe to run again.
    Import {
        /// What to import from
        #[arg(value_enum)]
        source: Source,
        /// Do not ask; start the import at once
        #[arg(long)]
        yes: bool,
        /// Only show the plan; change nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Print the settings the collection resolves to, with every default filled in
    Config {
        /// Print one JSON document instead of the TOML text
        #[arg(long)]
        json: bool,
        /// Environment whose [env.NAME] sections replace the base ones
        #[arg(long, value_name = "NAME")]
        env: Option<String>,
    },
    /// Say whether the collection is ready, out of date or broken, and what to do about it.
    /// Changes nothing and downloads nothing; exits 1 only when it is broken.
    Status {
        /// Environment to check: its own source settings and index
        #[arg(long, value_name = "NAME")]
        env: Option<String>,
        /// Print one JSON document instead of text
        #[arg(long)]
        json: bool,
    },
    /// Read one PDF and print its text as JSON; `sync` runs this in a child process
    #[command(name = "internal-pdf-extract", hide = true)]
    InternalPdfExtract {
        /// Read with lopdf alone, as `[parse] pdf = "lopdf"` asks
        #[arg(long)]
        lopdf: bool,
        /// The PDF to read
        path: PathBuf,
    },
    /// Print the passages that hold any of these words, most relevant first
    Query {
        /// Words to look for. Case and accents are ignored.
        #[arg(required = true)]
        words: Vec<String>,
        /// Print one JSON document instead of text
        #[arg(long)]
        json: bool,
        /// Most passages to print (default: [retrieve] top_k of basamento.toml, 5 without a file)
        #[arg(long, value_parser = parse_limit)]
        limit: Option<usize>,
        /// words, meaning, or hybrid, merged (default: [retrieve] mode of basamento.toml)
        #[arg(long, value_parser = str::parse::<Mode>)]
        mode: Option<Mode>,
        /// Environment whose [env.NAME] source and store replace the base ones
        #[arg(long, value_name = "NAME")]
        env: Option<String>,
        /// Answer from the index as it is, without checking for changed files first
        #[arg(long)]
        no_sync: bool,
        /// Leave the second pass out for this search, even when `[retrieve] rerank` is set
        #[arg(long)]
        no_rerank: bool,
        /// Only passages that meet these conditions, joined by `and`: path = or ~ a glob,
        /// ext =, modified >= or <= a date, or a field of the document (=, !=, >=, <=, has)
        #[arg(long = "where", value_name = "CONDITIONS")]
        filter: Option<String>,
        /// Order the documents of the collection by their best passage, one result per
        /// document; the second pass never runs with it
        #[arg(long, conflicts_with_all = ["names", "all"])]
        by_document: bool,
        /// Collections to search, by name, separated by commas (for example papers,notes)
        #[arg(
            long = "in",
            value_name = "NAMES",
            value_delimiter = ',',
            conflicts_with = "all"
        )]
        names: Vec<String>,
        /// Search every registered collection
        #[arg(long, conflicts_with = "names")]
        all: bool,
    },
    /// List the registered collections, or forget one with `collections forget NAME`
    Collections {
        #[command(subcommand)]
        action: Option<CollectionsAction>,
    },
    /// Measure how well the collection answers known questions: recall, MRR and nDCG per
    /// search mode. Reads `eval/qa.jsonl` and changes nothing.
    Eval {
        /// Questions file, one JSON object per line (default: eval/qa.jsonl of the collection)
        #[arg(long, value_name = "FILE")]
        set: Option<PathBuf>,
        /// Cutoff: how many results count
        #[arg(long, default_value_t = 5, value_parser = parse_limit)]
        k: usize,
        /// List the questions whose expected source hybrid search did not find in the top k
        #[arg(long)]
        failures: bool,
        /// Print one JSON document instead of text
        #[arg(long)]
        json: bool,
        /// Fail (exit 1) when hybrid recall is below this value, for use in CI
        #[arg(long, value_name = "RECALL")]
        min_recall: Option<f64>,
        /// Environment whose index is measured
        #[arg(long, value_name = "NAME")]
        env: Option<String>,
        /// Measure every combination of [eval.matrix] and name the winner
        #[arg(long, conflicts_with_all = ["failures", "min_recall", "compare"])]
        matrix: bool,
        /// With --matrix: run more than 64 combinations, up to this number
        #[arg(long, value_name = "N", requires = "matrix", value_parser = parse_limit)]
        max_combinations: Option<usize>,
        /// With --matrix: save the winner's settings into basamento.toml
        #[arg(long, requires = "matrix")]
        write: bool,
        /// With --write: save the winner even when fewer than 30 questions make the
        /// comparison weak
        #[arg(long, requires = "write")]
        force: bool,
        /// Run the questions over two environments and report the difference: `local` is the
        /// settings outside any environment. Changes neither index.
        #[arg(
            long,
            value_names = ["A", "B"],
            num_args = 2,
            conflicts_with_all = ["failures", "min_recall", "matrix", "env", "max_combinations", "write", "force"]
        )]
        compare: Option<Vec<String>>,
        /// With --compare: compare indexes that were not built alike, and say what differs
        #[arg(long, requires = "compare", conflicts_with = "max_drop")]
        allow_different: bool,
        /// With --compare: fail (exit 1) when nDCG@k of the second is lower than the first by more
        /// than this value
        #[arg(long, value_name = "DROP", requires = "compare")]
        max_drop: Option<f64>,
        /// Ask for questions and append them to `eval/qa.jsonl`, showing up to 8 results to
        /// pick from for each one
        #[arg(long, conflicts_with_all = ["failures", "min_recall", "compare", "matrix"])]
        add_questions: bool,
        /// Pick what to compare interactively, run the matrix and explain the result
        #[arg(long, conflicts_with_all = ["failures", "json", "min_recall", "matrix", "max_combinations", "write", "force", "compare", "allow_different", "max_drop", "add_questions"])]
        guide: bool,
    },
    /// Serve the collections to an agent over MCP (standard input and output), or print the
    /// configuration to paste for a client with `--config`
    Mcp {
        /// Print the configuration for this client and exit: claude, codex, gemini or generic
        #[arg(long, value_name = "CLIENT", value_parser = str::parse::<Client>)]
        config: Option<Client>,
        /// Environment whose indexes the tools search and sync
        #[arg(long, value_name = "NAME")]
        env: Option<String>,
        /// Do not watch the collections while the server runs
        #[arg(long)]
        no_watch: bool,
    },
    /// Print the agent skill: how to search, set a collection up and measure it, and cite
    Skill {
        /// Also print the reference files (setup, settings and evaluation)
        #[arg(long)]
        references: bool,
        /// Print only the names of the reference files, one per line
        #[arg(long, conflicts_with = "references")]
        list: bool,
    },
}

/// Where `import` reads from.
#[derive(Clone, Copy, ValueEnum)]
enum Source {
    /// Canopy's personal document folders, in `~/.canopy`
    Canopy,
}

#[derive(Subcommand)]
enum CollectionsAction {
    /// Remove a collection's registration. Its folder and its index are kept.
    Forget {
        /// Name of the collection
        name: String,
    },
}

/// The arguments of one `query`. A `None` limit or mode is read from `basamento.toml`.
pub(crate) struct Search {
    text: String,
    json: bool,
    limit: Option<usize>,
    mode: Option<Mode>,
    no_sync: bool,
    no_rerank: bool,
    filter: Option<String>,
    names: Vec<String>,
    all: bool,
    env: Option<String>,
    by_document: bool,
}

impl TryFrom<Command> for Search {
    type Error = Error;

    /// The `query` arguments as one [`Search`]; any other command is a bug in `run`.
    fn try_from(command: Command) -> Result<Self> {
        let Command::Query {
            words,
            json,
            limit,
            mode,
            no_sync,
            no_rerank,
            filter,
            names,
            all,
            env,
            by_document,
        } = command
        else {
            return Err(Error::Internal(
                "the query arguments came from another command".to_owned(),
            ));
        };
        Ok(Self {
            text: words.join(" "),
            json,
            limit,
            mode,
            no_sync,
            no_rerank,
            filter,
            names,
            all,
            env,
            by_document,
        })
    }
}

/// `--limit` must be a whole number of at least 1.
fn parse_limit(text: &str) -> std::result::Result<usize, String> {
    match text.parse::<usize>() {
        Ok(limit) if limit >= 1 => Ok(limit),
        _ => Err(format!("{text} is not a number of 1 or more")),
    }
}

fn main() -> ExitCode {
    if let Err(problem) = basamento::install_pdf_reader() {
        // Without a reader each PDF is reported as not read; the rest still works.
        err_line(format_args!(
            "warning: cannot find the program that reads PDFs: {problem}"
        ));
    }
    if std::env::args_os().len() == 1 {
        banner::before_help();
    }
    let cli = Cli::parse();
    let json = matches!(
        cli.command,
        Command::Query { json: true, .. }
            | Command::Eval { json: true, .. }
            | Command::Status { json: true, .. }
    );
    match run(cli.command) {
        Ok(code) => code,
        Err(failure) => report_failure(&failure, json),
    }
}

/// Reports the error that ended the command: on standard output as JSON under `--json`,
/// otherwise on standard error. A failure to write standard output is not reported again.
fn report_failure(failure: &Error, json: bool) -> ExitCode {
    if is_stdout_error(failure) {
        return stdout_exit(failure);
    }
    if json {
        return match out_line(error_json(failure)) {
            Ok(()) => ExitCode::from(1),
            Err(write) => stdout_exit(&write),
        };
    }
    err_line(format_args!("basamento: {failure}"));
    ExitCode::from(1)
}

/// Prints the settings that paste into a client's configuration, for `mcp --config`.
fn print_mcp_config(client: Client) -> Result<ExitCode> {
    out_line(config_text(client)).map(|()| ExitCode::SUCCESS)
}

fn run(command: Command) -> Result<ExitCode> {
    match command {
        Command::Setup { path, name, yes } => {
            cmd_setup(path, name.as_deref(), yes).map(|()| ExitCode::SUCCESS)
        }
        Command::Recipe { path } => recipe_cmd::cmd_recipe(path).map(|()| ExitCode::SUCCESS),
        Command::Sync {
            env,
            dry_run,
            json,
            yes,
            allow_empty,
        } => cmd_sync(env.as_deref(), dry_run, json, yes, allow_empty).map(|()| ExitCode::SUCCESS),
        Command::Watch { install: true, .. } => {
            watch_cmd::cmd_install().map(|()| ExitCode::SUCCESS)
        }
        Command::Watch {
            uninstall: true, ..
        } => watch_cmd::cmd_uninstall().map(|()| ExitCode::SUCCESS),
        Command::Watch { names, env, .. } => {
            watch_cmd::cmd_watch(&names, env.as_deref()).map(|()| ExitCode::SUCCESS)
        }
        Command::Cache { action } => cmd_cache(action).map(|()| ExitCode::SUCCESS),
        Command::Import {
            source: Source::Canopy,
            yes,
            dry_run,
        } => cmd_import(yes, dry_run).map(|()| ExitCode::SUCCESS),
        Command::Status { json, env } => cmd_status(json, env.as_deref()),
        Command::Config { json, env } => {
            cmd_config(json, env.as_deref()).map(|()| ExitCode::SUCCESS)
        }
        Command::InternalPdfExtract { lopdf, path } => {
            basamento_core::pdf::child::run_child(&path, lopdf)
                .map_err(Error::Internal)
                .map(|()| ExitCode::SUCCESS)
        }
        query @ Command::Query { .. } => cmd_query(&Search::try_from(query)?),

        Command::Collections { action } => cmd_collections(action).map(|()| ExitCode::SUCCESS),
        Command::Eval {
            set,
            k,
            failures,
            json,
            min_recall,
            env,
            matrix,
            max_combinations,
            write,
            force,
            compare,
            allow_different,
            max_drop,
            add_questions,
            guide,
        } => {
            if guide {
                return eval_guide::cmd_guide(set, k, env.as_deref()).map(|()| ExitCode::SUCCESS);
            }
            if add_questions {
                return cmd_add_questions(set).map(|()| ExitCode::SUCCESS);
            }
            if let Some(names) = compare {
                compare_cmd::cmd_compare(names, set, k, json, max_drop, allow_different)
            } else if matrix {
                let options = matrix_cmd::MatrixOptions {
                    set,
                    k,
                    json,
                    max_combinations,
                    write,
                    force,
                };
                matrix_cmd::cmd_matrix(options, env.as_deref()).map(|()| ExitCode::SUCCESS)
            } else {
                cmd_eval(set, k, failures, json, min_recall, env.as_deref())
                    .map(|()| ExitCode::SUCCESS)
            }
        }
        Command::Mcp {
            config: Some(client),
            ..
        } => print_mcp_config(client),
        Command::Mcp {
            config: None,
            env,
            no_watch,
        } => check_mcp_env(env.as_deref())
            .and_then(|()| serve_stdio(Box::new(CachedLoader::default()), env, !no_watch))
            .map(|()| ExitCode::SUCCESS),
        Command::Skill { references, list } => skill::print(references, list),
    }
}

pub(crate) fn cwd() -> Result<PathBuf> {
    std::env::current_dir().map_err(|source| Error::Io {
        path: PathBuf::from("."),
        source,
    })
}

/// The registry of collections in the user's Basamento home folder.
pub(crate) fn load_registry() -> Result<Registry> {
    Registry::load(&registry::default_path()?)
}

fn cmd_setup(path: Option<PathBuf>, name: Option<&str>, yes: bool) -> Result<()> {
    let dir = path.map_or_else(cwd, |p| cwd().map(|d| d.join(p)))?;
    // A folder that already has a collection keeps today's message, with no wizard.
    if !dir.join(basamento_core::config::CONFIG_FILE).is_file()
        && !yes
        && name.is_none()
        && std::io::stdin().is_terminal()
        && std::io::stdout().is_terminal()
    {
        return recipe_cmd::cmd_init_wizard(&dir);
    }
    cmd_setup_plain(&dir, name)
}

fn cmd_setup_plain(dir: &Path, name: Option<&str>) -> Result<()> {
    let mut registry = load_registry()?;
    let (outcome, name, newly) = collections::init_collection(dir, name, &mut registry)?;
    let registration = if newly {
        format!("Registered it as {name}.")
    } else {
        format!("It is registered as {name}.")
    };
    let text = match outcome {
        InitOutcome::Created { root } => {
            let models = model_lines::for_config(&root, &basamento_core::config::Config::default())
                .unwrap_or_default();
            format!(
                "Created basamento.toml and .basamento/ in {}.\n{registration}\nNext: run `basamento sync` to index the Markdown, text and PDF files in this folder.\n{models}",
                root.display()
            )
        }
        InitOutcome::AlreadyExists { root } => {
            let models = basamento_core::config::load(&root)
                .ok()
                .and_then(|config| model_lines::for_config(&root, &config))
                .unwrap_or_default();
            format!(
                "basamento.toml already exists in {}, so nothing was changed.\n{registration}\nRun `basamento recipe` to change its recipe, or `basamento sync` to index its files.\n{models}",
                root.display()
            )
        }
    };
    banner::for_init()?;
    out_line(text.trim_end())
}

fn cmd_sync(
    env: Option<&str>,
    dry_run: bool,
    json: bool,
    yes: bool,
    allow_empty: bool,
) -> Result<()> {
    run_sync(
        &collection_root(&cwd()?)?,
        env,
        dry_run,
        json,
        yes,
        allow_empty,
    )
}

/// Whether `run_sync` prints the model lines: everywhere except inside the wizard, which
/// already printed the short ones once after the confirm.
fn sync_prints_model_lines() -> bool {
    !wizard_wrap()
}

/// Syncs the collection at `root`: the same pipeline `cmd_sync` runs, so the wizard's offer
/// to sync now behaves exactly like the command.
pub(crate) fn run_sync(
    root: &Path,
    env: Option<&str>,
    dry_run: bool,
    json: bool,
    yes: bool,
    allow_empty: bool,
) -> Result<()> {
    check_env([root], env)?;
    // In the wizard the short model lines were already printed once after the confirm, so
    // the sync it starts skips them; everywhere else they print as before.
    if sync_prints_model_lines() {
        let models = basamento_core::config::load_env(root, env)
            .ok()
            .as_ref()
            .and_then(|config| model_lines::for_config(root, config));
        if let Some(lines) = models {
            err(lines);
        }
    }
    if dry_run {
        let preview = basamento_core::preview::preview(root, env)?;
        if json {
            out_line(basamento_core::preview::to_json(&preview))?;
        } else {
            out(basamento_core::preview::describe(&preview))?;
        }
        return Ok(());
    }
    let mut registry = load_registry()?;
    if let Some(name) = collections::ensure_registered(root, &mut registry)? {
        err_line(wrap_for_wizard(&format!(
            "Registered {} as {name}.",
            root.display()
        )));
    }
    let mut progress = ProgressPrinter::default();
    let config = basamento_core::config::load_env(root, env)?;
    rerank::fetch_for_command(root, &config.retrieve, &mut |event| progress.print(&event))?;
    let report = basamento_core::sync::sync_in_approved(
        root,
        env,
        yes,
        &mut ask,
        allow_empty,
        &mut |event| {
            progress.print(&event);
        },
    )?;
    if report.rebuilt {
        out_line(wrap_for_wizard(
            "The index was made by an older version and could not be upgraded, so it was rebuilt from the folder.",
        ))?;
    }
    let store = basamento_core::pipeline::open_collection_store(root, env)?;
    out_line(wrap_for_wizard(&sync_summary(&report, &store.location())))
}

fn cmd_cache(action: Option<CacheAction>) -> Result<()> {
    let root = collection_root(&cwd()?)?;
    match action {
        None => out(basamento_core::cache_report::describe_sizes(&root)?),
        Some(CacheAction::Prune) => {
            let freed = basamento_core::cache_report::prune(&root)?;
            out_line(basamento_core::cache_report::describe_prune(freed))
        }
    }
}

fn cmd_import(yes: bool, dry_run: bool) -> Result<()> {
    let Some(canopy_dir) = canopy::default_dir() else {
        return Err(Error::Internal(
            "the home folder could not be found".to_owned(),
        ));
    };
    let mut registry = load_registry()?;
    let Some(plan) = import::plan(&canopy_dir, &registry)? else {
        out_line("No Canopy configuration found, so there is nothing to import.")?;
        return out_line(import::NEXT_STEP);
    };
    out(import::describe(&plan))?;
    let estimate = import::estimate(&plan);
    if !dry_run && estimate.collections > 0 {
        out(import::sync_notice(estimate))?;
        if yes || confirm()? {
            let outcomes = import::apply(&plan, &mut registry, &mut |root| {
                let mut printer = ProgressPrinter::default();
                basamento_core::sync::sync_in_approved(
                    root,
                    None,
                    false,
                    &mut ask,
                    false,
                    &mut |event| printer.print(&event),
                )
            });
            out(import::describe_outcomes(&outcomes))?;
        } else {
            out_line("Nothing was changed.")?;
        }
    }
    out_line(import::NEXT_STEP)
}

/// Asks a question on the terminal. Only `y` or `yes` counts as a yes; end of input is no.
fn confirm() -> Result<bool> {
    out("Continue? [y/N] ")?;
    let mut answer = String::new();
    std::io::stdin()
        .read_line(&mut answer)
        .map_err(|source| Error::Io {
            path: PathBuf::from("stdin"),
            source,
        })?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

fn cmd_config(json: bool, env: Option<&str>) -> Result<()> {
    let root = collection_root(&cwd()?)?;
    let config = basamento_core::config::load_env(&root, env)?;
    if json {
        out_line(basamento_core::config::render::json(&config)?)
    } else {
        out(basamento_core::config::render::text(&config)?)?;
        // A comment, so the text above still reads back as the same settings.
        let reader = basamento_core::config::readers::resolved_name(&config.parse);
        out_line(format_args!("# pdf reader: {reader}"))
    }
}

fn cmd_status(json: bool, env: Option<&str>) -> Result<ExitCode> {
    let root = collection_root(&cwd()?)?;
    let home = basamento_core::embed::default_home()?;
    let report = basamento_core::status::status_in(&root, env, &home);
    if json {
        out_line(report.to_json())?;
    } else {
        out(report.render())?;
        out_line(basamento_core::service::watch_status(&root))?;
    }
    Ok(ExitCode::from(report.exit_code()))
}

/// Whether every searchable collection of `selection` holds no passages in `env`. A
/// collection whose index cannot be opened is not counted as empty: it already has a problem.
fn index_is_empty(selection: &[(String, std::path::PathBuf)], env: Option<&str>) -> bool {
    selection
        .iter()
        .filter(|(_, folder)| folder.is_dir())
        .all(|(_, folder)| {
            basamento_core::pipeline::open_collection_store(folder, env)
                .and_then(|store| store.counts())
                .is_ok_and(|counts| counts.passages == 0)
        })
}

fn cmd_query(search: &Search) -> Result<ExitCode> {
    let registry = load_registry()?;
    let cwd = cwd()?;
    let selection = collections::select(&registry, &search.names, search.all, &cwd)?;
    run_search(&cwd, &selection, search)
}

/// Runs `search` over `selection` and shows the passages: the same runner `cmd_query` uses,
/// so the wizard's first question behaves exactly like the command.
pub(crate) fn run_search(
    cwd: &Path,
    selection: &[(String, PathBuf)],
    search: &Search,
) -> Result<ExitCode> {
    let settings = multi::settings_of(selection, search.env.as_deref())?;
    let mode = match search.mode {
        Some(mode) => mode,
        None => settings
            .retrieve
            .mode
            .parse::<Mode>()
            .unwrap_or(Mode::Hybrid),
    };
    let filter = match &search.filter {
        Some(text) => basamento_core::filter::parse(text)?,
        None => basamento_core::filter::Filter::default(),
    };
    let printer = RefCell::new(ProgressPrinter::default());
    let reranker = rerank::for_command(cwd, &settings.retrieve, search.no_rerank, &mut |event| {
        printer.borrow_mut().print(&event);
    })?;
    let request = multi::Request {
        text: &search.text,
        mode,
        limit: search.limit.unwrap_or(settings.retrieve.top_k),
        no_sync: search.no_sync,
        env: search.env.as_deref(),
        filter: &filter,
        reranker: if search.by_document {
            None
        } else {
            reranker.as_deref()
        },
        by_document: search.by_document,
    };
    let answer = multi::search(
        selection,
        &request,
        &mut |event| printer.borrow_mut().print(&event),
        &mut FreshLoader::default(),
    )?;
    let many = selection.len() > 1;
    for (name, fresh) in &answer.freshness {
        print_freshness(if many { name } else { "" }, fresh);
    }
    for problem in &answer.problems {
        err_line(wrap_for_wizard(&format!(
            "basamento: {}: {}",
            problem.collection, problem.message
        )));
    }
    // Exit 1 only when every selected collection failed.
    let failed = answer.problems.len() == selection.len();
    if search.json {
        match answer.problems.first() {
            Some(problem) if failed && selection.len() == 1 => {
                out_line(problem_error_json(problem))?;
            }
            _ => out_line(to_json(&search.text, mode, &answer))?,
        }
    } else if !failed {
        print_hits(
            &answer.hits,
            &search.text,
            index_is_empty(selection, search.env.as_deref()),
        )?;
    }
    for (collection, field) in &answer.missing_fields {
        err_line(wrap_for_wizard(&format!(
            "basamento: {collection}: no document has the field `{field}`, so no passage matches it"
        )));
    }
    Ok(if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

/// `mcp` serves every registered collection, so `--env` is checked against those folders.
fn check_mcp_env(env: Option<&str>) -> Result<()> {
    if env.is_none() {
        return Ok(());
    }
    let registry = load_registry()?;
    check_env(
        registry.entries().into_iter().map(|(_, folder)| folder),
        env,
    )
}

/// Refuses `--env` before any work: it must be defined by one of `folders` that exist. Without
/// `--env` nothing is checked; with no folder to check, the name is accepted.
fn check_env<'a>(folders: impl IntoIterator<Item = &'a Path>, env: Option<&str>) -> Result<()> {
    if env.is_none() {
        return Ok(());
    }
    let mut first_error = None;
    for folder in folders.into_iter().filter(|folder| folder.is_dir()) {
        match basamento_core::config::load_env(folder, env) {
            Ok(_) => return Ok(()),
            Err(err) => {
                first_error.get_or_insert(err);
            }
        }
    }
    first_error.map_or(Ok(()), Err)
}

fn cmd_eval(
    set: Option<PathBuf>,
    k: usize,
    failures: bool,
    json: bool,
    min_recall: Option<f64>,
    env: Option<&str>,
) -> Result<()> {
    let root = collection_root(&cwd()?)?;
    check_env([root.as_path()], env)?;
    let source = compare_cmd::qa_source(set.as_ref());
    let qa = compare_cmd::read_qa(&root, set)?;
    let mut progress = ProgressPrinter::default();
    let config = basamento_core::config::load_env(&root, env)?;
    let mut embedder = load_for_collection(&root, env, &config.embed, &mut |event| {
        progress.print(&event)
    })?;
    let reranker = rerank::for_command(&root, &config.retrieve, false, &mut |event| {
        progress.print(&event);
    })?;
    let report = eval::run_in(
        &root,
        env,
        &source,
        &qa,
        k,
        embedder.as_mut(),
        reranker.as_deref(),
    )?;
    if let Some(min) = min_recall {
        eval::require_recall(&report, min)?;
    }
    if json {
        out_line(eval::to_json(&report))
    } else {
        out(eval::render(&report, failures))
    }
}

/// Asks for questions and appends them to the questions file, with the index's own
/// results to pick from. Without a terminal it stops with the line format.
fn cmd_add_questions(set: Option<PathBuf>) -> Result<()> {
    let here = cwd()?;
    let root = collection_root(&here)?;
    let config = basamento_core::config::load(&root)?;
    let store = basamento_core::pipeline::open_collection_store(&root, None)?;
    let mut progress = ProgressPrinter::default();
    let mut embedder = load_for_collection(&root, None, &config.embed, &mut |event| {
        progress.print(&event)
    })?;
    let qa_path = eval_wizard::qa_path_for(&root, set, &here);
    let mut prompts = eval_wizard::InquireEvalPrompts;
    let ctx = basamento_core::eval_add::AddCtx {
        root: &root,
        qa_path: &qa_path,
        store: store.as_ref(),
        config: &config,
        embedder: embedder.as_mut(),
        terminal: eval_wizard::terminal_present(),
    };
    basamento_core::eval_add::run_add(ctx, &mut prompts)?;
    Ok(())
}

fn cmd_collections(action: Option<CollectionsAction>) -> Result<()> {
    let mut registry = load_registry()?;
    match action {
        None => print_collections(&collections::list(&registry), SystemTime::now()),
        Some(CollectionsAction::Forget { name }) => {
            let folder = collections::forget(&name, &mut registry)?;
            out_line(format_args!(
                "Forgot {name}. Its folder, {}, and its index were left as they are.",
                folder.display()
            ))
        }
    }
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
