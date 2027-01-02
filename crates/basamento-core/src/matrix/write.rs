//! `eval --matrix --write` and `eval --guide`: save the winner's settings or the chosen
//! `[eval.matrix]` into `basamento.toml`, keeping comments and every other setting as they are.

use std::collections::BTreeMap;
use std::path::Path;
use std::str::FromStr;

use toml::Value;
use toml_edit::{DocumentMut, Item, Table};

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

/// Replaces `[eval.matrix]` in `path` with `matrix`, keeping comments and every other setting.
/// Keys such as `chunk.strategy` are written quoted inside `[eval.matrix]`. If reading the
/// updated collection with `config::load` fails, the original file is restored.
pub fn write_matrix(path: &Path, matrix: &BTreeMap<String, Vec<Value>>) -> Result<()> {
    let original = std::fs::read_to_string(path).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut document = DocumentMut::from_str(&original).map_err(|err| Error::Config {
        path: path.to_path_buf(),
        message: err.to_string(),
    })?;
    let eval_table = ensure_table(&mut document, "eval", true)?;
    let matrix_table = ensure_matrix_table(eval_table)?;
    let stale: Vec<String> = matrix_table
        .iter()
        .map(|(key, _)| key.to_owned())
        .filter(|key| !matrix.contains_key(key))
        .collect();
    for key in stale {
        matrix_table.remove(&key);
    }
    for (key, values) in matrix {
        let array = Value::Array(values.clone());
        let literal =
            DocumentMut::from_str(&format!("value = {array}")).map_err(|err| Error::Config {
                path: path.to_path_buf(),
                message: format!("[eval.matrix] \"{key}\": {err}"),
            })?;
        let Some(item) = literal.get("value") else {
            continue;
        };
        set_keeping_comment(matrix_table, key, item);
    }
    std::fs::write(path, document.to_string()).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if let Some(root) = path.parent() {
        if let Err(err) = config::load(root) {
            let _ = std::fs::write(path, &original);
            return Err(err);
        }
    }
    Ok(())
}

fn ensure_table<'a>(
    document: &'a mut DocumentMut,
    name: &str,
    implicit_if_new: bool,
) -> Result<&'a mut Table> {
    if !document.contains_key(name) {
        let mut table = Table::new();
        table.set_implicit(implicit_if_new);
        document.insert(name, Item::Table(table));
    }
    document
        .get_mut(name)
        .and_then(Item::as_table_mut)
        .ok_or_else(|| {
            Error::Eval(format!(
                "[{name}] is not a table, so matrix cannot be saved"
            ))
        })
}

fn ensure_matrix_table(eval_table: &mut Table) -> Result<&mut Table> {
    if !eval_table.contains_key("matrix") {
        eval_table.insert("matrix", Item::Table(Table::new()));
    }
    eval_table
        .get_mut("matrix")
        .and_then(Item::as_table_mut)
        .ok_or_else(|| {
            Error::Eval("[eval.matrix] is not a table, so it cannot be saved".to_owned())
        })
}

fn set_keeping_comment(table: &mut Table, key: &str, item: &Item) {
    let old_decor = table
        .get(key)
        .and_then(Item::as_value)
        .map(|old| old.decor().clone());
    table.insert(key, item.clone());
    let new_value = table.get_mut(key).and_then(Item::as_value_mut);
    if let (Some(decor), Some(value)) = (old_decor, new_value) {
        *value.decor_mut() = decor;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CONFIG_FILE;

    fn string_list(items: &[&str]) -> Vec<Value> {
        items
            .iter()
            .map(|item| Value::String((*item).to_owned()))
            .collect()
    }

    #[test]
    fn write_matrix_quotes_keys_keeps_comments_and_round_trips() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = dir.path().join(CONFIG_FILE);
        let seed = "# top comment\n[retrieve]\nmode = \"hybrid\" # keep inline\n\n[eval.matrix]\n# old comment\n\"retrieve.mode\" = [\"words\"] # old inline\n\"chunk.unit\" = [\"chars\"]\n";
        std::fs::write(&path, seed).expect("write seed");

        let matrix = BTreeMap::from([
            (
                "chunk.strategy".to_owned(),
                string_list(&["markdown", "fixed"]),
            ),
            (
                "retrieve.mode".to_owned(),
                string_list(&["words", "hybrid"]),
            ),
        ]);
        write_matrix(&path, &matrix).expect("write matrix");

        let text = std::fs::read_to_string(&path).expect("read back");
        assert!(text.contains("# top comment"), "{text}");
        assert!(text.contains("# keep inline"), "{text}");
        assert!(text.contains("# old inline"), "{text}");
        assert!(text.contains("\"chunk.strategy\""), "{text}");
        assert!(text.contains("\"retrieve.mode\""), "{text}");
        assert!(
            !text.contains("\"chunk.unit\""),
            "stale key removed: {text}"
        );

        let loaded = config::load(dir.path()).expect("config loads");
        assert_eq!(loaded.eval.matrix, matrix);
    }

    #[test]
    fn write_matrix_creates_eval_matrix_without_empty_eval_header() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = dir.path().join(CONFIG_FILE);
        let seed = "[retrieve]\nmode = \"hybrid\"\n";
        std::fs::write(&path, seed).expect("write seed");

        let matrix = BTreeMap::from([(
            "chunk.strategy".to_owned(),
            string_list(&["markdown", "fixed"]),
        )]);
        write_matrix(&path, &matrix).expect("write matrix");

        let text = std::fs::read_to_string(&path).expect("read back");
        assert!(text.contains("[eval.matrix]"), "{text}");
        assert!(!text.contains("[eval]\n"), "no empty [eval] header: {text}");
        let loaded = config::load(dir.path()).expect("config loads");
        assert_eq!(loaded.eval.matrix, matrix);
    }

    #[test]
    fn write_matrix_restores_original_when_config_load_fails() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = dir.path().join(CONFIG_FILE);
        let seed = "# original\n[retrieve]\nmode = \"hybrid\"\n";
        std::fs::write(&path, seed).expect("write seed");

        let bad_matrix = BTreeMap::from([("not_a_section".to_owned(), string_list(&["a"]))]);
        let err = write_matrix(&path, &bad_matrix).expect_err("invalid matrix key fails");
        assert!(err.to_string().contains("not_a_section"), "{err}");

        let after = std::fs::read_to_string(&path).expect("read back");
        assert_eq!(after, seed, "original file restored after load failure");
    }
}
