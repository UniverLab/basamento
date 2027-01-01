//! Editing `basamento.toml` in place while keeping comments and unrelated settings intact.

use std::path::Path;
use std::str::FromStr;

use toml::Value;
use toml_edit::{DocumentMut, Item, Table};

use crate::error::{Error, Result};

/// One setting to write: `section.key` and its TOML value.
pub type Setting = (String, Value);

/// Updates `path` by removing every key in `remove` and setting every entry in `sets`.
///
/// Comments, formatting and unrelated keys are preserved. Keys in `remove` and `sets` use
/// `section.key` form; entries without a dot are ignored. Missing sections are created for
/// `sets` and skipped for `remove`.
pub fn write_settings(path: &Path, sets: &[Setting], remove: &[&str]) -> Result<()> {
    let text = std::fs::read_to_string(path).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut document = DocumentMut::from_str(&text).map_err(|err| Error::Config {
        path: path.to_path_buf(),
        message: err.to_string(),
    })?;
    for key in remove {
        let Some((section, name)) = key.split_once('.') else {
            continue;
        };
        if let Some(table) = document.get_mut(section).and_then(Item::as_table_mut) {
            table.remove(name);
        }
    }
    for (key, value) in sets {
        let Some((section, name)) = key.split_once('.') else {
            continue;
        };
        let literal =
            DocumentMut::from_str(&format!("value = {value}")).map_err(|err| Error::Config {
                path: path.to_path_buf(),
                message: format!("{key}: {err}"),
            })?;
        let Some(item) = literal.get("value") else {
            continue;
        };
        let table = document
            .entry(section)
            .or_insert(Item::Table(Table::new()))
            .as_table_mut()
            .ok_or_else(|| Error::Config {
                path: path.to_path_buf(),
                message: format!("[{section}] is not a table, so {key} cannot be saved"),
            })?;
        set_keeping_comment(table, name, item);
    }
    std::fs::write(path, document.to_string()).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Sets `name` to the value of `item`. The comment written after the old value stays after the
/// new one.
fn set_keeping_comment(table: &mut Table, name: &str, item: &Item) {
    let old_decor = table
        .get(name)
        .and_then(Item::as_value)
        .map(|old| old.decor().clone());
    table.insert(name, item.clone());
    let new_value = table.get_mut(name).and_then(Item::as_value_mut);
    if let (Some(decor), Some(value)) = (old_decor, new_value) {
        *value.decor_mut() = decor;
    }
}
