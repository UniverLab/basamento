//! `status` in temporary folders: each state, the fix it names, and that it changes nothing.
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
use std::path::{Path, PathBuf};

use basamento_core::embed::fake::FakeEmbedder;
use basamento_core::index::{index_path, SCHEMA_VERSION};
use basamento_core::status::{status, status_in, Report, Verdict};
use basamento_core::{init, sync_with};
use tempfile::TempDir;

/// A collection with a `notes` folder and one Markdown file, synced once.
#[cfg(test)]
fn synced_collection() -> TempDir {
    synced_by(&mut FakeEmbedder::new())
}

/// Like [`synced_collection`], but synced by `embedder`, so the index records its model.
#[cfg(test)]
fn synced_by(embedder: &mut FakeEmbedder) -> TempDir {
    let dir = TempDir::new().expect("temp dir");
    init(dir.path()).expect("init");
    fs::create_dir_all(dir.path().join("notes")).expect("notes folder");
    fs::write(
        dir.path().join("notes/scale.md"),
        "# Scale\n\nCheck the balance every week.\n",
    )
    .expect("note written");
    sync_with(dir.path(), embedder, &mut |_| {}).expect("sync");
    dir
}

#[cfg(test)]
fn report_of(dir: &TempDir, home: &TempDir) -> Report {
    status(dir.path(), home.path())
}

/// Every file under `root` with its size, sorted: the listing of a folder.
#[cfg(test)]
fn listing(root: &Path) -> Vec<(PathBuf, u64)> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        if !dir.exists() {
            continue;
        }
        for entry in fs::read_dir(&dir).expect("folder reads") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let size = fs::metadata(&path).expect("metadata").len();
                found.push((path, size));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn a_synced_collection_is_ready_and_exits_zero() {
    let dir = synced_collection();
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    assert_eq!(report.verdict(), Verdict::Ready);
    assert_eq!(report.exit_code(), 0);
    assert_eq!(report.files, 1);
    assert_eq!(report.pending, 0);
    assert!(report.problems.is_empty());
    assert!(report.render().starts_with("ready: 1 file, "));
    assert!(!report.downloaded, "no model was downloaded");
}

#[test]
fn an_edited_file_makes_the_collection_out_of_date_with_the_sync_fix() {
    let dir = synced_collection();
    fs::write(
        dir.path().join("notes/scale.md"),
        "# Scale\n\nCheck the balance every single day from now on.\n",
    )
    .expect("note edited");
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    assert_eq!(report.verdict(), Verdict::OutOfDate);
    assert_eq!(report.exit_code(), 0);
    assert_eq!(report.pending, 1);
    let problem = &report.problems[0];
    assert_eq!(problem.fix, "basamento sync");
    assert!(report.render().contains("- 1 file changed"));
    assert!(report.render().contains("  fix: basamento sync"));
}

#[test]
fn a_different_passage_size_makes_the_collection_out_of_date() {
    let dir = synced_collection();
    fs::write(
        dir.path().join("basamento.toml"),
        "[chunk]\nmax_passage_chars = 800\noverlap_chars = 100\n",
    )
    .expect("config rewritten");
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    assert_eq!(report.verdict(), Verdict::OutOfDate);
    assert!(report.problems[0]
        .message
        .contains("max_passage_chars=800;overlap_chars=100"));
    assert_eq!(report.problems[0].fix, "basamento sync");
}

#[test]
fn a_damaged_index_is_broken_and_exits_one() {
    let dir = synced_collection();
    fs::write(index_path(dir.path()), b"this is not a database at all").expect("damaged");
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    assert_eq!(report.verdict(), Verdict::Broken);
    assert_eq!(report.exit_code(), 1);
    assert!(report.problems[0].fix.contains("rm .basamento/index.db"));
}

#[test]
fn a_config_that_does_not_parse_is_broken() {
    let dir = synced_collection();
    fs::write(
        dir.path().join("basamento.toml"),
        "[chunk]\nmax_passage_chars = \n",
    )
    .expect("config broken");
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    assert_eq!(report.verdict(), Verdict::Broken);
    assert_eq!(report.exit_code(), 1);
    assert!(report.problems[0].fix.contains("basamento.toml"));
}

