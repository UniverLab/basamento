//! The agent skill and the program agree: every command, option and configuration key that the
//! skill names exists, the skill stays short enough to read in one go, and its reference files
//! print. Runs the real binary in temporary folders; no network, and nothing is read from the home.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

/// The sections of `basamento.toml` that the skill may name as `section.key`.
const SECTIONS: [&str; 7] = [
    "source", "parse", "chunk", "embed", "store", "retrieve", "eval",
];

/// Tables that the skill names and that hold no key of their own until the user writes one (their
/// entries are commands or readers). The skill names them in brackets, as the file does.
const OPTIONAL_TABLES: [&str; 3] = ["eval.matrix", "parse.commands", "parse.readers"];

const REFERENCE_NAMES: [&str; 3] = ["setup.md", "settings.md", "evaluate.md"];

#[cfg(test)]
fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_basamento"))
        .args(args)
        .current_dir(dir)
        .env("BASAMENTO_HOME", dir.join(".home"))
        .output()
        .expect("basamento runs")
}

#[cfg(test)]
fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("output is UTF-8")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The skill and each reference file, as the repository holds them, by name.
#[cfg(test)]
fn skill_texts() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/skill");
    let mut texts = vec![("SKILL.md".to_owned(), read(&dir.join("SKILL.md")))];
    for name in REFERENCE_NAMES {
        texts.push((name.to_owned(), read(&dir.join("references").join(name))));
    }
    texts
}

#[cfg(test)]
fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

/// The text inside each backtick pair, and each fenced block: the odd pieces of a split on
/// backticks. A fence is three backticks, so its body falls on the inside pieces too.
fn inside_backticks(text: &str) -> impl Iterator<Item = &str> {
    text.split('`').skip(1).step_by(2)
}

/// The lines under a clap heading such as `Commands:`, up to the next blank line.
fn section<'a>(text: &'a str, heading: &str) -> Vec<&'a str> {
    text.lines()
        .skip_while(|line| *line != heading)
        .skip(1)
        .take_while(|line| !line.trim().is_empty())
        .collect()
}

/// The subcommand names of a help text, without clap's own `help`.
fn subcommands(text: &str) -> BTreeSet<String> {
    section(text, "Commands:")
        .into_iter()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| *name != "help")
        .map(str::to_owned)
        .collect()
}

/// The help of the program and of each of its subcommands, one after another.
#[cfg(test)]
fn all_help() -> (BTreeSet<String>, String) {
    let dir = TempDir::new().expect("temp dir");
    let top = stdout(&run(dir.path(), &["--help"]));
    let names = subcommands(&top);
    let mut text = top;
    for name in &names {
        text.push_str(&stdout(&run(dir.path(), &[name, "--help"])));
    }
    (names, text)
}

/// The words that follow `basamento ` inside backticks: the commands the text names.
fn commands_named(text: &str) -> BTreeSet<String> {
    inside_backticks(text)
        .flat_map(|piece| {
            piece.match_indices("basamento ").map(move |(at, prefix)| {
                piece
                    .get(at + prefix.len()..)
                    .unwrap_or_default()
                    .chars()
                    .take_while(|c| c.is_ascii_lowercase() || *c == '-')
                    .collect::<String>()
            })
        })
        .filter(|word| !word.is_empty())
        .collect()
}

/// The long options written in `text`, without the dashes. A `--` inside a word does not count.
fn long_flags_in(text: &str) -> BTreeSet<String> {
    text.match_indices("--")
        .filter(|(at, _)| {
            !text
                .get(..*at)
                .and_then(|before| before.chars().last())
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-')
        })
        .filter_map(|(at, _)| {
            let flag: String = text
                .get(at + 2..)?
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
                .collect();
            flag.starts_with(|c: char| c.is_ascii_lowercase())
                .then_some(flag)
        })
        .collect()
}

/// Every `section.key` that a configuration text names, commented or not. A `[table]` line sets
/// the section; a `key =` line, with or without a leading `#`, names a key of it.
fn setting_names(toml: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut section = String::new();
    for line in toml.lines() {
        let body = line.trim().trim_start_matches('#').trim();
        if let Some(rest) = body.strip_prefix('[') {
            if let Some((name, _)) = rest.split_once(']') {
                section = name.trim().to_owned();
            }
            continue;
        }
        let key: String = body
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let after = body.get(key.len()..).unwrap_or_default().trim_start();
        if !key.is_empty() && !section.is_empty() && after.starts_with('=') {
            names.insert(format!("{section}.{key}"));
        }
    }
    names
}

