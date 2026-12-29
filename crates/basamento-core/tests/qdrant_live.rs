//! The `Store` contract against a live Qdrant server. Built only with `--features live-stores`;
//! CI runs it with a service container. The address comes from BASAMENTO_TEST_QDRANT_URL (plain
//! `http` is accepted for this machine). Each test uses a Qdrant collection of its own, deleted
//! when the test ends, pass or fail.
#![cfg(feature = "live-stores")]

#[cfg(test)]
#[path = "contract/store.rs"]
mod suite;

use std::error::Error as StdError;
use std::time::{SystemTime, UNIX_EPOCH};

use basamento_core::contract::Store;
use basamento_core::embed::fake::FakeEmbedder;
use basamento_core::embed::fetch::JsonClient;
use basamento_core::embed::DIMENSIONS;
use basamento_core::init::init;
use basamento_core::qdrant::{QdrantStore, Verb};
use basamento_core::status::{status_in, Verdict};
use basamento_core::sync_with;
use std::time::Duration;
use tempfile::TempDir;

type TestResult = Result<(), Box<dyn StdError>>;

const URL_VAR: &str = "BASAMENTO_TEST_QDRANT_URL";

fn url() -> Result<String, Box<dyn StdError>> {
    std::env::var(URL_VAR).map_err(|_| {
        format!("{URL_VAR} must name a Qdrant server, for example http://localhost:6333").into()
    })
}

/// Whether a server is named. Without one the tests say so and pass: CI names the server, while
/// a machine without Qdrant runs the rest of the suite.
fn server_named() -> bool {
    let named = std::env::var(URL_VAR).is_ok();
    if !named {
        eprintln!("skipped: {URL_VAR} is not set, so no live Qdrant is tested here");
    }
    named
}

/// A Qdrant collection of its own for one test. Deleted when the test ends.
struct Collection {
    name: String,
    base: String,
}

impl Collection {
    fn new(tag: &str) -> Result<Self, Box<dyn StdError>> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        Ok(Self {
            name: format!("live_{tag}_{nanos}"),
            base: url()?,
        })
    }
}

impl Drop for Collection {
    fn drop(&mut self) {
        if let Ok(client) = JsonClient::new(Duration::from_secs(30)) {
            let address = format!(
                "{}/collections/{}",
                self.base.trim_end_matches('/'),
                self.name
            );
            let _ = client.request(Verb::Delete, &address, None, None);
        }
    }
}

/// A store over the live server, prepared for the suite's vector size.
fn store(collection: &Collection, scope: &str) -> Result<QdrantStore, Box<dyn StdError>> {
    let client = JsonClient::new(Duration::from_secs(60))?;
    let mut store = QdrantStore::new(
        Box::new(client),
        &collection.base,
        &collection.name,
        None,
        scope,
    );
    store.prepare(DIMENSIONS)?;
    Ok(store)
}

#[test]
fn the_qdrant_store_meets_the_store_contract_on_a_live_server() -> TestResult {
    if !server_named() {
        return Ok(());
    }
    let collection = Collection::new("contract")?;
    let mut store = store(&collection, "notes")?;
    suite::check_store(&mut store);
    suite::check_filters(&mut store);
    Ok(())
}

#[test]
fn words_search_prefers_both_query_words_over_repetition() -> TestResult {
    if !server_named() {
        return Ok(());
    }
    let collection = Collection::new("bm25")?;
    let mut store = store(&collection, "notes")?;
    let mut long = String::from("alfa");
    for _ in 0..200 {
        long.push_str(" alfa");
    }
    suite::fill(&mut store, "short.md", "alfa beta", 0);
    suite::fill(&mut store, "long.md", &long, 1);
    let found = store.search_words("alfa beta", &basamento_core::filter::Filter::default(), 10)?;
    let files: Vec<String> = store
        .passages(&found)?
        .iter()
        .map(|one| one.entry.file.clone())
        .collect();
    assert_eq!(files, vec!["short.md".to_owned(), "long.md".to_owned()]);
    Ok(())
}

#[test]
fn a_sync_names_qdrant_and_status_shows_when_it_ran() -> TestResult {
    if !server_named() {
        return Ok(());
    }
    let collection = Collection::new("wording")?;
    let dir = TempDir::new()?;
    init(dir.path())?;
    std::fs::create_dir_all(dir.path().join("notes"))?;
    std::fs::write(
        dir.path().join("notes/scale.md"),
        "# Scale\n\nCheck the balance every week.\n",
    )?;
    std::fs::write(
        dir.path().join("basamento.toml"),
        format!(
            "[store]\ntype = \"qdrant\"\nurl = \"{}\"\ncollection = \"{}\"\n",
            url()?,
            collection.name
        ),
    )?;
    let mut embedder = FakeEmbedder::new();
    let synced = sync_with(dir.path(), &mut embedder, &mut |_| {})?;
    assert!(synced.passages > 0, "one note synced: {synced:?}");

    let store = basamento_core::pipeline::open_collection_store(dir.path(), None)?;
    let base = url()?;
    let base = base.trim_end_matches('/');
    assert_eq!(
        store.location(),
        format!("Qdrant {base} collection {}", collection.name)
    );
    let line = basamento_core::summary::sync_summary(&synced, &store.location());
    assert!(line.contains(&collection.name), "{line}");
    assert!(!line.contains(".basamento/index.db"), "{line}");

    let home = TempDir::new()?;
    let status = status_in(dir.path(), None, home.path());
    assert!(
        matches!(status.verdict(), Verdict::Ready),
        "a synced Qdrant collection is ready"
    );
    assert!(status.index_bytes.is_none(), "no local index file");
    assert!(status.last_sync.is_some(), "the sync recorded its time");
    assert!(status.passages > 0, "the collection holds passages");
    let text = status.render();
    assert!(!text.contains("size: index"), "{text}");
    assert!(text.contains("size: shared models"), "{text}");
    assert!(!text.contains("never"), "{text}");
    assert!(text.contains("last sync: "), "{text}");
    let document: serde_json::Value = serde_json::from_str(&status.to_json())?;
    assert_eq!(document["index_bytes"], serde_json::Value::Null);
    assert!(document["last_sync"].is_u64(), "{}", status.to_json());
    Ok(())
}

#[test]
fn a_live_collection_of_other_vectors_is_refused() -> TestResult {
    if !server_named() {
        return Ok(());
    }
    let collection = Collection::new("size")?;
    let _first = store(&collection, "notes")?;
    let mut other = QdrantStore::new(
        Box::new(JsonClient::new(Duration::from_secs(60))?),
        &collection.base,
        &collection.name,
        None,
        "notes",
    );
    let err = other
        .prepare(DIMENSIONS + 1)
        .expect_err("another size is refused");
    assert!(err.to_string().contains("left unchanged"), "{err}");
    Ok(())
}
