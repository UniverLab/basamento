//! Identifiers and sparse vectors. Point ids are 63-bit hashes (Qdrant takes unsigned 64-bit
//! ids); words become 32-bit term ids with their BM25 weights. Tokens are folded the way the SQLite
//! word index folds them: lower case, accents removed.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A point id: the first 63 bits of the SHA-256 of `parts`, each part length-prefixed.
#[must_use]
pub fn id_of(parts: &[&str]) -> i64 {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.len().to_le_bytes());
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    let bytes: [u8; 8] = digest
        .as_slice()
        .get(..8)
        .and_then(|head| <[u8; 8]>::try_from(head).ok())
        .unwrap_or([0; 8]);
    i64::try_from(u64::from_be_bytes(bytes) >> 1).unwrap_or(0)
}

/// A new random id for one write: hex, 32 characters.
#[must_use]
pub fn new_generation() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let digest = Sha256::digest(format!("{nanos}:{}:{count}", std::process::id()).as_bytes());
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// A letter with its accent removed, for the common Latin letters; others are kept.
fn strip_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        other => other,
    }
}

/// The folded words of `text`: runs of letters and digits, lower case, without accents.
#[must_use]
pub fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| {
            word.chars()
                .flat_map(char::to_lowercase)
                .map(strip_accent)
                .collect()
        })
        .collect()
}

/// The 32-bit term id of a folded word: the first four bytes of its SHA-256.
#[must_use]
pub fn term_id(token: &str) -> u32 {
    let digest = Sha256::digest(token.as_bytes());
    digest
        .as_slice()
        .get(..4)
        .and_then(|head| <[u8; 4]>::try_from(head).ok())
        .map_or(0, u32::from_be_bytes)
}

/// Saturation of the term frequency in [`sparse_of`]: a repeated word weighs less each time.
pub const BM25_K1: f32 = 1.2;

/// How much a longer text lowers a term's weight in [`sparse_of`].
pub const BM25_B: f32 = 0.75;

/// The fixed average text length, in tokens, that [`sparse_of`] normalises against.
pub const BM25_AVG_LEN: f32 = 256.0;

/// The BM25 weight of a term seen `tf` times in a text of `len` tokens.
fn bm25(tf: u32, len: usize) -> f32 {
    let tf = tf as f32;
    let len = len as f32;
    tf * (BM25_K1 + 1.0) / (tf + BM25_K1 * (1.0 - BM25_B + BM25_B * len / BM25_AVG_LEN))
}

/// The sparse vector of `text`: term ids in increasing order, each with its BM25 weight, so
/// that words search ranks close to the SQLite one. The server applies its own idf on top.
#[must_use]
pub fn sparse_of(text: &str) -> (Vec<u32>, Vec<f32>) {
    let words = tokens(text);
    let len = words.len();
    let mut counts: BTreeMap<u32, u32> = BTreeMap::new();
    for token in words {
        *counts.entry(term_id(&token)).or_default() += 1;
    }
    counts
        .into_iter()
        .map(|(term, tf)| (term, bm25(tf, len)))
        .unzip()
}

/// The sparse vector of a query: term ids in increasing order, each with weight 1.
#[must_use]
pub fn sparse_query_of(text: &str) -> (Vec<u32>, Vec<f32>) {
    let mut terms: BTreeMap<u32, f32> = BTreeMap::new();
    for token in tokens(text) {
        terms.insert(term_id(&token), 1.0);
    }
    terms.into_iter().unzip()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_folded_and_split_like_the_word_index() {
        assert_eq!(
            tokens("Calibración, ÑANDÚ 2"),
            vec!["calibracion", "nandu", "2"]
        );
        assert!(tokens(" -- ").is_empty());
    }

    #[test]
    fn a_passage_shares_a_term_with_any_word_it_holds() {
        let (query, _) = sparse_of("Calibración alfa");
        let (passage, _) = sparse_of("alfa, CALIBRACION");
        assert!(query.iter().any(|term| passage.contains(term)));
        let (other, _) = sparse_of("beta");
        assert!(!query.iter().any(|term| other.contains(term)));
    }

    #[test]
    fn a_word_and_its_accented_form_share_a_term() {
        assert_eq!(sparse_of("calibración"), sparse_of("CALIBRACION"));
        let (terms, _) = sparse_of("pan pan vino");
        assert_eq!(terms.len(), 2);
    }

    fn weight_of(text: &str, word: &str) -> f32 {
        let (terms, values) = sparse_of(text);
        let term = term_id(word);
        terms
            .iter()
            .position(|found| *found == term)
            .map(|at| values[at])
            .expect("the word is in the text")
    }

    fn close(actual: f32, expected: f64) {
        assert!(
            (f64::from(actual) - expected).abs() < 1e-5,
            "weight {actual} differs from pinned {expected}"
        );
    }

    #[test]
    fn repeated_words_saturate_instead_of_counting_twice() {
        close(weight_of("pan pan vino", "pan"), 1.904311073541843);
        close(weight_of("pan pan vino", "vino"), 1.6786885245901642);
        assert!(weight_of("pan pan vino", "pan") < 2.0 * weight_of("pan pan vino", "vino"));
    }

    #[test]
    fn a_long_text_weighs_each_word_less() {
        let long = vec!["pan"; 300].join(" ");
        close(weight_of(&long, "pan"), 2.190110283252189);
        assert!(weight_of(&long, "pan") / 300.0 < weight_of("pan", "pan"));
        close(weight_of("pan", "pan"), 1.6877434821696136);
    }

    #[test]
    fn a_query_weighs_each_distinct_word_as_one() {
        let (terms, values) = sparse_query_of("pan pan vino");
        assert_eq!(terms.len(), 2);
        assert!(values.iter().all(|value| *value == 1.0));
        let mut ordered = terms.clone();
        ordered.sort_unstable();
        assert_eq!(terms, ordered);
    }

    #[test]
    fn ids_are_stable_and_fit_a_signed_word() {
        assert_eq!(id_of(&["a", "b"]), id_of(&["a", "b"]));
        assert_ne!(id_of(&["a", "b"]), id_of(&["ab"]));
        assert!(id_of(&["x"]) >= 0);
        assert_ne!(new_generation(), new_generation());
    }
}
