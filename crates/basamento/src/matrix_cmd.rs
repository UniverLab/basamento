//! `eval --matrix` in the binary: reads the questions, runs the matrix and prints its outcome.

use std::path::PathBuf;

use basamento::output::{out, out_line};
use basamento::progress::ProgressPrinter;
use basamento::prompt::ask;
use basamento_core::{collection_root, Error, Result};

use crate::compare_cmd::{qa_source, read_qa};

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
    pub force: bool,
}

pub fn cmd_matrix(options: MatrixOptions, env: Option<&str>) -> Result<()> {
    use basamento_core::matrix::cli::{
        describe, rendered, run_command, write_refused, write_winner, Request,
    };
    let root = collection_root(&cwd()?)?;
    // Loading the settings refuses an unknown environment, with the names that exist.
    basamento_core::config::load_env(&root, env)?;
    let source = qa_source(options.set.as_ref());
    let qa = read_qa(&root, options.set)?;
    let request = Request {
        root: &root,
        env,
        source: &source,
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
    // A weak `--write` leaves the file alone unless `--force` says otherwise. A winner the
    // file already holds is not a write, so it still says nothing changed.
    if let Some(reason) = write_refused(&root, &outcome, options.write, options.force)? {
        out_line(rendered(&outcome, options.json, false))?;
        return Err(Error::Eval(reason));
    }
    let saved = if options.write {
        write_winner(&root, &outcome)?
    } else {
        None
    };
    out_line(rendered(&outcome, options.json, saved.is_some()))?;
    if let Some(line) = write_line(
        saved.as_deref(),
        options.json,
        options.write,
        outcome.winner,
    ) {
        out_line(line)?;
    }
    Ok(())
}

/// The line printed after the table: what `--write` saved, or that nothing changed because
/// the file already holds the winner. JSON output and runs without `--write` stay silent,
/// as does a run with no winner.
fn write_line(
    saved: Option<&str>,
    json: bool,
    write: bool,
    winner: Option<usize>,
) -> Option<String> {
    match (saved, json) {
        (Some(label), false) => Some(format!("saved to basamento.toml: {label}")),
        (None, false) if write && winner.is_some() => {
            Some("nothing changed: basamento.toml already holds the winner".to_owned())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::write_line;
    use basamento_core::matrix::cli::{refusal_message, write_refused};
    use basamento_core::matrix::{Outcome, WEAK_BELOW};

    /// A weak outcome with nothing to save, so the refusal check never reads a file.
    #[cfg(test)]
    fn outcome(weak: bool) -> Outcome {
        Outcome {
            k: 5,
            questions: if weak { 10 } else { 30 },
            weak,
            invalid: Vec::new(),
            rows: Vec::new(),
            winner: None,
        }
    }

    #[test]
    fn refusal_names_the_counts_and_force() {
        let message = refusal_message(&outcome(true));
        assert!(message.contains("10 questions"), "{message}");
        assert!(message.contains("20 more needed to reach 30"), "{message}");
        assert!(message.contains("--force"), "{message}");
        assert_eq!(WEAK_BELOW, 30, "one constant marks a weak comparison");
    }

    #[test]
    fn no_write_force_strength_or_winner_to_save_is_never_refused() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let root = dir.path();
        for (write, force, weak) in [
            (false, false, true),
            (true, true, true),
            (true, false, false),
        ] {
            let refused = write_refused(root, &outcome(weak), write, force).expect("refusal check");
            assert!(refused.is_none(), "write={write} force={force} weak={weak}");
        }
        // A weak `--write` with no winner has nothing to save, so it is not refused either.
        assert!(write_refused(root, &outcome(true), true, false)
            .expect("refusal check")
            .is_none());
    }

    #[test]
    fn saved_winner_names_its_settings_in_text() {
        assert_eq!(
            write_line(Some("retrieve.mode=hybrid"), false, true, Some(0)).as_deref(),
            Some("saved to basamento.toml: retrieve.mode=hybrid")
        );
    }

    #[test]
    fn write_with_nothing_to_save_says_so_in_text() {
        assert_eq!(
            write_line(None, false, true, Some(0)).as_deref(),
            Some("nothing changed: basamento.toml already holds the winner")
        );
    }

    #[test]
    fn json_and_no_write_and_no_winner_stay_silent() {
        assert_eq!(
            write_line(Some("retrieve.mode=hybrid"), true, true, Some(0)),
            None
        );
        assert_eq!(write_line(None, true, true, Some(0)), None);
        assert_eq!(write_line(None, false, false, Some(0)), None);
        assert_eq!(write_line(None, false, true, None), None);
    }
}
