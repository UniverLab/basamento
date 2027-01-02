//! Runs the real `basamento` binary in temporary folders.
#![cfg_attr(
    test,
    allow(
        clippy::string_slice,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap
    )
)]

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use basamento_core::embed::fake::FakeEmbedder;
use serde_json::Value;
use tempfile::TempDir;

#[cfg(test)]
fn run(dir: &Path, args: &[&str]) -> Output {
    // The registry of collections lives in a folder of the test's own, never in the home.
    Command::new(env!("CARGO_BIN_EXE_basamento"))
        .args(args)
        .current_dir(dir)
        .env("BASAMENTO_HOME", dir.join(".home"))
        .output()
        .expect("basamento runs")
}

#[cfg(test)]
fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8")
}

#[cfg(test)]
fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("stderr is UTF-8")
}

/// Builds a collection through the library with the fake embedder: the binary's
/// `sync` would download the real model, which tests never do.
#[cfg(test)]
fn collection_with_note(note: &str) -> TempDir {
    let dir = TempDir::new().expect("temp dir");
    basamento_core::init(dir.path()).expect("init");
    fs::create_dir_all(dir.path().join("notes")).expect("notes folder");
    fs::write(dir.path().join("notes/a.md"), note).expect("note written");
    basamento_core::sync_with(dir.path(), &mut FakeEmbedder::new(), &mut |_| {}).expect("sync");
    dir
}

#[test]
fn init_writes_config_index_folder_and_ignore_file() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(dir.path(), &["init"]);
    assert!(output.status.success());
    let config = fs::read_to_string(dir.path().join("basamento.toml")).expect("basamento.toml");
    assert!(config.contains("max_passage_chars = 1600"));
    assert!(config.contains("overlap_chars = 200"));
    let ignore = fs::read_to_string(dir.path().join(".basamento/.gitignore")).expect("ignore file");
    assert_eq!(ignore, "*\n");
    assert!(stdout(&output).contains("basamento sync"));
}

/// Without a terminal every `init` spelling writes the defaults at once: `--yes` changes
/// nothing, and `--name` only changes the registration.
#[test]
fn nonterminal_yes_name_byte_identical() {
    let plain = TempDir::new().expect("temp dir");
    let yes = TempDir::new().expect("temp dir");
    let plain_root = plain.path().join("notes");
    let yes_root = yes.path().join("notes");
    fs::create_dir_all(&plain_root).expect("folder");
    fs::create_dir_all(&yes_root).expect("folder");
    let plain_out = run(&plain_root, &["init"]);
    let yes_out = run(&yes_root, &["init", "--yes"]);
    assert!(plain_out.status.success());
    assert!(yes_out.status.success());
    let plain_text = stdout(&plain_out).replace(&plain_root.display().to_string(), "<dir>");
    let yes_text = stdout(&yes_out).replace(&yes_root.display().to_string(), "<dir>");
    assert_eq!(plain_text, yes_text);

    let named = TempDir::new().expect("temp dir");
    let named_out = run(named.path(), &["init", "--name", "papers"]);
    assert!(named_out.status.success());
    assert!(stdout(&named_out).contains("papers"));
    assert!(named.path().join("basamento.toml").is_file());
}

#[test]
fn init_in_a_folder_with_a_collection_changes_nothing() {
    let dir = TempDir::new().expect("temp dir");
    fs::write(
        dir.path().join("basamento.toml"),
        "[chunk]\noverlap_chars = 10\n",
    )
    .expect("config written");
    let output = run(dir.path(), &["init"]);
    assert!(output.status.success());
    let config = fs::read_to_string(dir.path().join("basamento.toml")).expect("basamento.toml");
    assert_eq!(config, "[chunk]\noverlap_chars = 10\n");
    assert!(!dir.path().join(".basamento").exists());
    assert!(stdout(&output).contains("nothing was changed"));
    assert!(
        stdout(&output).contains("basamento recipe"),
        "stdout: {}",
        stdout(&output)
    );
}

