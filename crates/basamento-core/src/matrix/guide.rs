//! `eval --guide`: the axes, choices with costs, matrix builder, plain-language summary and
//! weak-comparison refusal message. Knows nothing about terminals.

use std::collections::BTreeMap;

use toml::Value;

use super::{Outcome, Row, MAX_SLOWDOWN, WEAK_BELOW};
use crate::config::{self, Config};
use crate::embed::catalogue;
use crate::recipe::{model_tradeoff, second_pass_sentence, short_model_name};
use crate::rerank;
use crate::status::size_text;

/// A matrix specification: `[eval.matrix]` key mapped to its candidate TOML values.
pub type Matrix = BTreeMap<String, Vec<Value>>;

/// A setting dimension offered by the guided comparison assistant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Axis {
    /// How files are cut into passages (`chunk.strategy`).
    ChunkStrategy,
    /// Search mode (`retrieve.mode`).
    RetrieveMode,
    /// Second pass reranker (`retrieve.rerank`).
    RetrieveRerank,
    /// Embedding model (`embed.model`).
    EmbedModel,
}

/// Every axis the guide offers, in the order shown.
pub const ALL: &[Axis] = &[
    Axis::ChunkStrategy,
    Axis::RetrieveMode,
    Axis::RetrieveRerank,
    Axis::EmbedModel,
];

/// One selectable value for an axis, paired with its cost description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// The TOML string value written into `[eval.matrix]`.
    pub value: String,
    /// Plain-language label including the value's cost.
    pub label: String,
}

/// The `[eval.matrix]` key corresponding to `axis`.
#[must_use]
pub fn axis_key(axis: Axis) -> &'static str {
    match axis {
        Axis::ChunkStrategy => "chunk.strategy",
        Axis::RetrieveMode => "retrieve.mode",
        Axis::RetrieveRerank => "retrieve.rerank",
        Axis::EmbedModel => "embed.model",
    }
}

/// Plain-language label for `axis`, including what changing it costs.
#[must_use]
pub fn axis_label(axis: Axis) -> String {
    match axis {
        Axis::ChunkStrategy => "How files are cut: cuts and embeds passages again.".to_owned(),
        Axis::RetrieveMode => "Search mode: no re-embedding.".to_owned(),
        Axis::RetrieveRerank => format!(
            "Second pass: no re-embedding; downloads {} on first use.",
            size_text(rerank_download_bytes())
        ),
        Axis::EmbedModel => "Embedding model: embeds again; downloads new models.".to_owned(),
    }
}

/// The values offered for `axis`, each with its cost note.
#[must_use]
pub fn choices(axis: Axis) -> Vec<Choice> {
    match axis {
        Axis::ChunkStrategy => config::STRATEGIES
            .iter()
            .map(|&name| {
                let desc = match name {
                    "markdown" => "cuts by headings; embeds again.",
                    "recursive" => "splits long sections; embeds again.",
                    "fixed" => "equal windows; embeds again.",
                    "semantic" => "cuts by meaning; embeds sentences.",
                    _ => "cuts and embeds again.",
                };
                Choice {
                    value: name.to_owned(),
                    label: format!("{name}: {desc}"),
                }
            })
            .collect(),
        Axis::RetrieveMode => config::MODES
            .iter()
            .map(|&name| {
                let desc = match name {
                    "words" => "exact matches; no re-embedding.",
                    "meaning" => "similar ideas; no re-embedding.",
                    "hybrid" => "words and meaning; no re-embedding.",
                    _ => "no re-embedding.",
                };
                Choice {
                    value: name.to_owned(),
                    label: format!("{name}: {desc}"),
                }
            })
            .collect(),
        Axis::RetrieveRerank => vec![
            Choice {
                value: rerank::NONE.to_owned(),
                label: format!("{}: off; no extra time.", rerank::NONE),
            },
            Choice {
                value: rerank::MODEL_NAME.to_owned(),
                label: format!(
                    "mmarco-mMiniLMv2: adds seconds/question ({}).",
                    size_text(rerank_download_bytes())
                ),
            },
        ],
        Axis::EmbedModel => catalogue::CATALOGUE
            .iter()
            .map(|entry| {
                let bytes = entry.model.bytes + entry.tokenizer.bytes;
                let short = short_model_name(entry.id);
                let label = match model_tradeoff(entry.id) {
                    Some(tradeoff) => {
                        let trimmed = tradeoff.trim_end_matches('.');
                        format!("{short}: {trimmed}; embeds again ({}).", size_text(bytes))
                    }
                    None => format!(
                        "{short}: embeds every passage again ({}).",
                        size_text(bytes)
                    ),
                };
                Choice {
                    value: entry.id.to_owned(),
                    label,
                }
            })
            .collect(),
    }
}

