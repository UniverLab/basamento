//! A reader that closes early is not a crash: the built binary ends quietly, with exit 0 and
//! no panic on standard error. Runs in temporary folders, never with the network.

use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use basamento_core::embed::fake::FakeEmbedder;
use basamento_core::embed::{DIMENSIONS, MODEL_ID};
use tempfile::TempDir;

/// A collection whose one note is indexed through the library with the fake embedder, so no
/// model is downloaded. The binary's `sync` would download the real onnx model, which tests
/// never do: the collection instead names a remote provider on this machine with the same
/// model and size, so the binary builds its embedder without the network and finds nothing
/// new to embed.
#[cfg(test)]
fn collection_with_note(note: &str) -> TempDir {
    let dir = TempDir::new().expect("temp dir");
    basamento_core::init(dir.path()).expect("init");
    fs::write(
        dir.path().join("basamento.toml"),
        format!(
            "[embed]\nprovider = \"openai\"\nmodel = \"{MODEL_ID}\"\nbase_url = \"http://localhost:11434\"\ndimensions = {DIMENSIONS}\n"
        ),
    )
    .expect("config written");
    fs::create_dir_all(dir.path().join("notes")).expect("notes folder");
    fs::write(dir.path().join("notes/a.md"), note).expect("note written");
    basamento_core::sync_with(dir.path(), &mut FakeEmbedder::new(), &mut |_| {}).expect("sync");
    dir
}

/// Standard output or standard error whose reader is already gone, as `| head -c 0` leaves it.
#[cfg(test)]
fn closed_pipe() -> Stdio {
    let (reader, writer) = std::io::pipe().expect("a pipe");
    drop(reader);
    Stdio::from(writer)
}

/// Runs the built binary in `dir` with the given standard output and standard error.
#[cfg(test)]
fn run_with(dir: &Path, args: &[&str], stdout: Stdio, stderr: Stdio) -> Output {
    Command::new(env!("CARGO_BIN_EXE_basamento"))
        .args(args)
        .current_dir(dir)
        .env("BASAMENTO_HOME", dir.join(".home"))
        .stdout(stdout)
        .stderr(stderr)
        .output()
        .expect("basamento runs")
}

/// The run ended with exit 0 and standard error holds no panic.
#[cfg(test)]
fn assert_quiet_success(output: &Output) {
    assert_eq!(output.status.code(), Some(0), "exit code");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("panicked"),
        "a panic on standard error: {stderr}"
    );
}

#[test]
fn a_closed_stdout_ends_query_json_with_exit_zero() {
    let dir = collection_with_note("noise is a word of this note.\n");
    let output = run_with(
        dir.path(),
        &["query", "noise", "--json", "--mode", "words"],
        closed_pipe(),
        Stdio::piped(),
    );
    assert_quiet_success(&output);
}

#[test]
fn a_closed_stdout_ends_config_with_exit_zero() {
    let dir = collection_with_note("noise is a word of this note.\n");
    let output = run_with(dir.path(), &["config"], closed_pipe(), Stdio::piped());
    assert_quiet_success(&output);
}

#[test]
fn a_closed_stdout_ends_help_with_exit_zero() {
    let dir = TempDir::new().expect("temp dir");
    let output = run_with(dir.path(), &["--help"], closed_pipe(), Stdio::piped());
    assert_quiet_success(&output);
}

#[test]
fn a_closed_stderr_never_ends_sync() {
    let dir = collection_with_note("noise is a word of this note.\n");
    let output = run_with(dir.path(), &["sync"], Stdio::piped(), closed_pipe());
    assert_eq!(output.status.code(), Some(0), "exit code");
    assert!(
        dir.path().join(".basamento").join("index.db").is_file(),
        "the index is built"
    );
}