#[test]
fn query_finds_words_without_accents_or_case() {
    let dir = collection_with_note("# Lab\n\n## Setup\n\nCalibración de la balanza cada semana.\n");
    let output = run(dir.path(), &["query", "calibracion", "--mode", "words"]);
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("Calibración de la balanza"), "output: {text}");
    assert!(text.contains("notes/a.md, lines 3-5"), "output: {text}");
    assert!(text.contains("Lab > Setup"), "output: {text}");
}

#[test]
fn query_without_a_collection_names_init() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(dir.path(), &["query", "anything"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("basamento setup"),
        "stderr: {}",
        stderr(&output)
    );
}

#[test]
fn query_on_an_index_with_no_passages_says_the_collection_is_empty() {
    let dir = TempDir::new().expect("temp dir");
    basamento_core::init(dir.path()).expect("init");
    fs::write(dir.path().join("pic.png"), [0x89, b'P', b'N', b'G']).expect("image written");
    basamento_core::sync_with(dir.path(), &mut FakeEmbedder::new(), &mut |_| {}).expect("sync");
    let output = run(dir.path(), &["query", "gearbox", "--mode", "words"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("The collection is empty"), "output: {text}");
    assert!(!text.contains("Try other words"), "output: {text}");
}

#[test]
fn query_with_no_match_in_a_filled_index_suggests_other_words() {
    let dir = collection_with_note("The gearbox needs oil.\n");
    let output = run(dir.path(), &["query", "zebra", "--mode", "words"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("Try other words"), "output: {text}");
    assert!(!text.contains("The collection is empty"), "output: {text}");
}

#[test]
fn sync_without_a_collection_names_init() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(dir.path(), &["sync"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("basamento setup"));
}

#[test]
fn subfolder_uses_the_nearest_parent_collection() {
    let dir = collection_with_note("The gearbox needs oil.\n");
    let sub = dir.path().join("notes");
    let output = run(&sub, &["query", "gearbox", "--mode", "words"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(stdout(&output).contains("notes/a.md"));
}

#[test]
fn query_json_has_version_and_results() {
    let dir = collection_with_note("The gearbox needs oil.\n");
    let output = run(
        dir.path(),
        &["query", "gearbox", "--json", "--mode", "words"],
    );
    assert!(output.status.success());
    let document: Value = serde_json::from_str(&stdout(&output)).expect("valid JSON");
    assert_eq!(document["version"], 4);
    assert_eq!(document["pending_files"], 0);
    assert_eq!(document["mode"], "words");
    assert_eq!(document["query"], "gearbox");
    let first = &document["results"][0];
    assert_eq!(first["file"], "notes/a.md");
    assert_eq!(first["start_line"], 1);
    assert_eq!(first["end_line"], 1);
    assert!(first["text"].as_str().expect("text").contains("gearbox"));
}

#[test]
fn query_json_error_is_json_on_stdout_with_code() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(dir.path(), &["query", "anything", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let document: Value = serde_json::from_str(&stdout(&output)).expect("error is JSON on stdout");
    assert_eq!(document["version"], 4);
    assert_eq!(document["error"]["code"], "no_collection");
    assert!(document["error"]["message"]
        .as_str()
        .expect("message")
        .contains("basamento setup"));
}

#[test]
fn query_with_no_words_is_a_usage_error() {
    let dir = collection_with_note("Some words.\n");
    let output = run(dir.path(), &["query"]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn sync_with_an_unsupported_model_fails_before_any_download() {
    let dir = collection_with_note("Some words.\n");
    fs::write(
        dir.path().join("basamento.toml"),
        "[embed]\nmodel = \"someone/other-model\"\n",
    )
    .expect("config rewritten");
    let output = run(dir.path(), &["sync"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("someone/other-model is not supported"),
        "stderr: {}",
        stderr(&output)
    );
    assert!(stdout(&output).is_empty(), "stdout: {}", stdout(&output));
}

#[test]
fn hybrid_query_refuses_an_index_built_with_another_model() {
    let dir = collection_with_note("The gearbox needs oil.\n");
    fs::write(
        dir.path().join("basamento.toml"),
        "[embed]\nmodel = \"someone/other-model\"\n",
    )
    .expect("config rewritten");
    let output = run(dir.path(), &["query", "gearbox"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("sync"),
        "stderr: {}",
        stderr(&output)
    );
    assert!(stdout(&output).is_empty(), "stdout: {}", stdout(&output));
}

#[test]
fn status_outside_a_collection_exits_one() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(dir.path(), &["status"]);
    assert_eq!(output.status.code(), Some(1), "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("basamento"),
        "stderr: {}",
        stderr(&output)
    );
}

#[test]
fn status_json_has_version_one_and_the_same_verdict_as_the_text() {
    let dir = TempDir::new().expect("temp dir");
    assert!(run(dir.path(), &["init"]).status.success());
    let output = run(dir.path(), &["status", "--json"]);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let json: Value = serde_json::from_str(&stdout(&output)).expect("status prints JSON");
    assert_eq!(json["version"], 1);
    assert_eq!(json["verdict"], "out_of_date");
    assert_eq!(json["problems"][0]["fix"], "basamento sync");
}

/// A collection whose `basamento.toml` is `config`, with `notes` as files, indexed for the base
/// environment with the fake embedder.
#[cfg(test)]
fn configured_collection(config: &str, notes: &[&str]) -> TempDir {
    let dir = TempDir::new().expect("temp dir");
    basamento_core::init(dir.path()).expect("init");
    fs::write(dir.path().join("basamento.toml"), config).expect("config written");
    fs::create_dir_all(dir.path().join("notes")).expect("notes folder");
    for (n, note) in notes.iter().enumerate() {
        fs::write(dir.path().join(format!("notes/n{n}.md")), note).expect("note written");
    }
    basamento_core::sync_with(dir.path(), &mut FakeEmbedder::new(), &mut |_| {}).expect("sync");
    dir
}

#[test]
fn query_takes_top_k_and_mode_from_basamento_toml() {
    let dir = configured_collection(
        "[retrieve]\nmode = \"words\"\ntop_k = 1\n",
        &[
            "The gearbox needs oil.\n",
            "Check the gearbox every week.\n",
        ],
    );
    let output = run(dir.path(), &["query", "gearbox", "--json"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let document: Value = serde_json::from_str(&stdout(&output)).expect("json");
    let results = document["results"].as_array().expect("results");
    assert_eq!(results.len(), 1, "top_k of the file is the limit");
    assert_eq!(
        results[0]["found_by"], "words",
        "mode of the file is the search"
    );
    assert!(
        results[0].get("matched").is_none(),
        "without parents a hit has no matched key"
    );
}

#[test]
fn with_parents_one_result_lists_the_passages_that_found_it() {
    let dir = configured_collection(
        "[chunk]\nmax_passage_chars = 40\noverlap_chars = 0\nparent = true\nparent_max = 400\n\n[retrieve]\nmode = \"words\"\n",
        &["# Gearbox\n\nThe gearbox needs oil every month.\n\nCheck the gearbox seals.\n"],
    );
    let output = run(dir.path(), &["query", "gearbox", "--json"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let document: Value = serde_json::from_str(&stdout(&output)).expect("json");
    let results = document["results"].as_array().expect("results");
    assert_eq!(
        results.len(),
        1,
        "two passages of one parent give one result"
    );
    let matched = results[0]["matched"].as_array().expect("matched");
    assert!(
        matched.len() >= 2,
        "each passage that mentions the word found the parent, got {}",
        matched.len()
    );
}

#[test]
fn query_flags_win_over_basamento_toml() {
    let dir = configured_collection(
        "[retrieve]\nmode = \"words\"\ntop_k = 1\n",
        &[
            "The gearbox needs oil.\n",
            "Check the gearbox every week.\n",
        ],
    );
    let output = run(
        dir.path(),
        &[
            "query", "gearbox", "--json", "--limit", "2", "--mode", "words",
        ],
    );
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let document: Value = serde_json::from_str(&stdout(&output)).expect("json");
    assert_eq!(document["results"].as_array().expect("results").len(), 2);
}

#[test]
fn query_with_an_unknown_env_is_refused_by_name_before_any_work() {
    let dir = configured_collection(
        "[env.lab.store]\ntype = \"sqlite\"\n",
        &["The gearbox needs oil.\n"],
    );
    let output = run(dir.path(), &["query", "gearbox", "--env", "nope"]);
    assert_eq!(output.status.code(), Some(1));
    let text = stderr(&output);
    assert!(text.contains("no environment named nope"), "stderr: {text}");
    assert!(
        text.contains("lab"),
        "stderr names the environments: {text}"
    );
}

#[test]
fn query_env_reads_only_its_own_index() {
    let dir = TempDir::new().expect("temp dir");
    basamento_core::init(dir.path()).expect("init");
    fs::write(
        dir.path().join("basamento.toml"),
        "[env.lab.store]\ntype = \"sqlite\"\n",
    )
    .expect("config written");
    fs::create_dir_all(dir.path().join("notes")).expect("notes folder");
    fs::write(dir.path().join("notes/a.md"), "The gearbox needs oil.\n").expect("note");
    basamento_core::sync::sync_with_in(
        dir.path(),
        Some("lab"),
        &mut FakeEmbedder::new(),
        &mut |_| {},
    )
    .expect("sync of lab");
    let lab = run(
        dir.path(),
        &["query", "gearbox", "--env", "lab", "--mode", "words"],
    );
    assert!(lab.status.success(), "stderr: {}", stderr(&lab));
    assert!(
        stdout(&lab).contains("The gearbox needs oil"),
        "stdout: {}",
        stdout(&lab)
    );
    let base = run(dir.path(), &["query", "gearbox", "--mode", "words"]);
    assert_eq!(
        base.status.code(),
        Some(1),
        "the base index was never synced"
    );
}

#[test]
fn sync_with_an_unknown_env_names_the_existing_ones_and_registers_nothing() {
    let dir = configured_collection(
        "[env.lab.store]\ntype = \"sqlite\"\n",
        &["The gearbox needs oil.\n"],
    );
    let before = stdout(&run(dir.path(), &["collections"]));
    let output = run(dir.path(), &["sync", "--env", "nope"]);
    assert_eq!(output.status.code(), Some(1));
    let text = stderr(&output);
    assert!(text.contains("no environment named nope"), "stderr: {text}");
    assert!(
        text.contains("lab"),
        "stderr names the environments: {text}"
    );
    assert!(
        !dir.path().join(".home/collections.toml").exists(),
        "a refused sync registers nothing"
    );
    assert_eq!(
        stdout(&run(dir.path(), &["collections"])),
        before,
        "the list of collections did not change"
    );
}

#[test]
fn eval_with_an_unknown_env_is_refused_before_the_questions_are_read() {
    // No question file is written: the refusal must come before the file is looked for.
    let dir = configured_collection(
        "[env.lab.store]\ntype = \"sqlite\"\n",
        &["The gearbox needs oil.\n"],
    );
    let output = run(dir.path(), &["eval", "--env", "nope"]);
    assert_eq!(output.status.code(), Some(1));
    let text = stderr(&output);
    assert!(text.contains("no environment named nope"), "stderr: {text}");
    assert!(
        text.contains("lab"),
        "stderr names the environments: {text}"
    );
}

#[test]
fn eval_without_a_questions_file_says_what_to_write_there() {
    let dir = configured_collection("", &["The gearbox needs oil.\n"]);
    let output = run(dir.path(), &["eval"]);
    assert_eq!(output.status.code(), Some(1));
    let text = stderr(&output);
    assert!(
        text.contains("eval needs questions in eval/qa.jsonl"),
        "stderr: {text}"
    );
    assert!(
        text.contains("expected_sources"),
        "stderr shows an example line: {text}"
    );
}

#[test]
fn eval_with_a_bad_questions_line_names_the_file_and_line() {
    // The binary loads the model before it parses the questions, so a bad line is
    // covered where it is parsed: `parse_qa` names the file, the line and an example.
    let err =
        basamento_core::eval::parse_qa("eval/qa.jsonl", "{\"query\": 3}\n").expect_err("bad line");
    let message = err.to_string();
    assert!(message.contains("eval/qa.jsonl line 1"), "{message}");
    assert!(message.contains("expected_sources"), "{message}");
}

/// The text of the first passage that `query "gearbox oil"` finds in `mode`, in the library
/// with the fake embedder, so no model is downloaded. `config` is the file's text.
#[cfg(test)]
fn first_passage(config: &str, mode: basamento_core::query::Mode) -> String {
    let dir = configured_collection(
        config,
        &["gearbox oil gearbox oil gearbox oil\n", "gearbox oil\n"],
    );
    let mut fake = FakeEmbedder::new();
    let embedder: Option<&mut dyn basamento_core::embed::Embedder> = match mode {
        basamento_core::query::Mode::Words => None,
        _ => Some(&mut fake),
    };
    let hits = basamento_core::query::query_in(dir.path(), None, "gearbox oil", mode, 1, embedder)
        .expect("query");
    hits[0].entry.passage.text.clone()
}

#[test]
fn alpha_in_basamento_toml_sets_the_weight_of_meaning_in_hybrid_search() {
    use basamento_core::query::Mode;
    let words = first_passage("", Mode::Words);
    let meaning = first_passage("", Mode::Meaning);
    assert_ne!(
        words, meaning,
        "the two searches must disagree for this test"
    );
    assert_eq!(
        first_passage("[retrieve]\nalpha = 0.0\n", Mode::Hybrid),
        words
    );
    assert_eq!(
        first_passage("[retrieve]\nalpha = 1.0\n", Mode::Hybrid),
        meaning
    );
}

#[test]
fn query_where_keeps_the_matching_documents_and_names_a_field_no_document_has() {
    let dir = collection_with_note("---\nstatus: open\n---\n\nalpha open note\n");
    let base = ["query", "alpha", "--mode", "words", "--json"];
    let output = run(
        dir.path(),
        &[&base[..], &["--where", "status = \"open\""]].concat(),
    );
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let value: Value = serde_json::from_str(&stdout(&output)).expect("JSON");
    assert_eq!(value["results"].as_array().expect("results").len(), 1);
    assert!(value["missing_fields"].as_array().expect("list").is_empty());

    let output = run(
        dir.path(),
        &[&base[..], &["--where", "meta.colour = \"red\""]].concat(),
    );
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let value: Value = serde_json::from_str(&stdout(&output)).expect("JSON");
    assert!(value["results"].as_array().expect("results").is_empty());
    assert_eq!(value["missing_fields"][0]["field"], "colour");
    assert!(
        stderr(&output).contains("`colour`"),
        "stderr: {}",
        stderr(&output)
    );
}

#[test]
fn query_where_refuses_a_condition_it_cannot_read_with_its_column_and_an_example() {
    let dir = collection_with_note("alpha\n");
    let output = run(
        dir.path(),
        &[
            "query",
            "alpha",
            "--mode",
            "words",
            "--where",
            "status open",
        ],
    );
    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(text.contains("column"), "stderr: {text}");
    assert!(text.contains("Example:"), "stderr: {text}");
}

#[test]
fn skill_prints_the_agent_skill_and_exits_zero() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(dir.path(), &["skill"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    for heading in [
        "## When to search",
        "## How to write a good question",
        "## How to cite",
    ] {
        assert!(text.contains(heading), "the skill has `{heading}`: {text}");
    }
}

#[test]
fn by_document_conflicts_with_in_and_all() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(
        dir.path(),
        &["query", "gearbox", "--by-document", "--in", "papers"],
    );
    assert_eq!(output.status.code(), Some(2));
    let message = stderr(&output);
    assert!(message.contains("--by-document"), "usage: {message}");
    assert!(message.contains("--in"), "usage: {message}");
    let output = run(dir.path(), &["query", "gearbox", "--by-document", "--all"]);
    assert_eq!(output.status.code(), Some(2));
    let message = stderr(&output);
    assert!(message.contains("--by-document"), "usage: {message}");
    assert!(message.contains("--all"), "usage: {message}");
}

#[test]
fn by_document_words_lists_each_document_once() {
    let dir = TempDir::new().expect("temp dir");
    basamento_core::init(dir.path()).expect("init");
    // `a.md` holds two matching passages (each near the passage limit, so neither packs
    // into the other): an ordinary query would print it twice, grouped it prints once.
    let first = "Gearbox oil keeps the workshop balance. ".repeat(30);
    let second = "Gearbox filters keep the workshop balance. ".repeat(30);
    fs::write(
        dir.path().join("a.md"),
        format!("{}\n\n{}\n", first.trim_end(), second.trim_end()),
    )
    .expect("note");
    fs::write(dir.path().join("b.md"), "Check the gearbox filter.\n").expect("note");
    basamento_core::sync_with(dir.path(), &mut FakeEmbedder::new(), &mut |_| {}).expect("sync");
    let output = run(
        dir.path(),
        &["query", "gearbox", "--by-document", "--mode", "words"],
    );
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("a.md"), "output: {text}");
    assert!(text.contains("b.md"), "output: {text}");
    let output = run(
        dir.path(),
        &[
            "query",
            "gearbox",
            "--by-document",
            "--json",
            "--mode",
            "words",
        ],
    );
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let document: Value = serde_json::from_str(&stdout(&output)).expect("valid JSON");
    let results = document["results"].as_array().expect("results");
    assert_eq!(results.len(), 2);
    assert_ne!(results[0]["file"], results[1]["file"]);
    assert!(results[0].get("rerank_score").is_none());
}

#[test]
fn init_in_a_new_folder_names_the_default_model_and_why() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(dir.path(), &["init"]);
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(
        text.contains("I embed with intfloat/multilingual-e5-small (default)"),
        "stdout: {text}"
    );
    assert!(text.contains("this machine"), "stdout: {text}");
    assert!(
        text.contains("My second pass is off (default)"),
        "stdout: {text}"
    );
    assert!(text.contains("[embed]"), "stdout: {text}");
    assert!(text.contains("[retrieve] rerank"), "stdout: {text}");
}

#[test]
fn init_in_an_existing_folder_names_the_configured_model() {
    let dir = TempDir::new().expect("temp dir");
    fs::write(
        dir.path().join("basamento.toml"),
        "[embed]\nmodel = \"intfloat/multilingual-e5-base\"\n",
    )
    .expect("config written");
    let output = run(dir.path(), &["init"]);
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("nothing was changed"), "stdout: {text}");
    assert!(
        text.contains("I embed with intfloat/multilingual-e5-base (set in basamento.toml)"),
        "stdout: {text}"
    );
    assert!(
        text.contains("My second pass is off (default)"),
        "stdout: {text}"
    );
}

#[test]
fn sync_names_the_model_before_any_download() {
    let dir = collection_with_note("Some words.\n");
    fs::write(
        dir.path().join("basamento.toml"),
        "[embed]\nmodel = \"someone/other-model\"\n",
    )
    .expect("config rewritten");
    let output = run(dir.path(), &["sync"]);
    assert_eq!(output.status.code(), Some(1));
    let errors = stderr(&output);
    assert!(
        errors.contains("I embed with someone/other-model (set in basamento.toml)"),
        "stderr: {errors}"
    );
    let model_at = errors.find("I embed with").expect("model line");
    let failure_at = errors
        .find("someone/other-model is not supported")
        .expect("failure");
    assert!(model_at < failure_at, "stderr: {errors}");
    assert!(stdout(&output).is_empty(), "stdout: {}", stdout(&output));
}

#[test]
fn sync_dry_run_json_keeps_stdout_as_pure_json() {
    let dir = collection_with_note("Some words.\n");
    let output = run(dir.path(), &["sync", "--dry-run", "--json"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let document: Value = serde_json::from_str(&stdout(&output)).expect("stdout is pure JSON");
    assert_eq!(document["dry_run"], true);
    let errors = stderr(&output);
    assert!(errors.contains("I embed with"), "stderr: {errors}");
    assert!(errors.contains("My second pass is off"), "stderr: {errors}");
}

#[test]
fn force_without_write_is_refused_by_the_parser() {
    let dir = TempDir::new().expect("temp dir");
    // No collection is needed: the argument parser refuses before anything runs.
    let output = run(dir.path(), &["eval", "--matrix", "--force"]);
    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("--write"),
        "stderr: {}",
        stderr(&output)
    );
}

#[test]
fn recipe_without_a_terminal_prints_current_recipe_and_writes_nothing() {
    let dir = TempDir::new().expect("temp dir");
    let original = "# keep comment\n[embed]\nmodel = \"intfloat/multilingual-e5-base\"\n\n[retrieve]\nmode = \"words\"\n";
    fs::write(dir.path().join("basamento.toml"), original).expect("config");

    let output = run(dir.path(), &["recipe"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("Reads"), "stdout: {text}");
    assert!(
        text.contains("intfloat/multilingual-e5-base"),
        "stdout: {text}"
    );
    assert!(text.contains("matches words only"), "stdout: {text}");
    assert!(
        text.contains(basamento_core::recipe::EVAL_HINT),
        "stdout: {text}"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("basamento.toml")).expect("config"),
        original
    );

    let other = TempDir::new().expect("temp dir");
    let by_path = run(other.path(), &["recipe", &dir.path().display().to_string()]);
    assert!(by_path.status.success(), "stderr: {}", stderr(&by_path));
    assert_eq!(stdout(&by_path), text);
}

#[test]
fn setup_is_listed_and_init_is_a_hidden_alias() {
    let dir = TempDir::new().expect("temp dir");
    let help = stdout(&run(dir.path(), &["--help"]));
    assert!(help.contains("  setup"), "help missing setup: {help}");
    assert!(!help.contains("init"), "help must hide init: {help}");

    let setup_help = stdout(&run(dir.path(), &["setup", "--help"]));
    assert!(
        !setup_help.contains("init"),
        "setup --help must hide init: {setup_help}"
    );
    assert!(setup_help.contains("--name"), "{setup_help}");
    assert!(setup_help.contains("--yes"), "{setup_help}");

    let via_setup = TempDir::new().expect("temp dir");
    let via_init = TempDir::new().expect("temp dir");
    let s_dir = via_setup.path().join("col");
    let i_dir = via_init.path().join("col");
    fs::create_dir_all(&s_dir).expect("setup dir");
    fs::create_dir_all(&i_dir).expect("init dir");
    let s_out = run(&s_dir, &["setup", "--name", "docs", "--yes"]);
    let i_out = run(&i_dir, &["init", "--name", "docs", "--yes"]);
    assert!(s_out.status.success(), "stderr: {}", stderr(&s_out));
    assert!(i_out.status.success(), "stderr: {}", stderr(&i_out));
    assert_eq!(
        stdout(&s_out).replace(&s_dir.display().to_string(), "<dir>"),
        stdout(&i_out).replace(&i_dir.display().to_string(), "<dir>")
    );
    assert_eq!(
        fs::read_to_string(s_dir.join("basamento.toml")).expect("setup toml"),
        fs::read_to_string(i_dir.join("basamento.toml")).expect("init toml")
    );
}

#[test]
fn no_basamento_init_remains_in_user_facing_text() {
    let dir = TempDir::new().expect("temp dir");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let sources = vec![
        ("--help".to_owned(), stdout(&run(dir.path(), &["--help"]))),
        (
            "setup --help".to_owned(),
            stdout(&run(dir.path(), &["setup", "--help"])),
        ),
        (
            "skill --references".to_owned(),
            stdout(&run(dir.path(), &["skill", "--references"])),
        ),
    ];
    for (name, text) in sources {
        assert!(
            !text.contains("basamento init"),
            "`basamento init` found in {name}"
        );
    }
    let files = [
        "README.md",
        "docs/reference/commands.md",
        "docs/reference/config.md",
        "docs/reference/errors.md",
        "docs/reference/json.md",
        "crates/basamento-core/src/error.rs",
        "crates/basamento/src/listing.rs",
    ];
    for rel in files {
        let text = fs::read_to_string(root.join(rel)).expect(rel);
        assert!(
            !text.contains("basamento init"),
            "`basamento init` found in {rel}"
        );
    }
}