/// Builds an `[eval.matrix]` map from the chosen axes and values, omitting any empty axis.
#[must_use]
pub fn build_matrix(chosen: &[(Axis, Vec<String>)]) -> BTreeMap<String, Vec<Value>> {
    let mut matrix = BTreeMap::new();
    for (axis, values) in chosen {
        if values.is_empty() {
            continue;
        }
        matrix.insert(
            axis_key(*axis).to_owned(),
            values.iter().cloned().map(Value::String).collect(),
        );
    }
    matrix
}

/// Plain-language summary of a matrix outcome against `current`: which recipe won (or that
/// none did), what `tied` means here, and what changes against the current recipe.
#[must_use]
pub fn summarize(outcome: &Outcome, current: &Config) -> String {
    let mut lines = Vec::new();
    if outcome.weak {
        lines.push(format!(
            "Weak comparison: {} questions (at least {WEAK_BELOW} are needed to trust small differences).",
            outcome.questions
        ));
    }
    let Some(index) = outcome.winner else {
        lines.push("No winning combination was chosen.".to_owned());
        lines.push(tied_explanation(outcome));
        return lines.join("\n");
    };
    let Some(winner) = outcome.rows.get(index) else {
        lines.push("No winning combination was chosen.".to_owned());
        lines.push(tied_explanation(outcome));
        return lines.join("\n");
    };
    lines.push(winner_line(outcome, winner));
    lines.push(tied_explanation(outcome));
    lines.push(changes_against(winner, current));
    if winner_uses_rerank(winner, current) {
        lines.push(second_pass_sentence());
    }
    lines.join("\n")
}

fn winner_uses_rerank(winner: &Row, current: &Config) -> bool {
    let rerank_val = winner
        .settings
        .iter()
        .find(|(key, _)| key == "retrieve.rerank")
        .and_then(|(_, val)| val.as_str())
        .unwrap_or(current.retrieve.rerank.as_str());
    rerank_val != rerank::NONE
}

/// The refusal printed by `eval --guide` when fewer than [`WEAK_BELOW`] questions were run.
/// Intentionally does not offer `--force`.
#[must_use]
pub fn weak_save_refusal(questions: usize) -> String {
    let missing = WEAK_BELOW.saturating_sub(questions);
    format!(
        "Cannot save the winner: {questions} questions, {missing} more needed to reach {WEAK_BELOW}. Add more questions and run again."
    )
}

fn rerank_download_bytes() -> u64 {
    rerank::MODEL.bytes + rerank::TOKENIZER.bytes
}

fn all_tied(outcome: &Outcome) -> bool {
    outcome.rows.len() > 1 && outcome.rows.iter().all(|row| row.tied)
}

fn winner_line(outcome: &Outcome, winner: &Row) -> String {
    let name = if winner.label.is_empty() {
        "the current recipe"
    } else {
        winner.label.as_str()
    };
    let timing = winner
        .p50_ms
        .map_or_else(String::new, |ms| format!(", median {ms:.1} ms"));
    if all_tied(outcome) {
        return format!(
            "All {} combinations are tied (none is better): {name} is the fastest choice under the existing rule (nDCG@{} {:.3}, R@{} {:.3}, MRR {:.3}{timing}).",
            outcome.rows.len(),
            outcome.k,
            winner.ndcg,
            outcome.k,
            winner.recall,
            winner.mrr
        );
    }
    format!(
        "Winner: {name} (nDCG@{} {:.3}, R@{} {:.3}, MRR {:.3}{timing}).",
        outcome.k, winner.ndcg, outcome.k, winner.recall, winner.mrr
    )
}