#[test]
fn a_folder_without_an_index_is_out_of_date_and_exits_zero() {
    let dir = TempDir::new().expect("temp dir");
    init(dir.path()).expect("init");
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    assert_eq!(report.verdict(), Verdict::OutOfDate);
    assert_eq!(report.exit_code(), 0);
    assert_eq!(
        report.problems.len(),
        1,
        "the other checks stop at a missing index"
    );
    assert_eq!(report.problems[0].fix, "basamento sync");
}

#[test]
fn status_leaves_the_index_bytes_and_the_folders_unchanged() {
    let dir = synced_collection();
    fs::write(dir.path().join("notes/new.md"), "A new note.\n").expect("new note");
    let home = TempDir::new().expect("home");
    let index_before = fs::read(index_path(dir.path())).expect("index read");
    let notes_before = listing(&dir.path().join("notes"));
    let basamento_before = listing(&dir.path().join(".basamento"));
    let home_before = listing(home.path());

    let report = report_of(&dir, &home);

    assert_eq!(report.pending, 1);
    assert_eq!(
        fs::read(index_path(dir.path())).expect("index read"),
        index_before
    );
    assert_eq!(listing(&dir.path().join("notes")), notes_before);
    assert_eq!(listing(&dir.path().join(".basamento")), basamento_before);
    assert_eq!(
        listing(home.path()),
        home_before,
        "nothing is downloaded or created"
    );
}

#[test]
fn a_block_that_cannot_be_read_is_counted_and_the_collection_stays_ready() {
    let dir = synced_collection();
    fs::write(
        dir.path().join("notes/bad.md"),
        "---\nstatus: [open\n---\n\nText\n",
    )
    .expect("note written");
    sync_with(dir.path(), &mut FakeEmbedder::new(), &mut |_| {}).expect("sync");
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    assert_eq!(report.verdict(), Verdict::Ready);
    assert_eq!(report.unreadable, 1);
    assert!(report
        .render()
        .contains("1 with an unreadable YAML block: indexed without fields"));
}

#[test]
fn an_empty_file_is_a_warning_and_the_collection_stays_ready() {
    let dir = synced_collection();
    fs::write(dir.path().join("notes/blank.md"), "   \n").expect("blank note");
    sync_with(dir.path(), &mut FakeEmbedder::new(), &mut |_| {}).expect("sync");
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    assert_eq!(report.verdict(), Verdict::Ready);
    assert_eq!(
        report.skipped,
        vec![("notes/blank.md".to_owned(), "empty".to_owned())]
    );
    let text = report.render();
    assert!(text.starts_with("ready: 1 file was skipped"), "{text}");
    assert!(text.contains("  notes/blank.md: empty"), "{text}");
}

#[test]
fn an_index_made_with_another_model_is_out_of_date() {
    let dir = synced_by(&mut FakeEmbedder::with_model("other/model"));
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    assert_eq!(report.verdict(), Verdict::OutOfDate);
    assert_eq!(report.exit_code(), 0);
    assert_eq!(report.problems[0].fix, "basamento sync");
    assert!(
        report.problems[0].message.contains("other/model"),
        "{}",
        report.problems[0].message
    );
}

#[test]
fn a_model_this_version_does_not_support_is_broken() {
    let dir = synced_collection();
    fs::write(
        dir.path().join("basamento.toml"),
        "[embed]\nmodel = \"other/model\"\n",
    )
    .expect("config rewritten");
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    assert_eq!(report.verdict(), Verdict::Broken);
    assert_eq!(report.exit_code(), 1);
    assert!(report.problems[0].message.contains("other/model"));
}

/// Sets the layout version the index records, to show a layout other than this build's.
#[cfg(test)]
fn set_layout_version(root: &Path, version: &str) {
    rusqlite::Connection::open(index_path(root))
        .expect("index opens")
        .execute(
            "UPDATE meta SET value = ?1 WHERE key = 'schema_version'",
            rusqlite::params![version],
        )
        .expect("version set");
}

