//! The `Store` contract suite.

use basamento_core::chunk::Passage;
use basamento_core::contract::{Counts, Store};
use basamento_core::embed::DIMENSIONS;
use basamento_core::filter::{self, Filter, Value};
use basamento_core::frontmatter::Field;
use basamento_core::index::{sha256_hex, Commit, Entry, FileRecord, Index};
use basamento_core::migrate::Layout;
use tempfile::TempDir;

/// Model name the suite stores its vectors under.
pub const MODEL: &str = "contract-model";

/// A vector of the model's length with a 1 on `axis` and 0 elsewhere.
pub fn unit(axis: usize) -> Vec<f32> {
    let mut vector = vec![0.0; DIMENSIONS];
    vector[axis] = 1.0;
    vector
}

/// Stores one file with one passage `text`, whose vector points along `axis`.
pub fn fill(store: &mut dyn Store, file: &str, text: &str, axis: usize) {
    fill_with(store, file, text, axis, Vec::new());
}

/// Like [`fill`], with the fields of the file's YAML block.
pub fn fill_with(store: &mut dyn Store, file: &str, text: &str, axis: usize, fields: Vec<Field>) {
    let hash = sha256_hex(text.as_bytes());
    store
        .store_vectors(MODEL, &[(hash.as_str(), unit(axis).as_slice())])
        .unwrap();
    let entry = Entry {
        file: file.to_owned(),
        passage: Passage {
            heading_path: String::new(),
            start_line: 1,
            end_line: 1,
            page_start: None,
            page_end: None,
            sections: Vec::new(),
            text: text.to_owned(),
        },
        context: String::new(),
    };
    let record = FileRecord {
        path: file.to_owned(),
        size: i64::try_from(text.len()).unwrap(),
        mtime_ns: 1,
        sha256: sha256_hex(file.as_bytes()),
        skipped: None,
        fields_ok: true,
    };
    store
        .apply(&Commit {
            parents: Vec::new(),
            drop_files: vec![file.to_owned()],
            passages: vec![(entry, hash)],
            files: vec![record],
            fields: vec![(file.to_owned(), fields)],
            model: MODEL.to_owned(),
            chunking: "contract".to_owned(),
        })
        .unwrap();
}

