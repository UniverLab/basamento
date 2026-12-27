//! The startup banner never reaches piped output: the tests run the binary with stdout
//! piped, so no banner may appear in what it prints.
#![cfg_attr(
    test,
    allow(
        clippy::string_slice,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap
    )
)]

use std::path::Path;
use std::process::{Command, Output};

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
fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("output is UTF-8")
}

/// Both fonts are built from these characters, so their presence means a banner.
#[cfg(test)]
fn has_banner(s: &str) -> bool {
    s.contains('█') || s.contains('░')
}

#[test]
fn init_piped_prints_no_banner() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(dir.path(), &["init"]);
    assert!(output.status.success());
    let stdout = text(&output.stdout);
    assert!(!has_banner(&stdout), "banner in piped init: {stdout}");
    assert!(stdout.starts_with("Created basamento.toml"), "{stdout}");
}

#[test]
fn no_arguments_piped_prints_only_the_help() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(dir.path(), &[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty(), "stdout: {}", text(&output.stdout));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("Usage"), "{stderr}");
    assert!(!has_banner(&stderr), "banner in piped help: {stderr}");
}

#[test]
fn status_json_piped_prints_no_banner() {
    let dir = TempDir::new().expect("temp dir");
    let output = run(dir.path(), &["status", "--json"]);
    let stdout = text(&output.stdout);
    assert!(!has_banner(&stdout), "banner in --json output: {stdout}");
}
