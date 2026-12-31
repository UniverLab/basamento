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