fn field(name: &str, values: Vec<Value>) -> Field {
    Field {
        name: name.to_owned(),
        list: values.len() > 1,
        values,
    }
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

/// Every operator of `--where`, on both searches: the words search and the meaning search give
/// the same files, and a field that no document has gives none.
pub fn check_filters(store: &mut dyn Store) {
    fill_with(
        store,
        "f1.md",
        "omega one",
        2,
        vec![
            field("status", vec![text("open")]),
            field("count", vec![Value::Num(3.0)]),
            field("tags", vec![text("rust"), text("notes")]),
            field("done", vec![Value::Bool(true)]),
        ],
    );
    fill_with(
        store,
        "f2.md",
        "omega two",
        3,
        vec![
            field("status", vec![text("closed")]),
            field("count", vec![Value::Num(10.0)]),
            field("done", vec![Value::Bool(false)]),
        ],
    );
    fill(store, "f3.md", "omega three", 4);
    let cases: [(&str, &[&str]); 13] = [
        ("path = \"f1.md\"", &["f1.md"]),
        ("path ~ \"f*.md\"", &["f1.md", "f2.md", "f3.md"]),
        (
            "ext = md and path ~ \"f*.md\"",
            &["f1.md", "f2.md", "f3.md"],
        ),
        ("status = \"open\"", &["f1.md"]),
        ("status != \"open\"", &["f2.md"]),
        ("count >= 5", &["f2.md"]),
        ("count <= 3", &["f1.md"]),
        ("count != 3", &["f2.md"]),
        ("done = true", &["f1.md"]),
        ("tags has \"rust\"", &["f1.md"]),
        ("tags = \"rust\"", &[]),
        ("meta.missing = \"x\"", &[]),
        ("status = \"open\" and count <= 3", &["f1.md"]),
    ];
    for (where_text, expected) in cases {
        let filter: Filter = filter::parse(where_text).expect("the condition parses");
        let words = store.search_words("omega", &filter, 10).unwrap();
        let meaning = store.search_vector(&unit(0), &filter, 10).unwrap();
        for ids in [words, meaning] {
            let mut files: Vec<String> = store
                .passages(&ids)
                .unwrap()
                .into_iter()
                .map(|found| found.entry.file)
                .collect();
            files.sort();
            assert_eq!(files, expected, "{where_text}");
        }
    }
    assert!(store.field_exists("status").unwrap());
    assert!(!store.field_exists("missing").unwrap());
}

/// Runs the `Store` contract against `store`, which must start empty.
pub fn check_store(store: &mut dyn Store) {
    assert_eq!(store.counts().unwrap(), Counts::default());
    assert!(store.files().unwrap().is_empty());
    assert_eq!(store.meta_get("missing").unwrap(), None);
    assert!(store
        .search_words("alpha", &Filter::default(), 10)
        .unwrap()
        .is_empty());
    assert!(store
        .search_words("   ", &Filter::default(), 10)
        .unwrap()
        .is_empty());

    fill(store, "a.md", "alpha beta", 0);
    fill(store, "b.md", "gamma delta", 1);
    assert_eq!(
        store.counts().unwrap(),
        Counts {
            files: 2,
            passages: 2
        }
    );
    let paths: Vec<String> = store
        .files()
        .unwrap()
        .into_iter()
        .map(|record| record.path)
        .collect();
    assert_eq!(paths, ["a.md", "b.md"]);

    let words = store.search_words("alpha", &Filter::default(), 10).unwrap();
    assert_eq!(words.len(), 1, "one passage has the word alpha");
    assert_eq!(store.passages(&words).unwrap()[0].entry.file, "a.md");

    check_any_word(store);

    let nearest = store
        .search_vector(&unit(1), &Filter::default(), 1)
        .unwrap();
    assert_eq!(nearest.len(), 1);
    assert_eq!(store.passages(&nearest).unwrap()[0].entry.file, "b.md");

    let hashes = store.cached_hashes(MODEL).unwrap();
    assert!(hashes.contains(&sha256_hex(b"alpha beta")));
    assert!(store.cached_hashes("another-model").unwrap().is_empty());

    store.meta_set("probe", "one").unwrap();
    store.meta_set("probe", "two").unwrap();
    assert_eq!(store.meta_get("probe").unwrap().as_deref(), Some("two"));

    // Dropping a file removes its passages: the words are no longer found.
    store
        .apply(&Commit {
            parents: Vec::new(),
            drop_files: vec!["a.md".to_owned()],
            passages: Vec::new(),
            files: Vec::new(),
            fields: Vec::new(),
            model: MODEL.to_owned(),
            chunking: "contract".to_owned(),
        })
        .unwrap();
    assert!(store
        .search_words("alpha", &Filter::default(), 10)
        .unwrap()
        .is_empty());
    assert_eq!(store.counts().unwrap().passages, 1);

    // A fresh store has the layout this build writes.
    assert!(matches!(store.layout().unwrap(), Layout::Current));

    // A read file with no passages is listed as empty; a skipped file is not, because it was
    // never read.
    store
        .apply(&Commit {
            parents: Vec::new(),
            drop_files: Vec::new(),
            passages: Vec::new(),
            files: vec![
                file_record("empty.md", None),
                file_record("skip.pdf", Some("scanned: no text layer")),
            ],
            fields: Vec::new(),
            model: MODEL.to_owned(),
            chunking: "contract".to_owned(),
        })
        .unwrap();
    assert_eq!(store.empty_files().unwrap(), ["empty.md"]);
    assert_eq!(store.counts().unwrap().files, 3);

    check_sentence_words(store);
    check_filters(store);
    check_sections(store);
    check_complete_ranking(store);
}

/// The complete ranking behind `query --by-document`: every passage id, smallest first,
/// each with its vector, on every store.
fn check_complete_ranking(store: &mut dyn Store) {
    fill(store, "g1.md", "grouped one", 0);
    fill(store, "g2.md", "grouped two", 1);
    let ids = store.all_ids(&Filter::default()).unwrap();
    assert!(
        ids.windows(2).all(|pair| pair[0] < pair[1]),
        "complete ids come smallest first"
    );
    let files: Vec<String> = store
        .passages(&ids)
        .unwrap()
        .into_iter()
        .map(|found| found.entry.file)
        .collect();
    assert!(files.contains(&"g1.md".to_owned()), "g1 is listed");
    assert!(files.contains(&"g2.md".to_owned()), "g2 is listed");
    let vectors = store.vectors_of(&ids).unwrap();
    assert_eq!(vectors.len(), ids.len(), "every passage has its vector");
    assert_eq!(
        vectors.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        ids,
        "vectors keep the order given"
    );
    for (id, vector) in &vectors {
        let file = store.passages(&[*id]).unwrap().remove(0).entry.file;
        let expected = if file == "g1.md" {
            unit(0)
        } else if file == "g2.md" {
            unit(1)
        } else {
            continue;
        };
        assert_eq!(*vector, expected, "{file} keeps its vector");
    }
    let only = store
        .all_ids(&filter::parse("path = \"g1.md\"").expect("condition"))
        .unwrap();
    let files: Vec<String> = store
        .passages(&only)
        .unwrap()
        .into_iter()
        .map(|found| found.entry.file)
        .collect();
    assert_eq!(
        files,
        ["g1.md"],
        "the filter applies to the complete ranking"
    );
}

/// The sections a passage records come back with it, from every store, and a passage stored
/// without any reads back with none.
fn check_sections(store: &mut dyn Store) {
    let hash = sha256_hex(b"sectionword gearbox");
    let mut entry = Entry {
        file: "sections.md".to_owned(),
        passage: Passage {
            heading_path: "Lab > Setup".to_owned(),
            start_line: 1,
            end_line: 3,
            page_start: None,
            page_end: None,
            sections: vec!["Lab > Setup".to_owned(), "Lab > Cleaning".to_owned()],
            text: "sectionword gearbox".to_owned(),
        },
        context: String::new(),
    };
    store
        .store_vectors(MODEL, &[(hash.as_str(), unit(7).as_slice())])
        .unwrap();
    let record = FileRecord {
        path: entry.file.clone(),
        size: 19,
        mtime_ns: 1,
        sha256: sha256_hex(b"sections.md"),
        skipped: None,
        fields_ok: true,
    };
    let commit = |passages: Vec<(Entry, String)>| Commit {
        parents: Vec::new(),
        drop_files: vec!["sections.md".to_owned()],
        passages,
        files: vec![record.clone()],
        fields: vec![("sections.md".to_owned(), Vec::new())],
        model: MODEL.to_owned(),
        chunking: "contract".to_owned(),
    };
    store
        .apply(&commit(vec![(entry.clone(), hash.clone())]))
        .unwrap();
    let ids = store
        .search_words("sectionword", &Filter::default(), 5)
        .unwrap();
    let found = store.passages(&ids).unwrap();
    assert_eq!(
        found[0].entry.passage.sections,
        ["Lab > Setup", "Lab > Cleaning"]
    );
    entry.passage.sections.clear();
    store.apply(&commit(vec![(entry, hash)])).unwrap();
    let ids = store
        .search_words("sectionword", &Filter::default(), 5)
        .unwrap();
    let found = store.passages(&ids).unwrap();
    assert!(found[0].entry.passage.sections.is_empty());
}

/// Words mode finds a passage holding one of the words; it never needs every word.
fn check_any_word(store: &mut dyn Store) {
    // A passage holding one of the words is found; `zeta` is in no passage.
    let any = store
        .search_words("alpha zeta", &Filter::default(), 10)
        .unwrap();
    assert_eq!(any.len(), 1, "a.md holds alpha, one of the two words");
    assert_eq!(store.passages(&any).unwrap()[0].entry.file, "a.md");
    // Text that looks like query syntax is searched as words.
    let syntax = "alpha\" AND NEAR(*) -gamma (";
    assert!(store.search_words(syntax, &Filter::default(), 10).is_ok());
}

/// A sentence-like question that no passage holds in full ranks the passage sharing most of its
/// words first.
fn check_sentence_words(store: &mut dyn Store) {
    // A sentence-like question that no passage holds in full: each passage holds some of its
    // words, and the one holding three of them comes first.
    fill(
        store,
        "x1.md",
        "gearbox oil level checked weekly and logged in the book",
        2,
    );
    fill(
        store,
        "x2.md",
        "torque wrench kept in the cabinet near the workshop door",
        3,
    );
    fill(
        store,
        "x3.md",
        "test bench repaired in spring and moved to the back room",
        4,
    );
    let sentence = store
        .search_words(
            "gearbox oil level before torque test",
            &Filter::default(),
            10,
        )
        .unwrap();
    assert_eq!(sentence.len(), 3, "each passage holds some of the words");
    assert_eq!(store.passages(&sentence).unwrap()[0].entry.file, "x1.md");
}

/// A file record for `path` with no content; `skipped` gives the reason it was skipped.
fn file_record(path: &str, skipped: Option<&str>) -> FileRecord {
    FileRecord {
        path: path.to_owned(),
        size: 0,
        mtime_ns: 1,
        sha256: sha256_hex(path.as_bytes()),
        skipped: skipped.map(str::to_owned),
        fields_ok: true,
    }
}

#[test]
fn the_sqlite_index_meets_the_store_contract() {
    let dir = TempDir::new().unwrap();
    let mut index = Index::open(dir.path()).unwrap();
    check_store(&mut index);
}