fn tied_explanation(outcome: &Outcome) -> String {
    let tied_count = outcome.rows.iter().filter(|row| row.tied).count();
    let ratio = format!("{MAX_SLOWDOWN:.0}");
    let standing = if outcome.rows.is_empty() {
        "No combinations were measured.".to_owned()
    } else if all_tied(outcome) {
        format!("All {} combinations are tied.", outcome.rows.len())
    } else if tied_count <= 1 {
        "No other combination tied with the top row.".to_owned()
    } else {
        format!("{tied_count} combinations tied with the top row.")
    };
    format!(
        "What `tied` means here: these questions cannot tell the recipes apart, so a tied row is not better than the top row. Among tied measured rows (not copies), the winner is the first one whose median query time is at most {ratio}x the fastest tied median. {standing}"
    )
}

fn changes_against(winner: &Row, current: &Config) -> String {
    let mut diffs = Vec::new();
    for (key, value) in &winner.settings {
        let new_val = match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        if let Some(old_val) = current_value(current, key) {
            if old_val != new_val {
                diffs.push(format!("  {key}: {old_val} -> {new_val}"));
            }
        } else {
            diffs.push(format!("  {key}: {new_val}"));
        }
    }
    if diffs.is_empty() {
        "Against the current recipe: nothing changes.".to_owned()
    } else {
        format!("Changes against the current recipe:\n{}", diffs.join("\n"))
    }
}

