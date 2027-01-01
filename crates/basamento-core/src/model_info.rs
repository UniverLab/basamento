//! Which model a collection uses and why: the embedding model and the second pass, each with
//! where it runs, its download size, whether it is on disk, and why it is that one. `init`,
//! `sync` and `status` print these lines; the JSON keeps the same facts as fields.

use std::path::Path;

use serde_json::{json, Value};

use crate::config::{self, Config};
use crate::embed::{catalogue, fetch, remote};
use crate::status::size_text;

/// The reason a model is used when nothing in `basamento.toml` sets it.
pub const DEFAULT_REASON: &str = "default";
/// The reason a model is used when `[embed] model` or `[retrieve] rerank` sets it.
pub const SET_REASON: &str = "set in basamento.toml";

/// The facts of one model: where it runs, how big its download is, whether it is on disk,
/// and why the collection uses it. A fact that does not apply (the size of a remote model)
/// is `None`, and the line leaves it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    /// The embedding model `basamento.toml` names.
    pub name: String,
    /// Where it runs: this machine, or the remote address.
    pub where_: String,
    /// Size of its download in bytes; `None` for a model with no download.
    pub bytes: Option<u64>,
    /// Whether its files are already on disk; `None` for a model with no download.
    pub downloaded: Option<bool>,
    /// Why the collection uses it: the default, or set in the file.
    pub reason: &'static str,
    /// Licence of the model's weights, when the catalogue names it.
    pub licence: Option<&'static str>,
    /// Length of each vector the model returns, when known.
    pub dimensions: Option<usize>,
    /// Longest input the model accepts in tokens, when known.
    pub max_tokens: Option<usize>,
    /// One line saying what the model is, when the catalogue names it.
    pub description: Option<&'static str>,
}

/// The facts of the second pass: off, or the model that reads the best results again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RerankInfo {
    /// Whether `[retrieve] rerank` is off.
    pub off: bool,
    /// The second-pass model; `None` when it is off.
    pub name: Option<String>,
    /// Where it runs: always this machine.
    pub where_: String,
    /// Size of its download in bytes; `None` when it is off.
    pub bytes: Option<u64>,
    /// Whether its files are already on disk; `None` when it is off.
    pub downloaded: Option<bool>,
    /// Why the collection uses it: the default, or set in the file.
    pub reason: &'static str,
}

/// Both models a collection uses, with why each is that one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Described {
    /// The embedding model.
    pub model: ModelInfo,
    /// The second pass.
    pub rerank: RerankInfo,
}

/// The facts for `config`: the embedding model and the second pass. Reads `basamento.toml`
/// in `root` only to tell a set value from a default; a file that cannot be read means every
/// value is the default. Never fails, never downloads.
#[must_use]
pub fn describe(root: &Path, config: &Config, home: &Path) -> Described {
    let text = std::fs::read_to_string(root.join(config::CONFIG_FILE)).unwrap_or_default();
    let model = embed_info(config, home, reason(&text, "embed", "model"));
    let rerank = rerank_info(config, home, reason(&text, "retrieve", "rerank"));
    Described { model, rerank }
}

/// The reason `key` in `[section]` of the raw file text holds: set there, or the default.
fn reason(text: &str, section: &str, key: &str) -> &'static str {
    if config::read::field_set(text, section, key) {
        SET_REASON
    } else {
        DEFAULT_REASON
    }
}

/// The facts of the embedding model `config` names. A catalogue model runs on this machine
/// with its catalogue facts; a remote one runs at its address and has no download.
fn embed_info(config: &Config, home: &Path, reason: &'static str) -> ModelInfo {
    if config.embed.provider != "onnx" {
        return ModelInfo {
            name: config.embed.model.clone(),
            where_: remote_address(&config.embed),
            bytes: None,
            downloaded: None,
            reason,
            licence: None,
            dimensions: config.embed.dimensions,
            max_tokens: None,
            description: None,
        };
    }
    if let Some(entry) = catalogue::find(&config.embed.model) {
        return ModelInfo {
            name: entry.id.to_owned(),
            where_: "this machine".to_owned(),
            bytes: Some(entry.model.bytes + entry.tokenizer.bytes),
            downloaded: Some(on_disk(home, &[entry.model.file, entry.tokenizer.file])),
            reason,
            licence: Some(entry.licence),
            dimensions: Some(entry.dimensions),
            max_tokens: Some(entry.max_tokens),
            description: Some(entry.description),
        };
    }
    ModelInfo {
        name: config.embed.model.clone(),
        where_: "this machine".to_owned(),
        bytes: None,
        downloaded: None,
        reason,
        licence: None,
        dimensions: None,
        max_tokens: None,
        description: None,
    }
}

