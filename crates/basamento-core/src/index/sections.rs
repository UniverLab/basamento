//! The sections a passage or parent records, stored as JSON text in the index. An empty value
//! (the upgrade fills existing rows with one) reads as no sections.

/// The JSON text of a list of heading paths, as the index stores it.
pub(crate) fn encode(sections: &[String]) -> String {
    serde_json::to_string(sections).unwrap_or_default()
}

/// The heading paths of a stored value. A value that does not read back is taken as none: the
/// sections only steer the scorer, and the next sync writes them again.
pub(crate) fn decode(stored: &str) -> Vec<String> {
    if stored.is_empty() {
        return Vec::new();
    }
    serde_json::from_str(stored).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{decode, encode};

    #[test]
    fn a_list_round_trips_and_an_empty_value_reads_as_none() {
        let list = vec!["A > B".to_owned(), "C".to_owned()];
        assert_eq!(decode(&encode(&list)), list);
        assert!(decode("").is_empty());
        assert!(decode(&encode(&[])).is_empty());
    }
}
