//! `eval --matrix --write`: saves the winner's settings into `basamento.toml`, keeping the
//! comments and every other setting as they are.

use std::path::Path;

use super::grid::Setting;
use crate::config;
use crate::error::{Error, Result};

/// Writes each setting of `winner` into its section of the file at `path`.
pub fn write_winner(path: &Path, winner: &[Setting]) -> Result<()> {
    config::edit::write_settings(path, winner, &[]).map_err(|err| match err {
        Error::Config { message, .. } if message.contains("is not a table") => Error::Eval(message),
        other => other,
    })
}
