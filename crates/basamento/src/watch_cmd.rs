//! `basamento watch`: one watcher thread per registered collection, each printing its
//! updates. A collection another watcher covers is retried every minute.

use std::io;

use basamento::output::{is_reader_gone, out_line_io, stdout_error};
use basamento_core::registry::{self, Registry};
use basamento_core::service;
use basamento_core::watch;
use basamento_core::{Error, Result};

/// Installs the user's service that runs `watch` at logon, and starts it.
pub fn cmd_install() -> Result<()> {
    let exe = std::env::current_exe()
        .map_err(|err| Error::Internal(format!("the program's path is not known: {err}")))?;
    basamento::output::out_line(service::install(&exe)?)
}

/// Stops the service installed with `--install` and removes it.
pub fn cmd_uninstall() -> Result<()> {
    basamento::output::out_line(service::uninstall()?)
}

/// Watches the named collections, or every registered one, until the process ends. The
/// registry is followed while it runs: collections added to it are watched, removed ones stop.
/// When standard output is gone the watch stops and the command succeeds.
pub fn cmd_watch(names: &[String], env: Option<&str>) -> Result<()> {
    let registry = Registry::load(&registry::default_path()?)?;
    if names.is_empty() {
        if watch::registered_targets(&registry).is_empty() {
            return Err(Error::Internal(
                "no collection is registered to watch".to_owned(),
            ));
        }
    } else {
        for name in names {
            registry.resolve(name)?;
        }
    }
    match watch::run_fleet(names, env, print_line) {
        Err(source) if is_reader_gone(&source) => Ok(()),
        Err(source) => Err(stdout_error(source)),
        Ok(()) => Ok(()),
    }
}

fn print_line(line: String) -> io::Result<()> {
    out_line_io(line)
}