/// The facts of the second pass `config` asks for: off, or the one model Basamento knows.
fn rerank_info(config: &Config, home: &Path, reason: &'static str) -> RerankInfo {
    if config.retrieve.rerank == crate::rerank::NONE {
        return RerankInfo {
            off: true,
            name: None,
            where_: "this machine".to_owned(),
            bytes: None,
            downloaded: None,
            reason,
        };
    }
    RerankInfo {
        off: false,
        name: Some(config.retrieve.rerank.clone()),
        where_: "this machine".to_owned(),
        bytes: Some(crate::rerank::MODEL.bytes + crate::rerank::TOKENIZER.bytes),
        downloaded: Some(on_disk(
            home,
            &[crate::rerank::MODEL.file, crate::rerank::TOKENIZER.file],
        )),
        reason,
    }
}

/// Whether every file in `files` is already in the models folder of `home`.
fn on_disk(home: &Path, files: &[&str]) -> bool {
    let dir = fetch::models_dir(home);
    files.iter().all(|file| dir.join(file).is_file())
}

/// The address a remote embedding model runs at: its settings, or what the file says.
fn remote_address(embed: &config::Embed) -> String {
    if let Ok(Some(settings)) = remote::settings_for(embed) {
        return settings.base_url;
    }
    if let Some(url) = embed.base_url.clone() {
        return url;
    }
    match embed.provider.as_str() {
        "ollama" => remote::OLLAMA_URL.to_owned(),
        _ => remote::OPENAI_URL.to_owned(),
    }
}

/// The two lines `init`, `sync` and `status` print: the embedding model, then the second pass.
#[must_use]
pub fn render(model: &ModelInfo, rerank: &RerankInfo) -> String {
    format!("{}\n{}\n", embed_line(model), rerank_line(rerank))
}

/// The same two lines without the model's catalogue details: no licence, dimensions, token
/// limits or description. The `init` wizard prints this once after the confirm instead of
/// the full [`render`], so the sync it offers does not repeat it.
#[must_use]
pub fn render_short(model: &ModelInfo, rerank: &RerankInfo) -> String {
    format!("{}\n{}\n", embed_line_short(model), rerank_line(rerank))
}

/// One first-person line naming the embedding model, where it runs, how big its download
/// is, and the key that changes it: the short form for the wizard, without dimensions.
fn embed_line_short(model: &ModelInfo) -> String {
    let mut line = format!(
        "I embed with {} ({}) on {}",
        model.name, model.reason, model.where_
    );
    if let (Some(bytes), Some(on_disk)) = (model.bytes, model.downloaded) {
        line.push_str(&format!(
            ": about {}, {}",
            size_text(bytes),
            disk_text(on_disk)
        ));
    }
    line.push_str(". Change the model with [embed] model in basamento.toml.");
    line
}

/// One first-person line naming the embedding model, its facts, and the key that changes it.
fn embed_line(model: &ModelInfo) -> String {
    let mut line = format!(
        "I embed with {} ({}) on {}",
        model.name, model.reason, model.where_
    );
    if let (Some(bytes), Some(on_disk)) = (model.bytes, model.downloaded) {
        line.push_str(&format!(
            ": about {}, {}",
            size_text(bytes),
            disk_text(on_disk)
        ));
    }
    match (
        model.licence,
        model.dimensions,
        model.max_tokens,
        model.description,
    ) {
        (Some(licence), Some(dims), Some(tokens), Some(description)) => line.push_str(&format!(
            "; {licence}, {dims} dimensions, up to {tokens} tokens: {}",
            description.trim_end_matches('.')
        )),
        _ => {
            if let Some(dims) = model.dimensions {
                line.push_str(&format!("; {dims} dimensions"));
            }
        }
    }
    line.push_str(". Change the model with [embed] model in basamento.toml.");
    line
}

/// One first-person line naming the second pass, or that it is off, and the key that changes it.
fn rerank_line(rerank: &RerankInfo) -> String {
    if rerank.off {
        return format!(
            "My second pass is off ({}). Turn it on with [retrieve] rerank in basamento.toml.",
            rerank.reason
        );
    }
    let mut line = format!(
        "My second pass reranks with {} ({}) on {}",
        rerank.name.as_deref().unwrap_or("?"),
        rerank.reason,
        rerank.where_
    );
    if let (Some(bytes), Some(on_disk)) = (rerank.bytes, rerank.downloaded) {
        line.push_str(&format!(
            ": about {}, {}",
            size_text(bytes),
            disk_text(on_disk)
        ));
    }
    line.push_str(". Change it with [retrieve] rerank in basamento.toml.");
    line
}

/// How the download is described when its files are present or missing.
fn disk_text(on_disk: bool) -> &'static str {
    if on_disk {
        "already downloaded"
    } else {
        "not downloaded yet"
    }
}