fn current_value(current: &Config, key: &str) -> Option<String> {
    match key {
        "chunk.strategy" => Some(current.chunk.strategy.clone()),
        "retrieve.mode" => Some(current.retrieve.mode.clone()),
        "retrieve.rerank" => Some(current.retrieve.rerank.clone()),
        "embed.model" => Some(current.embed.model.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(label: &str, settings: Vec<(&str, &str)>, tied: bool, p50_ms: Option<f64>) -> Row {
        Row {
            settings: settings
                .into_iter()
                .map(|(k, v)| (k.to_owned(), Value::String(v.to_owned())))
                .collect(),
            label: label.to_owned(),
            recall: 0.8,
            mrr: 0.7,
            ndcg: 0.75,
            interval: (0.0, 0.0),
            tied,
            p50_ms,
            p95_ms: p50_ms,
            passages: 10,
            index_bytes: 1024,
            same_as: None,
        }
    }

    #[test]
    fn axis_labels_and_choices_cover_costs_and_sources() {
        assert_eq!(ALL.len(), 4);
        assert!(axis_label(Axis::ChunkStrategy).contains("embeds"));
        assert!(!axis_label(Axis::ChunkStrategy).contains("no download"));
        assert!(axis_label(Axis::RetrieveMode).contains("no re-embedding"));
        assert!(!axis_label(Axis::RetrieveMode).contains("no download"));
        assert!(!axis_label(Axis::RetrieveRerank).contains(crate::recipe::MEASURED_MACHINE));
        assert!(axis_label(Axis::EmbedModel).contains("downloads"));
        for axis in ALL {
            let label = axis_label(*axis);
            assert!(
                label.chars().count() <= 74,
                "too long ({}): {label}",
                label.chars().count()
            );
        }

        let strategies: Vec<Choice> = choices(Axis::ChunkStrategy);
        assert!(strategies.iter().all(|c| !c.label.contains("no download")));
        let strategy_values: Vec<String> = strategies.iter().map(|c| c.value.clone()).collect();
        assert_eq!(strategy_values, config::STRATEGIES);

        let modes: Vec<Choice> = choices(Axis::RetrieveMode);
        assert!(modes.iter().all(|c| !c.label.contains("no download")));
        let mode_values: Vec<String> = modes.iter().map(|c| c.value.clone()).collect();
        assert_eq!(mode_values, config::MODES);

        let reranks = choices(Axis::RetrieveRerank);
        assert_eq!(reranks.len(), 2);
        assert_eq!(reranks[0].value, rerank::NONE);
        assert!(!reranks[0].label.contains("no download"));
        assert_eq!(reranks[1].value, rerank::MODEL_NAME);
        assert!(!reranks[1].label.contains(crate::recipe::MEASURED_MACHINE));
        assert!(reranks[1].label.contains("seconds"));
        assert!(reranks[1]
            .label
            .contains(&size_text(rerank_download_bytes())));

        let models = choices(Axis::EmbedModel);
        assert_eq!(models.len(), catalogue::CATALOGUE.len());
        for (choice, entry) in models.iter().zip(catalogue::CATALOGUE) {
            assert_eq!(choice.value, entry.id);
            let expected = size_text(entry.model.bytes + entry.tokenizer.bytes);
            assert!(choice.label.contains(&expected), "{}", choice.label);
            assert!(choice.label.contains("embeds"), "{}", choice.label);
        }

        for axis in ALL {
            for choice in choices(*axis) {
                assert!(
                    choice.label.chars().count() <= 74,
                    "too long ({}): {}",
                    choice.label.chars().count(),
                    choice.label
                );
                assert!(!choice.label.contains(crate::recipe::MEASURED_MACHINE));
                assert!(!choice.label.contains("eval --matrix"));
            }
        }
    }

    #[test]
    fn choices_reuse_recipe_tradeoff_wording() {
        use crate::embed::MODEL_ID;
        use crate::recipe::{
            MEASURED_MACHINE, MODEL_TRADEOFF_BASE, MODEL_TRADEOFF_SMALL, RERANK_TIME,
        };

        let rerank_axis = axis_label(Axis::RetrieveRerank);
        assert!(!rerank_axis.contains(MEASURED_MACHINE), "{rerank_axis}");
        assert!(!rerank_axis.contains(".."), "{rerank_axis}");

        let models = choices(Axis::EmbedModel);
        let small = models
            .iter()
            .find(|choice| choice.value == MODEL_ID)
            .expect("small");
        assert!(
            small
                .label
                .contains(MODEL_TRADEOFF_SMALL.trim_end_matches('.')),
            "{}",
            small.label
        );
        let base = models
            .iter()
            .find(|choice| choice.value == "intfloat/multilingual-e5-base")
            .expect("base");
        assert!(
            base.label
                .contains(MODEL_TRADEOFF_BASE.trim_end_matches('.')),
            "{}",
            base.label
        );
        for other in models
            .iter()
            .filter(|choice| choice.value != MODEL_ID)
            .filter(|choice| choice.value != "intfloat/multilingual-e5-base")
        {
            assert!(
                !other
                    .label
                    .contains(MODEL_TRADEOFF_SMALL.trim_end_matches('.')),
                "{}",
                other.label
            );
            assert!(
                !other
                    .label
                    .contains(MODEL_TRADEOFF_BASE.trim_end_matches('.')),
                "{}",
                other.label
            );
        }

        let reranks = choices(Axis::RetrieveRerank);
        let on = reranks
            .iter()
            .find(|choice| choice.value == rerank::MODEL_NAME)
            .expect("on");
        assert!(!on.label.contains(MEASURED_MACHINE), "{}", on.label);
        assert!(!on.label.contains(".."), "{}", on.label);

        let modes = choices(Axis::RetrieveMode);
        for mode in &modes {
            assert!(!mode.label.contains("eval --matrix"), "{}", mode.label);
            assert!(
                !mode.label.contains(crate::recipe::TRY_MEANING_HINT),
                "{}",
                mode.label
            );
        }

        // Measured second-pass sentence and machine appear once in summarize when winner uses it.
        let current = Config::default();
        let reranked = Outcome {
            k: 5,
            questions: 30,
            weak: false,
            invalid: Vec::new(),
            rows: vec![row(
                "retrieve.rerank=on",
                vec![("retrieve.rerank", rerank::MODEL_NAME)],
                true,
                Some(120.0),
            )],
            winner: Some(0),
        };
        let summary = summarize(&reranked, &current);
        assert!(summary.contains(&second_pass_sentence()), "{summary}");
        assert!(summary.contains(RERANK_TIME), "{summary}");
        assert_eq!(summary.matches(MEASURED_MACHINE).count(), 1, "{summary}");
    }

    #[test]
    fn build_matrix_omits_empty_axes() {
        let matrix = build_matrix(&[
            (
                Axis::ChunkStrategy,
                vec!["markdown".to_owned(), "fixed".to_owned()],
            ),
            (Axis::RetrieveMode, Vec::new()),
            (Axis::RetrieveRerank, vec![rerank::NONE.to_owned()]),
        ]);
        assert_eq!(matrix.len(), 2);
        assert!(matrix.contains_key("chunk.strategy"));
        assert!(!matrix.contains_key("retrieve.mode"));
        assert!(matrix.contains_key("retrieve.rerank"));
        assert_eq!(
            matrix["chunk.strategy"],
            vec![
                Value::String("markdown".to_owned()),
                Value::String("fixed".to_owned())
            ]
        );
    }

    #[test]
    fn summarize_names_winner_tied_rule_and_changes_vs_current() {
        let current = Config::default();
        let all = Outcome {
            k: 5,
            questions: 30,
            weak: false,
            invalid: Vec::new(),
            rows: vec![
                row(
                    "chunk.strategy=fixed retrieve.mode=hybrid",
                    vec![("chunk.strategy", "fixed"), ("retrieve.mode", "hybrid")],
                    true,
                    Some(12.3),
                ),
                row(
                    "chunk.strategy=markdown retrieve.mode=hybrid",
                    vec![("chunk.strategy", "markdown"), ("retrieve.mode", "hybrid")],
                    true,
                    Some(10.0),
                ),
            ],
            winner: Some(0),
        };
        let text = summarize(&all, &current);
        assert!(!text.contains("Winner:"), "{text}");
        assert!(text.contains("All 2 combinations are tied"), "{text}");
        assert!(text.contains("none is better"), "{text}");
        assert!(text.contains("fastest choice"), "{text}");
        assert!(
            text.contains("these questions cannot tell the recipes apart"),
            "{text}"
        );
        assert!(!text.contains("bootstrap"), "{text}");
        assert!(!text.contains("confidence interval"), "{text}");
        assert!(text.contains("2x"), "{text}");
        assert!(text.contains("chunk.strategy: markdown -> fixed"), "{text}");
        assert!(
            !text.contains("retrieve.mode:"),
            "unchanged setting omitted: {text}"
        );
        assert!(!text.contains("Weak comparison"), "{text}");

        let partial = Outcome {
            k: 5,
            questions: 30,
            weak: false,
            invalid: Vec::new(),
            rows: vec![
                row(
                    "chunk.strategy=fixed retrieve.mode=hybrid",
                    vec![("chunk.strategy", "fixed"), ("retrieve.mode", "hybrid")],
                    true,
                    Some(12.3),
                ),
                row(
                    "chunk.strategy=markdown retrieve.mode=hybrid",
                    vec![("chunk.strategy", "markdown"), ("retrieve.mode", "hybrid")],
                    true,
                    Some(10.0),
                ),
                row(
                    "chunk.strategy=recursive retrieve.mode=hybrid",
                    vec![("chunk.strategy", "recursive"), ("retrieve.mode", "hybrid")],
                    false,
                    Some(9.0),
                ),
            ],
            winner: Some(0),
        };
        let partial_text = summarize(&partial, &current);
        assert!(
            partial_text.contains("Winner: chunk.strategy=fixed"),
            "{partial_text}"
        );
        assert!(
            partial_text.contains("2 combinations tied with the top row."),
            "{partial_text}"
        );
        assert!(
            !partial_text.contains("All 3 combinations are tied"),
            "{partial_text}"
        );
        assert!(!partial_text.contains("bootstrap"), "{partial_text}");
        assert!(
            !partial_text.contains("confidence interval"),
            "{partial_text}"
        );
    }

    #[test]
    fn summarize_handles_no_winner_and_no_changes() {
        let current = Config::default();
        let none = Outcome {
            k: 5,
            questions: 12,
            weak: true,
            invalid: Vec::new(),
            rows: Vec::new(),
            winner: None,
        };
        let text = summarize(&none, &current);
        assert!(text.contains("Weak comparison: 12 questions"), "{text}");
        assert!(text.contains("No winning combination"), "{text}");
        assert!(
            text.contains("these questions cannot tell the recipes apart"),
            "{text}"
        );
        assert!(!text.contains("bootstrap"), "{text}");
        assert!(!text.contains("confidence interval"), "{text}");

        let same = Outcome {
            k: 5,
            questions: 30,
            weak: false,
            invalid: Vec::new(),
            rows: vec![row(
                "chunk.strategy=markdown",
                vec![("chunk.strategy", "markdown")],
                true,
                Some(5.0),
            )],
            winner: Some(0),
        };
        let same_text = summarize(&same, &current);
        assert!(
            same_text.contains("Winner: chunk.strategy=markdown"),
            "{same_text}"
        );
        assert!(same_text.contains("nothing changes"), "{same_text}");
    }

    #[test]
    fn weak_save_refusal_counts_missing_and_never_offers_force() {
        let text = weak_save_refusal(12);
        assert!(text.contains("12 questions"), "{text}");
        assert!(text.contains("18 more needed to reach 30"), "{text}");
        assert!(
            !text.to_ascii_lowercase().contains("force"),
            "must not offer --force: {text}"
        );
    }
}
