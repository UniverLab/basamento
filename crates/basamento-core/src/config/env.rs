//! Environments: `[env.<name>.source]` and `[env.<name>.store]` replace those sections when
//! `--env <name>` is given. Nothing is merged: a replaced section is taken whole.

use std::path::Path;

use super::read::File;
use super::Config;
use crate::error::{Error, Result};

/// The settings of environment `name`, or the settings outside any environment when `None`.
pub fn resolve(path: &Path, file: File, name: Option<&str>) -> Result<Config> {
    let Some(name) = name else {
        return Ok(file.base);
    };
    let fail = |message: String| Error::Config {
        path: path.to_path_buf(),
        message,
    };
    if name == "local" {
        return Err(fail(
            "the environment name local is reserved for the settings outside any environment"
                .to_owned(),
        ));
    }
    let Some(overrides) = file.envs.get(name) else {
        let known: Vec<String> = file.envs.keys().cloned().collect();
        return Err(Error::UnknownEnv {
            name: name.to_owned(),
            known,
        });
    };
    let mut config = file.base;
    if let Some(source) = &overrides.source {
        config.source = source.clone();
    }
    if let Some(store) = &overrides.store {
        config.store = store.clone();
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::super::read;
    use super::*;

    fn file(text: &str) -> File {
        read::parse(Path::new("basamento.toml"), text).expect("valid")
    }

    #[test]
    fn a_named_environment_replaces_only_its_sections() {
        let text = "[store]\ntype = \"sqlite\"\n[env.prod.store]\ntype = \"sqlite\"\n";
        let config =
            resolve(Path::new("basamento.toml"), file(text), Some("prod")).expect("resolved");
        assert_eq!(config.store.kind, "sqlite");
        assert_eq!(config.chunk, Config::default().chunk);
    }

    #[test]
    fn an_unknown_name_lists_the_names_that_exist() {
        let text = "[env.laptop.source]\ntype = \"local\"\n[env.prod.source]\ntype = \"local\"\n";
        match resolve(Path::new("basamento.toml"), file(text), Some("staging")) {
            Err(Error::UnknownEnv { name, known }) => {
                assert_eq!(name, "staging");
                let message = Error::UnknownEnv { name, known }.to_string();
                assert!(
                    message.contains("no environment named staging"),
                    "{message}"
                );
                assert!(message.contains("laptop, prod"), "{message}");
                assert!(!message.contains("Fix that line"), "{message}");
                assert!(!message.contains("delete the file"), "{message}");
            }
            other => panic!("expected an unknown-environment error, got {other:?}"),
        }
    }

    #[test]
    fn no_name_gives_the_base_settings() {
        let text = "[env.prod.source]\ntype = \"local\"\nrespect_gitignore = true\n";
        let config = resolve(Path::new("basamento.toml"), file(text), None).expect("resolved");
        assert!(!config.source.respect_gitignore);
    }
}