/// The settings the program has: the template `init` writes, and the resolved settings.
#[cfg(test)]
fn program_settings() -> BTreeSet<String> {
    let dir = TempDir::new().expect("temp dir");
    let init = run(dir.path(), &["init"]);
    assert!(init.status.success(), "init failed: {}", stderr(&init));
    let template = read(&dir.path().join("basamento.toml"));
    // `config` leaves a key out while it has its default; a value other than the default shows it.
    let set = "[parse]\npdf = \"lopdf\"\n";
    fs::write(dir.path().join("basamento.toml"), set).expect("write basamento.toml");
    let config = run(dir.path(), &["config"]);
    assert!(
        config.status.success(),
        "config failed: {}",
        stderr(&config)
    );
    let mut names = setting_names(&template);
    names.extend(setting_names(&stdout(&config)));
    names.extend(OPTIONAL_TABLES.map(str::to_owned));
    names
}

/// The `section.key` names that the text writes inside backticks, each word of each span. A
/// fenced block is one span, so its table is checked key by key, not only on its first line.
fn settings_named(text: &str) -> BTreeSet<String> {
    inside_backticks(text)
        .flat_map(|piece| {
            piece
                .split(|c: char| c.is_whitespace() || c == '=')
                .filter_map(|word| {
                    let word = word.trim_matches(|c| c == '"' || c == '[' || c == ']' || c == ',');
                    let (section, key) = word.split_once('.')?;
                    let plain =
                        !key.is_empty() && key.chars().all(|c| c.is_ascii_lowercase() || c == '_');
                    (SECTIONS.contains(&section) && plain).then(|| word.to_owned())
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn every_command_the_skill_names_is_a_subcommand() {
    let (subs, _) = all_help();
    assert!(
        subs.contains("query") && subs.contains("skill"),
        "found {subs:?}"
    );
    for (name, text) in skill_texts() {
        let named = commands_named(&text);
        assert!(
            named.is_subset(&subs),
            "{name} names commands the program lacks: {:?}",
            named.difference(&subs)
        );
    }
}

#[test]
fn every_option_the_skill_names_is_an_option_of_some_command() {
    let (_, help) = all_help();
    for (name, text) in skill_texts() {
        for flag in long_flags_in(&text) {
            assert!(
                help.contains(&format!("--{flag}")),
                "{name} names --{flag}, which no command takes"
            );
        }
    }
}

#[test]
fn every_setting_the_skill_names_is_a_key_of_the_program() {
    let program = program_settings();
    assert!(program.contains("chunk.strategy"), "found {program:?}");
    for (name, text) in skill_texts() {
        let named = settings_named(&text);
        let missing: Vec<&String> = named.difference(&program).collect();
        assert!(
            missing.is_empty(),
            "{name} names settings the program lacks: {missing:?}"
        );
    }
}

#[test]
fn skill_md_is_short_enough_to_read_in_one_go() {
    let (_, text) = skill_texts().swap_remove(0);
    let lines = text.lines().count();
    assert!(lines < 150, "SKILL.md has {lines} lines");
}

#[test]
fn skill_list_prints_the_three_reference_names() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(dir.path(), &["skill", "--list"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let names: Vec<String> = stdout(&output).lines().map(str::to_owned).collect();
    assert_eq!(names, REFERENCE_NAMES, "--list prints each name once");
}

#[test]
fn skill_references_prints_each_reference_file() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(dir.path(), &["skill", "--references"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    for (name, body) in skill_texts().into_iter().skip(1) {
        assert!(
            text.contains(&format!("=== references/{name} ===")),
            "the output names {name}: {text}"
        );
        let first = body.lines().next().unwrap_or_default();
        assert!(text.contains(first), "the output holds {name}: {first}");
    }
}

#[test]
fn skill_prints_the_version_line_after_the_frontmatter() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(dir.path(), &["skill"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.starts_with("---\nname: basamento\n"), "{text}");
    let version = format!("---\n\nBasamento {}\n", env!("CARGO_PKG_VERSION"));
    assert!(
        text.contains(&version),
        "the version follows the frontmatter: {text}"
    );
    assert!(
        !text.contains("=== references/"),
        "no references without the flag: {text}"
    );
}

#[test]
fn skill_list_and_references_conflict() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(dir.path(), &["skill", "--list", "--references"]);
    assert!(!output.status.success(), "the two flags conflict");
}