#[test]
fn an_older_layout_is_out_of_date_with_the_sync_fix() {
    let dir = synced_collection();
    set_layout_version(dir.path(), "2");
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    assert_eq!(report.verdict(), Verdict::OutOfDate);
    assert_eq!(report.exit_code(), 0);
    assert_eq!(report.problems[0].fix, "basamento sync");
    assert!(report.problems[0].message.contains("older version"));
}

#[test]
fn a_damaged_env_index_names_the_env_file_in_its_fix() {
    let dir = synced_collection();
    fs::write(dir.path().join("basamento.toml"), "[env.prod]\n").expect("env added");
    let state = basamento_core::init::state_dir(dir.path(), Some("prod"));
    fs::create_dir_all(&state).expect("env state");
    fs::write(state.join("index.db"), b"this is not a database at all").expect("damaged");
    let home = TempDir::new().expect("home");
    let report = status_in(dir.path(), Some("prod"), home.path());
    assert_eq!(report.verdict(), Verdict::Broken);
    assert_eq!(report.exit_code(), 1);
    let fix = &report.problems[0].fix;
    assert!(fix.contains("rm .basamento/env/prod/index.db"), "{fix}");
    assert!(fix.contains("--env prod"), "{fix}");
}

#[test]
fn the_questions_file_stays_out_of_status_text_and_json() {
    let dir = synced_collection();
    fs::create_dir_all(dir.path().join("eval")).expect("eval folder");
    fs::write(
        dir.path().join("eval/qa.jsonl"),
        "{\"query\": \"how often do I check the gizmo\", \"expected_sources\": []}\n",
    )
    .expect("questions");
    sync_with(dir.path(), &mut FakeEmbedder::new(), &mut |_| {}).expect("sync");
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    assert_eq!(report.verdict(), Verdict::Ready);
    assert_eq!(report.pending, 0);
    assert!(report.skipped.is_empty(), "skipped: {:?}", report.skipped);
    assert!(!report.render().contains("qa.jsonl"), "{}", report.render());
    assert!(
        !report.to_json().contains("qa.jsonl"),
        "{}",
        report.to_json()
    );
}

#[test]
fn a_newer_layout_is_broken_with_the_update_fix_and_changes_nothing() {
    let dir = synced_collection();
    set_layout_version(dir.path(), &(SCHEMA_VERSION + 1).to_string());
    let before = fs::read(index_path(dir.path())).expect("index bytes");
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    assert_eq!(report.verdict(), Verdict::Broken);
    assert_eq!(report.exit_code(), 1);
    assert_eq!(report.problems[0].fix, "update basamento");
    assert!(report.problems[0].message.contains("newer version"));
    assert_eq!(
        fs::read(index_path(dir.path())).expect("index bytes"),
        before
    );
}

#[test]
fn status_names_the_model_its_reason_and_the_second_pass() {
    let dir = synced_collection();
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    let text = report.render();
    assert!(
        text.contains("I embed with intfloat/multilingual-e5-small (default)"),
        "{text}"
    );
    assert!(text.contains("this machine"), "{text}");
    assert!(text.contains("not downloaded yet"), "{text}");
    assert!(text.contains("My second pass is off (default)"), "{text}");
    assert!(text.contains("[embed]"), "{text}");
    assert!(text.contains("[retrieve] rerank"), "{text}");
}

#[test]
fn status_json_keeps_the_model_key_and_adds_the_model_facts() {
    let dir = synced_collection();
    let home = TempDir::new().expect("home");
    let report = report_of(&dir, &home);
    let document: serde_json::Value = serde_json::from_str(&report.to_json()).expect("json parses");
    assert_eq!(document["model"]["name"], "intfloat/multilingual-e5-small");
    assert_eq!(document["model"]["downloaded"], false);
    assert_eq!(
        document["model_info"]["embed"]["name"],
        "intfloat/multilingual-e5-small"
    );
    assert_eq!(document["model_info"]["embed"]["reason"], "default");
    assert_eq!(document["model_info"]["embed"]["where"], "this machine");
    assert!(
        document["model_info"]["embed"]["bytes"]
            .as_u64()
            .is_some_and(|bytes| bytes > 0),
        "{document}"
    );
    assert_eq!(document["model_info"]["rerank"]["off"], true);
    assert_eq!(document["model_info"]["rerank"]["reason"], "default");
}
