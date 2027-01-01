//! Which model a collection uses and why, for `init` and `sync`. The facts live in the
//! library; this only loads the settings and prints the lines.

use std::path::Path;

use basamento_core::{config, embed, model_info};

/// The two lines for the collection at `root` with its loaded `config`: the embedding model
/// and the second pass. `None` when the Basamento home folder is not known.
#[must_use]
pub fn for_config(root: &Path, config: &config::Config) -> Option<String> {
    let home = embed::default_home().ok()?;
    let described = model_info::describe(root, config, &home);
    Some(model_info::render(&described.model, &described.rerank))
}

/// The same two lines without the model's catalogue details (see
/// [`model_info::render_short`]): what the `init` wizard prints once after the confirm.
/// `None` when the Basamento home folder is not known.
#[must_use]
pub fn for_config_short(root: &Path, config: &config::Config) -> Option<String> {
    let home = embed::default_home().ok()?;
    let described = model_info::describe(root, config, &home);
    Some(model_info::render_short(
        &described.model,
        &described.rerank,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_lines_name_model_size_and_key_without_catalogue_details() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let root = dir.path();
        std::fs::write(
            root.join("basamento.toml"),
            "[embed]\nmodel = \"intfloat/multilingual-e5-small\"\n",
        )
        .expect("toml");
        let parsed = config::load(root).expect("load");
        let short = for_config_short(root, &parsed).expect("short lines");
        assert_eq!(short.lines().count(), 2, "{short}");
        assert!(short.contains("I embed with"), "{short}");
        assert!(short.contains("intfloat/multilingual-e5-small"), "{short}");
        assert!(
            short.contains(&basamento_core::status::size_text(470_268_510 + 17_082_730)),
            "{short}"
        );
        assert!(short.contains("[embed] model"), "{short}");
        assert!(short.contains("second pass"), "{short}");
        assert!(!short.contains("dimensions"), "{short}");
        assert!(!short.contains("tokens"), "{short}");
        assert!(!short.contains("MIT"), "{short}");
        // The full lines carry the catalogue details the wizard already summarized.
        let full = for_config(root, &parsed).expect("full lines");
        assert!(full.contains("dimensions"), "{full}");
        assert!(full.len() > short.len(), "{full}");
    }
}