/// The same facts as [`render`], as a JSON object with `embed` and `rerank`. A fact
/// that does not apply (the size of a remote model) is left out of the object.
#[must_use]
pub fn json(model: &ModelInfo, rerank: &RerankInfo) -> Value {
    let mut embed = serde_json::Map::new();
    embed.insert("name".to_owned(), json!(model.name));
    embed.insert("where".to_owned(), json!(model.where_));
    if let Some(bytes) = model.bytes {
        embed.insert("bytes".to_owned(), json!(bytes));
    }
    if let Some(downloaded) = model.downloaded {
        embed.insert("downloaded".to_owned(), json!(downloaded));
    }
    embed.insert("reason".to_owned(), json!(model.reason));
    embed.insert("licence".to_owned(), json!(model.licence));
    embed.insert("dimensions".to_owned(), json!(model.dimensions));
    embed.insert("max_tokens".to_owned(), json!(model.max_tokens));
    embed.insert("description".to_owned(), json!(model.description));
    let mut second = serde_json::Map::new();
    second.insert("off".to_owned(), json!(rerank.off));
    if !rerank.off {
        if let Some(name) = &rerank.name {
            second.insert("name".to_owned(), json!(name));
        }
        second.insert("where".to_owned(), json!(rerank.where_));
    }
    if let Some(bytes) = rerank.bytes {
        second.insert("bytes".to_owned(), json!(bytes));
    }
    if let Some(downloaded) = rerank.downloaded {
        second.insert("downloaded".to_owned(), json!(downloaded));
    }
    second.insert("reason".to_owned(), json!(rerank.reason));
    json!({ "embed": Value::Object(embed), "rerank": Value::Object(second) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embed::MODEL_ID;

    /// A collection folder holding `toml` as its `basamento.toml`.
    fn root_with(toml: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join(config::CONFIG_FILE), toml).expect("config written");
        dir
    }

    /// The facts for `toml` in an empty Basamento home.
    fn described_with(toml: &str) -> (tempfile::TempDir, tempfile::TempDir, Described) {
        let root = root_with(toml);
        let home = tempfile::tempdir().expect("home");
        let config = config::load(root.path()).expect("config loads");
        let facts = describe(root.path(), &config, home.path());
        (root, home, facts)
    }

    #[test]
    fn the_default_model_is_named_with_its_reason_and_size() {
        let (_root, _home, facts) = described_with("");
        let entry = catalogue::find(MODEL_ID).expect("the default is catalogued");
        assert_eq!(facts.model.name, MODEL_ID);
        assert_eq!(facts.model.reason, DEFAULT_REASON);
        assert_eq!(facts.model.where_, "this machine");
        assert_eq!(
            facts.model.bytes,
            Some(entry.model.bytes + entry.tokenizer.bytes)
        );
        assert_eq!(facts.model.downloaded, Some(false));
        assert_eq!(facts.model.licence, Some(entry.licence));
        assert_eq!(facts.model.dimensions, Some(entry.dimensions));
        assert_eq!(facts.model.max_tokens, Some(entry.max_tokens));
        assert_eq!(facts.model.description, Some(entry.description));
        assert!(facts.rerank.off);
        assert_eq!(facts.rerank.reason, DEFAULT_REASON);
        let text = render(&facts.model, &facts.rerank);
        assert!(text.contains("I embed with"), "{text}");
        assert!(text.contains("(default)"), "{text}");
        assert!(text.contains("this machine"), "{text}");
        assert!(text.contains("not downloaded yet"), "{text}");
        assert!(text.contains("[embed]"), "{text}");
        assert!(text.contains("[retrieve]"), "{text}");
        assert!(text.contains("My second pass is off"), "{text}");
        assert!(!text.contains(".."), "{text}");
        let document = json(&facts.model, &facts.rerank);
        assert_eq!(document["rerank"]["off"], true, "{document}");
        for key in ["name", "where", "bytes", "downloaded"] {
            assert!(document["rerank"].get(key).is_none(), "{key}: {document}");
        }
    }

    #[test]
    fn the_short_lines_name_model_place_size_and_key_only() {
        let (_root, _home, facts) = described_with("");
        let entry = catalogue::find(MODEL_ID).expect("the default is catalogued");
        let total = entry.model.bytes + entry.tokenizer.bytes;
        let short = render_short(&facts.model, &facts.rerank);
        assert!(short.contains("I embed with"), "{short}");
        assert!(short.contains(MODEL_ID), "{short}");
        assert!(short.contains("this machine"), "{short}");
        assert!(short.contains(&size_text(total)), "{short}");
        assert!(short.contains("[embed] model"), "{short}");
        assert!(short.contains("My second pass is off"), "{short}");
        assert!(!short.contains("dimensions"), "{short}");
        assert!(!short.contains("tokens"), "{short}");
        assert!(
            !short.contains("licence") && !short.contains("MIT"),
            "{short}"
        );
        assert_eq!(short.lines().count(), 2, "{short}");
    }

    #[test]
    fn a_configured_model_names_the_file_as_its_reason() {
        let id = "intfloat/multilingual-e5-base";
        let (_root, _home, facts) = described_with(&format!("[embed]\nmodel = \"{id}\"\n"));
        let entry = catalogue::find(id).expect("catalogued");
        assert_eq!(facts.model.name, id);
        assert_eq!(facts.model.reason, SET_REASON);
        assert_eq!(
            facts.model.bytes,
            Some(entry.model.bytes + entry.tokenizer.bytes)
        );
        assert_eq!(facts.model.downloaded, Some(false));
        let text = render(&facts.model, &facts.rerank);
        assert!(text.contains("(set in basamento.toml)"), "{text}");
    }

    #[test]
    fn a_remote_model_omits_its_size_and_disk_state() {
        let url = "https://example.com/v1";
        let toml = format!(
            "[embed]\nprovider = \"openai\"\nmodel = \"text-embedding-3-small\"\nbase_url = \"{url}\"\ndimensions = 1536\n"
        );
        let (_root, _home, facts) = described_with(&toml);
        assert_eq!(facts.model.name, "text-embedding-3-small");
        assert_eq!(facts.model.reason, SET_REASON);
        assert_eq!(facts.model.where_, url);
        assert_eq!(facts.model.bytes, None);
        assert_eq!(facts.model.downloaded, None);
        assert_eq!(facts.model.dimensions, Some(1536));
        let text = render(&facts.model, &facts.rerank);
        assert!(text.contains(url), "{text}");
        assert!(!text.contains("about"), "{text}");
        assert!(!text.contains("downloaded"), "{text}");
        let document = json(&facts.model, &facts.rerank);
        assert!(document["embed"].get("bytes").is_none(), "{document}");
        assert!(document["embed"].get("downloaded").is_none(), "{document}");
    }

    #[test]
    fn ollama_uses_its_default_address_and_omits_download_facts() {
        let toml = "[embed]\nprovider = \"ollama\"\nmodel = \"nomic-embed-text\"\n";
        let (_root, _home, facts) = described_with(toml);
        assert_eq!(facts.model.name, "nomic-embed-text");
        assert_eq!(facts.model.reason, SET_REASON);
        assert_eq!(facts.model.where_, remote::OLLAMA_URL);
        assert_eq!(facts.model.bytes, None);
        assert_eq!(facts.model.downloaded, None);
        let text = render(&facts.model, &facts.rerank);
        assert!(text.contains(remote::OLLAMA_URL), "{text}");
        assert!(!text.contains("downloaded"), "{text}");
    }

    #[test]
    fn model_files_on_disk_count_as_downloaded() {
        let root = root_with("");
        let home = tempfile::tempdir().expect("home");
        let dir = fetch::models_dir(home.path());
        std::fs::create_dir_all(&dir).expect("models folder");
        let entry = catalogue::find(MODEL_ID).expect("the default is catalogued");
        std::fs::write(dir.join(entry.model.file), b"model").expect("model file");
        std::fs::write(dir.join(entry.tokenizer.file), b"tokenizer").expect("tokenizer file");
        let config = config::load(root.path()).expect("config loads");
        let facts = describe(root.path(), &config, home.path());
        assert_eq!(facts.model.downloaded, Some(true));
        let text = render(&facts.model, &facts.rerank);
        assert!(text.contains("already downloaded"), "{text}");
    }

    #[test]
    fn a_second_pass_names_its_model_and_reason() {
        let toml = format!("[retrieve]\nrerank = \"{}\"\n", crate::rerank::MODEL_NAME);
        let (_root, _home, facts) = described_with(&toml);
        assert!(!facts.rerank.off);
        assert_eq!(
            facts.rerank.name.as_deref(),
            Some(crate::rerank::MODEL_NAME)
        );
        assert_eq!(facts.rerank.reason, SET_REASON);
        assert_eq!(
            facts.rerank.bytes,
            Some(crate::rerank::MODEL.bytes + crate::rerank::TOKENIZER.bytes)
        );
        let text = render(&facts.model, &facts.rerank);
        assert!(text.contains("My second pass reranks with"), "{text}");
        assert!(text.contains("[retrieve] rerank"), "{text}");
        let document = json(&facts.model, &facts.rerank);
        assert_eq!(document["rerank"]["off"], false, "{document}");
        assert_eq!(
            document["rerank"]["name"],
            crate::rerank::MODEL_NAME,
            "{document}"
        );
        assert_eq!(document["rerank"]["where"], "this machine", "{document}");
        assert_eq!(
            document["rerank"]["bytes"],
            crate::rerank::MODEL.bytes + crate::rerank::TOKENIZER.bytes,
            "{document}"
        );
        assert_eq!(document["rerank"]["downloaded"], false, "{document}");
    }
}
