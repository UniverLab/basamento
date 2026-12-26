//! `eval --matrix` in the binary: reads the questions, runs the matrix and prints its outcome.

use std::path::PathBuf;

use basamento::output::{out, out_line};
use basamento::progress::ProgressPrinter;
use basamento::prompt::ask;
use basamento_core::eval::QA_FILE;
use basamento_core::{collection_root, Error, Result};

/// The working directory, as the command line reads it.
fn cwd() -> Result<PathBuf> {
    std::env::current_dir().map_err(|source| Error::Io {
        path: PathBuf::from("."),
        source,
    })
}

/// The flags of `eval --matrix`.
pub struct MatrixOptions {
    pub set: Option<PathBuf>,
    pub k: usize,
    pub json: bool,
    pub max_combinations: Option<usize>,
    pub write: bool,
}

pub fn cmd_matrix(options: MatrixOptions, env: Option<&str>) -> Result<()> {
    use basamento_core::matrix::cli::{describe, rendered, run_command, write_winner, Request};
    let root = collection_root(&cwd()?)?;
    // Loading the settings refuses an unknown environment, with the names that exist.
    basamento_core::config::load_env(&root, env)?;
    let path = match options.set {
        Some(path) => cwd()?.join(path),
        None => root.join(QA_FILE),
    };
    let qa = std::fs::read_to_string(&path).map_err(|source| Error::Io {
        path: path.clone(),
        source,
    })?;
    let request = Request {
        root: &root,
        env,
        qa: &qa,
        k: options.k,
        max_combinations: options.max_combinations,
    };
    let mut progress = ProgressPrinter::default();
    // The plan is shown while the matrix runs, where a closed pipe cannot end the command:
    // the first write error is kept and returned once the run is over.
    let mut shown = Ok(());
    let outcome = run_command(
        &request,
        &mut |event| progress.print(&event),
        &mut |plan| {
            if !options.json && shown.is_ok() {
                shown = out(describe(plan));
            }
        },
        &mut ask,
    )?;
    shown?;
    let saved = if options.write {
        write_winner(&root, &outcome)?
    } else {
        None
    };
    out_line(rendered(&outcome, options.json))?;
    if let (Some(label), false) = (saved, options.json) {
        out_line(format_args!("saved to basamento.toml: {label}"))?;
    }
    Ok(())
}
