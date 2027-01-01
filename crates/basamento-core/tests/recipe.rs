//! Integration tests for `basamento_core::recipe`, `config::edit` and `OllamaTags`.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

use basamento_core::config::{self, CONFIG_FILE};
use basamento_core::embed::catalogue;
use basamento_core::embed::fetch;
use basamento_core::embed::remote::{HttpOllamaTags, OllamaModel, OllamaTags};
use basamento_core::embed::MODEL_ID;
use basamento_core::error::Result;
use basamento_core::recipe::{
    apply_answers, describe_answers, file_type_options, format, goal_options, language_options,
    mode_options, model_options, model_tradeoff, redo, rerank_options, runtime_options,
    write_answers, Answers, Cost, FileType, Goal, Language, OptionItem, Question, Redo, Runtime,
    CROSS_LANG_WORDS_WARNING, EVAL_HINT, MEASURED_MACHINE, MODEL_TRADEOFF_BASE,
    MODEL_TRADEOFF_SMALL, NOT_MEASURED, OPENAI_KEY_ENV, OPENAI_MODELS, QUESTIONS, RERANK_TIME,
    SECOND_PASS_NOTE, TRY_MEANING_HINT, WIZARD_QUESTIONS,
};
use basamento_core::rerank;
use basamento_core::scan::IGNORE_FILE;
use basamento_core::status::size_text;
use basamento_core::{init, Error};
use tempfile::TempDir;

struct FakeTags {
    models: std::result::Result<Vec<OllamaModel>, String>,
}

impl OllamaTags for FakeTags {
    fn list(&self, _url: &str) -> Result<Vec<OllamaModel>> {
        self.models
            .clone()
            .map_err(|message| Error::Network { message })
    }
}

fn empty_fake_tags() -> FakeTags {
    FakeTags {
        models: Ok(Vec::new()),
    }
}

#[cfg(test)]
fn write_fake_files(home: &std::path::Path, names: &[&str]) {
    let dir = fetch::models_dir(home);
    fs::create_dir_all(&dir).expect("models dir");
    for name in names {
        fs::write(dir.join(name), b"stub").expect("model stub");
    }
}

#[test]
fn questions_are_in_the_specified_order() {
    assert_eq!(
        QUESTIONS,
        &[
            Question::FileTypes,
            Question::Language,
            Question::Goal,
            Question::Runtime,
            Question::Model,
            Question::Mode,
            Question::Rerank,
        ]
    );
    for question in QUESTIONS {
        assert!(!question.label().is_empty());
    }
    assert_eq!(
        WIZARD_QUESTIONS,
        &[
            Question::FileTypes,
            Question::Language,
            Question::Goal,
            Question::Runtime,
            Question::Model,
            Question::Mode,
        ]
    );
    assert!(!WIZARD_QUESTIONS.contains(&Question::Rerank));
}

#[test]
fn every_question_has_exactly_one_recommended_option() {
    let fake_ollama = FakeTags {
        models: Ok(vec![
            OllamaModel {
                name: "nomic-embed-text:latest".to_owned(),
                size: 274_000_000,
            },
            OllamaModel {
                name: "mxbai-embed-large:latest".to_owned(),
                size: 669_000_000,
            },
        ]),
    };
    let sets = [
        file_type_options(),
        language_options(),
        goal_options(),
        runtime_options(),
        model_options(Runtime::Onnx, Goal::Speed, None, &fake_ollama).expect("onnx"),
        model_options(Runtime::Onnx, Goal::Quality, None, &fake_ollama).expect("onnx quality"),
        model_options(Runtime::Ollama, Goal::Speed, None, &fake_ollama).expect("ollama"),
        model_options(Runtime::OpenAi, Goal::Speed, None, &fake_ollama).expect("openai"),
        mode_options(Language::Same),
        mode_options(Language::Different),
        rerank_options(Goal::Speed),
        rerank_options(Goal::Quality),
    ];
    for items in sets {
        let count = items.iter().filter(|item| item.recommended).count();
        assert_eq!(count, 1, "expected 1 recommended option in {items:?}");
        assert!(items.iter().all(|item| !item.label.is_empty()));
    }
}

#[test]
fn measured_costs_appear_only_where_measured_and_others_say_not_measured() {
    let tags = empty_fake_tags();
    let models = model_options(Runtime::Onnx, Goal::Speed, None, &tags).expect("onnx models");
    assert_eq!(models.len(), catalogue::CATALOGUE.len());

    let default = models.iter().find(|m| m.id == MODEL_ID).expect("default");
    let default_entry = catalogue::find(MODEL_ID).expect("entry");
    assert_eq!(
        default.cost.download_bytes,
        Some(default_entry.model.bytes + default_entry.tokenizer.bytes)
    );
    assert!(
        default.cost.memory.contains("1.8 GB"),
        "{}",
        default.cost.memory
    );
    assert!(
        default.cost.memory.contains("2.2 GB"),
        "{}",
        default.cost.memory
    );
    assert!(
        default.cost.time.contains("29 minutes"),
        "{}",
        default.cost.time
    );
    assert!(
        default.cost.time.contains("259 PDF"),
        "{}",
        default.cost.time
    );
    assert_eq!(default.cost.machine, Some(MEASURED_MACHINE));

    for other in models.iter().filter(|m| m.id != MODEL_ID) {
        assert!(other.cost.download_bytes.is_some());
        assert_eq!(other.cost.memory, NOT_MEASURED);
        assert_eq!(other.cost.time, NOT_MEASURED);
        assert_eq!(other.cost.machine, None);
    }

    let reranks = rerank_options(Goal::Quality);
    let off = reranks.iter().find(|r| r.id == rerank::NONE).expect("off");
    assert_eq!(off.cost.memory, NOT_MEASURED);
    assert_eq!(off.cost.time, NOT_MEASURED);
    assert_eq!(off.cost.machine, None);

    let on = reranks
        .iter()
        .find(|r| r.id == rerank::MODEL_NAME)
        .expect("on");
    assert_eq!(
        on.cost.download_bytes,
        Some(rerank::MODEL.bytes + rerank::TOKENIZER.bytes)
    );
    assert_eq!(on.cost.memory, NOT_MEASURED);
    assert!(on.cost.time.contains("4 seconds"), "{}", on.cost.time);
    assert!(on.cost.time.contains("14"), "{}", on.cost.time);
    assert_eq!(on.cost.machine, Some(MEASURED_MACHINE));

    let goals = goal_options();
    let quality = goals.iter().find(|g| g.id == "quality").expect("quality");
    assert_eq!(quality.cost, on.cost);
    let quality_text = format::format_option(quality, false);
    assert!(!quality_text.contains("no download"), "{quality_text}");
    assert!(
        quality_text.contains(&size_text(rerank::MODEL.bytes + rerank::TOKENIZER.bytes)),
        "{quality_text}"
    );
    assert!(
        quality_text.contains("adds seconds to every question"),
        "{quality_text}"
    );
    assert!(
        !quality_text.contains(MEASURED_MACHINE),
        "machine belongs in summary only: {quality_text}"
    );
    assert!(
        !quality_text.contains("memory not measured"),
        "{quality_text}"
    );

    let default_rendered = format::format_option(default, false);
    assert!(
        !default_rendered.contains(MEASURED_MACHINE),
        "machine belongs in summary only: {default_rendered}"
    );

    // Measured memory, time and machine appear once in the summary for what was chosen.
    let home = TempDir::new().expect("home");
    let rec_summary = describe_answers(&Answers::recommended(), home.path());
    assert!(rec_summary.contains("1.8 GB"), "{rec_summary}");
    assert!(rec_summary.contains("2.2 GB"), "{rec_summary}");
    assert!(rec_summary.contains("29 minutes"), "{rec_summary}");
    assert!(rec_summary.contains("259 PDF"), "{rec_summary}");
    assert!(rec_summary.contains("no second pass"), "{rec_summary}");
    assert_eq!(
        rec_summary.matches(MEASURED_MACHINE).count(),
        1,
        "{rec_summary}"
    );
    assert!(!rec_summary.contains(RERANK_TIME), "{rec_summary}");

    let quality_answers = Answers {
        goal: Goal::Quality,
        rerank: rerank::MODEL_NAME.to_owned(),
        ..Answers::recommended()
    };
    let q_summary = describe_answers(&quality_answers, home.path());
    assert!(q_summary.contains("with the second pass"), "{q_summary}");
    assert!(q_summary.contains("1.8 GB"), "{q_summary}");
    assert!(q_summary.contains(RERANK_TIME), "{q_summary}");
    assert_eq!(q_summary.matches(RERANK_TIME).count(), 1, "{q_summary}");
    assert_eq!(
        q_summary.matches(MEASURED_MACHINE).count(),
        1,
        "{q_summary}"
    );

    let unmeasured = Answers {
        runtime: Runtime::OpenAi,
        model: "text-embedding-3-small".to_owned(),
        ..Answers::recommended()
    };
    assert!(format::measured_summary(&unmeasured).is_none());
    let u_summary = describe_answers(&unmeasured, home.path());
    assert!(!u_summary.contains(MEASURED_MACHINE), "{u_summary}");
}

#[test]
fn format_cost_and_format_option_hide_empty_costs_and_name_unmeasured_parts() {
    assert_eq!(format::format_cost(&Cost::unmeasured(None)), None);
    assert_eq!(
        format::format_cost(&Cost::unmeasured(Some(1024 * 1024))),
        Some("1.0 MB".to_owned())
    );
    assert_eq!(
        format::format_cost(&Cost {
            download_bytes: Some(1024 * 1024),
            memory: NOT_MEASURED,
            time: "4 s",
            machine: Some(MEASURED_MACHINE),
        }),
        Some(format!(
            "1.0 MB; memory not measured · 4 s, measured on a {MEASURED_MACHINE}"
        ))
    );
    assert_eq!(
        format::format_cost(&Cost {
            download_bytes: None,
            memory: "1 GB",
            time: NOT_MEASURED,
            machine: Some(MEASURED_MACHINE),
        }),
        Some(format!(
            "1 GB · time not measured, measured on a {MEASURED_MACHINE}"
        ))
    );
    assert_eq!(
        format::format_cost(&Cost {
            download_bytes: None,
            memory: NOT_MEASURED,
            time: NOT_MEASURED,
            machine: Some(MEASURED_MACHINE),
        }),
        Some(format!(
            "memory not measured · time not measured, measured on a {MEASURED_MACHINE}"
        ))
    );

    let speed = goal_options()
        .into_iter()
        .find(|g| g.id == "speed")
        .expect("speed");
    let speed_text = format::format_option(&speed, true);
    assert!(
        speed_text.starts_with("Speed (recommended) (current): "),
        "{speed_text}"
    );
    assert!(!speed_text.contains("no download"), "{speed_text}");
    assert!(!speed_text.contains(" — "), "{speed_text}");

    let bare = OptionItem {
        id: "bare".to_owned(),
        label: "Plain choice".to_owned(),
        recommended: false,
        cost: Cost::unmeasured(None),
        warning: None,
        env_var: None,
    };
    assert_eq!(format::format_option(&bare, false), "Plain choice");

    let tags = empty_fake_tags();
    for options in [
        file_type_options(),
        language_options(),
        goal_options(),
        runtime_options(),
        mode_options(Language::Same),
        mode_options(Language::Different),
        rerank_options(Goal::Speed),
        rerank_options(Goal::Quality),
        model_options(Runtime::Onnx, Goal::Speed, None, &tags).expect("onnx"),
        model_options(Runtime::OpenAi, Goal::Speed, None, &tags).expect("openai"),
    ] {
        for option in &options {
            let rendered = format::format_option(option, false);
            assert!(!rendered.contains("no download"), "{rendered}");
            assert!(!rendered.contains(MEASURED_MACHINE), "{rendered}");
            assert!(
                rendered.chars().count() <= 80,
                "option exceeds 80 cols ({}): {rendered}",
                rendered.chars().count()
            );
            assert!(
                rendered.matches("MB").count() + rendered.matches("GB").count() <= 1,
                "size repeated: {rendered}"
            );
            let lower = rendered.to_ascii_lowercase();
            for jargon in [
                "wider vectors",
                "shorter inputs",
                "memory peak",
                "pdf reader",
                "dimensions",
                "token limit",
                "vector similarity",
            ] {
                assert!(!lower.contains(jargon), "jargon '{jargon}' in: {rendered}");
            }
            let without_named = rendered
                .replace("memory not measured", "")
                .replace("time not measured", "");
            assert!(!without_named.contains(NOT_MEASURED), "{rendered}");
        }
    }
    assert_eq!(
        format::option_name("Speed (recommended) (current): fast"),
        "Speed"
    );
    assert_eq!(
        format::option_name("e5-small: Faster to index."),
        "e5-small"
    );
}

#[test]
fn tradeoff_texts_name_costs_and_point_to_eval_matrix() {
    let tags = empty_fake_tags();
    let models = model_options(Runtime::Onnx, Goal::Speed, None, &tags).expect("onnx models");

    let small = models.iter().find(|m| m.id == MODEL_ID).expect("small");
    assert_eq!(model_tradeoff(&small.id), Some(MODEL_TRADEOFF_SMALL));
    assert!(
        small.label.contains(MODEL_TRADEOFF_SMALL),
        "{}",
        small.label
    );
    let small_entry = catalogue::find(MODEL_ID).expect("small entry");
    let small_size = size_text(small_entry.model.bytes + small_entry.tokenizer.bytes);
    let small_rendered = format::format_option(small, false);
    assert!(small_rendered.contains(&small_size), "{small_rendered}");
    assert_eq!(
        small_rendered.matches(&small_size).count(),
        1,
        "{small_rendered}"
    );

    let base_id = "intfloat/multilingual-e5-base";
    let base = models.iter().find(|m| m.id == base_id).expect("base");
    assert_eq!(model_tradeoff(&base.id), Some(MODEL_TRADEOFF_BASE));
    assert!(base.label.contains(MODEL_TRADEOFF_BASE), "{}", base.label);
    let base_entry = catalogue::find(base_id).expect("base entry");
    let base_size = size_text(base_entry.model.bytes + base_entry.tokenizer.bytes);
    let base_rendered = format::format_option(base, false);
    assert!(base_rendered.contains(&base_size), "{base_rendered}");
    assert_eq!(
        base_rendered.matches(&base_size).count(),
        1,
        "{base_rendered}"
    );
    assert_ne!(small_size, base_size);

    for other in models
        .iter()
        .filter(|m| m.id != MODEL_ID && m.id != base_id)
    {
        assert_eq!(model_tradeoff(&other.id), None);
        assert!(
            !other.label.contains(MODEL_TRADEOFF_SMALL),
            "{}",
            other.label
        );
        assert!(
            !other.label.contains(MODEL_TRADEOFF_BASE),
            "{}",
            other.label
        );
    }

    let reranks = rerank_options(Goal::Quality);
    let on = reranks
        .iter()
        .find(|r| r.id == rerank::MODEL_NAME)
        .expect("on");
    assert!(on.label.contains(SECOND_PASS_NOTE), "{}", on.label);
    let rendered = format::format_option(on, false);
    assert!(rendered.contains(SECOND_PASS_NOTE), "{rendered}");
    let rerank_size = size_text(rerank::MODEL.bytes + rerank::TOKENIZER.bytes);
    assert!(rendered.contains(&rerank_size), "{rendered}");
    assert_eq!(rendered.matches("MB").count(), 1, "{rendered}");
    assert!(!rendered.contains(MEASURED_MACHINE), "{rendered}");
    assert!(!on.label.contains(".."), "{}", on.label);
    let quality = goal_options()
        .into_iter()
        .find(|g| g.id == "quality")
        .expect("quality");
    let quality_rendered = format::format_option(&quality, false);
    assert!(
        quality_rendered.contains("adds seconds to every question"),
        "{quality_rendered}"
    );
    assert!(
        quality_rendered.contains(&rerank_size),
        "{quality_rendered}"
    );
    assert_eq!(
        quality_rendered.matches("MB").count(),
        1,
        "{quality_rendered}"
    );
    assert!(
        !quality_rendered.contains(MEASURED_MACHINE),
        "{quality_rendered}"
    );
    let off = reranks.iter().find(|r| r.id == rerank::NONE).expect("off");
    assert!(!off.label.contains(SECOND_PASS_NOTE), "{}", off.label);

    assert!(!TRY_MEANING_HINT.contains("eval --matrix"));
    let different = mode_options(Language::Different);
    let hybrid = different.iter().find(|o| o.id == "hybrid").expect("hybrid");
    assert!(hybrid.label.contains(TRY_MEANING_HINT), "{}", hybrid.label);
    let words = different.iter().find(|o| o.id == "words").expect("words");
    assert_eq!(words.warning.as_deref(), Some(CROSS_LANG_WORDS_WARNING));
    let same = mode_options(Language::Same);
    let same_hybrid = same.iter().find(|o| o.id == "hybrid").expect("hybrid");
    assert!(
        !same_hybrid.label.contains(TRY_MEANING_HINT),
        "{}",
        same_hybrid.label
    );

    let home = TempDir::new().expect("home");
    let summary = describe_answers(&Answers::recommended(), home.path());
    assert_eq!(summary.matches(EVAL_HINT).count(), 1, "{summary}");
    assert!(summary.ends_with(EVAL_HINT), "{summary}");

    let changes_summary = basamento_core::recipe::current::describe_changes(
        &[basamento_core::recipe::current::Change {
            field: "model",
            from: MODEL_ID.to_owned(),
            to: base_id.to_owned(),
        }],
        Redo::EmbedAgain,
    );
    assert_eq!(
        changes_summary.matches(EVAL_HINT).count(),
        1,
        "{changes_summary}"
    );
}

#[test]
fn speed_and_quality_control_recommendations() {
    let tags = empty_fake_tags();
    let speed_models = model_options(Runtime::Onnx, Goal::Speed, None, &tags).expect("models");
    assert_eq!(
        speed_models.iter().find(|m| m.recommended).expect("rec").id,
        MODEL_ID
    );
    let speed_rerank = rerank_options(Goal::Speed);
    assert_eq!(
        speed_rerank.iter().find(|r| r.recommended).expect("rec").id,
        rerank::NONE
    );
    let quality_rerank = rerank_options(Goal::Quality);
    assert_eq!(
        quality_rerank
            .iter()
            .find(|r| r.recommended)
            .expect("rec")
            .id,
        rerank::MODEL_NAME
    );
}

#[test]
fn cross_language_recommends_hybrid_and_warns_words() {
    let same = mode_options(Language::Same);
    assert!(same
        .iter()
        .find(|o| o.id == "words")
        .expect("words")
        .warning
        .is_none());

    let diff = mode_options(Language::Different);
    let hybrid = diff.iter().find(|o| o.id == "hybrid").expect("hybrid");
    assert!(hybrid.recommended);
    assert!(hybrid.label.contains("meaning"), "{}", hybrid.label);
    let words = diff.iter().find(|o| o.id == "words").expect("words");
    assert!(words.warning.is_some());
}

#[test]
fn openai_models_name_key_variable_and_warn_text_leaves_machine() {
    let tags = empty_fake_tags();
    let items = model_options(Runtime::OpenAi, Goal::Speed, None, &tags).expect("openai");
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, OPENAI_MODELS);
    for item in items {
        assert_eq!(item.env_var, Some(OPENAI_KEY_ENV));
        assert_eq!(item.cost.download_bytes, None);
        let warning = item.warning.expect("privacy warning");
        assert!(
            warning.to_lowercase().contains("leaves this machine"),
            "{warning}"
        );
    }
}

#[test]
fn ollama_lists_models_from_fake_server_and_reports_absent_or_bad_server() {
    let fake = FakeTags {
        models: Ok(vec![OllamaModel {
            name: "bge-m3:latest".to_owned(),
            size: 1_200_000_000,
        }]),
    };
    let items = model_options(Runtime::Ollama, Goal::Speed, None, &fake).expect("fake ok");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "bge-m3:latest");
    assert_eq!(items[0].cost.download_bytes, Some(1_200_000_000));
    assert_eq!(items[0].cost.memory, NOT_MEASURED);
    assert!(items[0].warning.is_none());

    // Dead loopback port: HttpOllamaTags must return an error naming the address.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(listener);
    let url = format!("http://{addr}");
    let err = model_options(
        Runtime::Ollama,
        Goal::Speed,
        Some(&url),
        &HttpOllamaTags::new(Duration::from_millis(500)),
    )
    .expect_err("absent ollama must fail");
    assert!(err.to_string().contains(&url), "{err}");

    // Non-2xx and bad JSON from a scripted local server also name the URL.
    let bad_statuses = [("500 Internal Server Error", "{}"), ("200 OK", "not-json")];
    for (status, body) in bad_statuses {
        let srv = TcpListener::bind("127.0.0.1:0").expect("bind");
        let srv_url = format!("http://{}", srv.local_addr().expect("addr"));
        let handle = thread::spawn(move || {
            let (mut stream, _) = srv.accept().expect("accept");
            let mut buf = [0_u8; 512];
            let _ = stream.read(&mut buf);
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).expect("write");
        });
        let err = HttpOllamaTags::new(Duration::from_secs(2))
            .list(&srv_url)
            .expect_err("bad reply must fail");
        handle.join().expect("join");
        assert!(err.to_string().contains(&srv_url), "{err}");
    }

    // Valid /api/tags response parses extra Ollama fields cleanly.
    let srv = TcpListener::bind("127.0.0.1:0").expect("bind");
    let srv_url = format!("http://{}", srv.local_addr().expect("addr"));
    let body = r#"{"models":[{"name":"nomic-embed-text","size":274302450,"digest":"abc"}]}"#;
    let handle = thread::spawn(move || {
        let (mut stream, _) = srv.accept().expect("accept");
        let mut buf = [0_u8; 512];
        let _ = stream.read(&mut buf);
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(reply.as_bytes()).expect("write");
    });
    let listed = HttpOllamaTags::new(Duration::from_secs(2))
        .list(&srv_url)
        .expect("valid tags");
    handle.join().expect("join");
    assert_eq!(
        listed,
        vec![OllamaModel {
            name: "nomic-embed-text".to_owned(),
            size: 274_302_450,
        }]
    );
}

#[test]
fn recommended_answers_on_a_new_folder_match_init_defaults() {
    let init_dir = TempDir::new().expect("init dir");
    let wizard_dir = TempDir::new().expect("wizard dir");
    init(init_dir.path()).expect("init");
    let from_wizard = write_answers(wizard_dir.path(), &Answers::recommended()).expect("write");
    let from_init = config::load(init_dir.path()).expect("load init");
    assert_eq!(from_wizard, from_init);
    assert!(!wizard_dir.path().join(IGNORE_FILE).exists());
}

#[test]
fn write_answers_keeps_comments_unrelated_keys_and_cleans_provider_keys() {
    let dir = TempDir::new().expect("dir");
    let config_path = dir.path().join(CONFIG_FILE);
    fs::write(
        &config_path,
        "# top comment\n\
         [chunk]\n\
         max_passage_chars = 1200 # keep this\n\
         [embed]\n\
         provider = \"openai\" # old provider\n\
         model = \"text-embedding-3-large\"\n\
         api_key_env = \"CUSTOM_KEY\"\n\
         base_url = \"https://api.openai.com/v1\"\n\
         dimensions = 1536\n\
         [retrieve]\n\
         mode = \"words\" # old mode\n\
         top_k = 9\n",
    )
    .expect("seed");

    let answers = Answers {
        runtime: Runtime::Onnx,
        model: MODEL_ID.to_owned(),
        mode: "hybrid".to_owned(),
        rerank: rerank::MODEL_NAME.to_owned(),
        ..Answers::recommended()
    };
    let loaded = write_answers(dir.path(), &answers).expect("write onnx");
    assert_eq!(loaded.embed.provider, "onnx");
    assert_eq!(loaded.embed.model, MODEL_ID);
    assert_eq!(loaded.embed.api_key_env, None);
    assert_eq!(loaded.embed.base_url, None);
    assert_eq!(loaded.embed.dimensions, None);
    assert_eq!(loaded.chunk.max_passage_chars, 1200);
    assert_eq!(loaded.retrieve.top_k, 9);
    assert_eq!(loaded.retrieve.mode, "hybrid");
    assert_eq!(loaded.retrieve.rerank, rerank::MODEL_NAME);

    let saved = fs::read_to_string(&config_path).expect("read");
    assert!(saved.contains("# top comment"), "{saved}");
    assert!(
        saved.contains("max_passage_chars = 1200 # keep this"),
        "{saved}"
    );
    assert!(saved.contains("# old provider"), "{saved}");
    assert!(saved.contains("# old mode"), "{saved}");
    assert!(!saved.contains("api_key_env"), "{saved}");
    assert!(!saved.contains("base_url"), "{saved}");
    assert!(!saved.contains("dimensions"), "{saved}");

    // Switching to OpenAI writes only documented keys; invalid answers restore previous file.
    let bad = Answers {
        runtime: Runtime::OpenAi,
        model: "text-embedding-3-small".to_owned(),
        api_key_env: Some("123-bad".to_owned()),
        ..Answers::recommended()
    };
    assert!(write_answers(dir.path(), &bad).is_err());
    let after_err = fs::read_to_string(&config_path).expect("read after err");
    assert_eq!(after_err, saved);
}

#[test]
fn ragignore_tracks_excluded_file_types_and_preserves_user_lines() {
    let dir = TempDir::new().expect("dir");
    let ignore_path = dir.path().join(IGNORE_FILE);
    fs::write(&ignore_path, "# user rule\ndrafts/\n*.txt\n").expect("seed ragignore");

    let no_pdf = Answers {
        file_types: vec![FileType::Markdown, FileType::Text],
        ..Answers::recommended()
    };
    write_answers(dir.path(), &no_pdf).expect("write no pdf");
    let text = fs::read_to_string(&ignore_path).expect("read");
    assert!(text.contains("# user rule"), "{text}");
    assert!(text.contains("drafts/"), "{text}");
    assert!(text.contains("*.pdf"), "{text}");
    assert!(!text.contains("*.txt"), "{text}");

    // Turning all file types back on drops managed patterns and keeps user lines.
    write_answers(dir.path(), &Answers::recommended()).expect("write all");
    let text = fs::read_to_string(&ignore_path).expect("read");
    assert_eq!(text, "# user rule\ndrafts/\n");

    // If only managed lines existed, turning all back on removes .ragignore.
    let solo_dir = TempDir::new().expect("solo");
    let only_md = Answers {
        file_types: vec![FileType::Markdown],
        ..Answers::recommended()
    };
    write_answers(solo_dir.path(), &only_md).expect("only md");
    assert!(solo_dir.path().join(IGNORE_FILE).is_file());
    write_answers(solo_dir.path(), &Answers::recommended()).expect("restore all");
    assert!(!solo_dir.path().join(IGNORE_FILE).exists());
}

#[test]
fn redo_reports_all_four_verdicts() {
    let home = TempDir::new().expect("home");
    let base = config::Config::default();
    let entry = catalogue::find(MODEL_ID).expect("default entry");

    // Missing model files => DownloadOnly.
    assert_eq!(redo(&base, &base, home.path()), Redo::DownloadOnly);

    // Once present => Nothing.
    write_fake_files(home.path(), &[entry.model.file, entry.tokenizer.file]);
    assert_eq!(redo(&base, &base, home.path()), Redo::Nothing);

    // Enabling rerank without its files => DownloadOnly; with files => Nothing.
    let with_rerank = apply_answers(
        &base,
        &Answers {
            rerank: rerank::MODEL_NAME.to_owned(),
            ..Answers::recommended()
        },
    );
    assert_eq!(redo(&base, &with_rerank, home.path()), Redo::DownloadOnly);
    write_fake_files(home.path(), &[rerank::MODEL.file, rerank::TOKENIZER.file]);
    assert_eq!(redo(&base, &with_rerank, home.path()), Redo::Nothing);

    // Changing chunking text => CutAgain.
    let mut recut = base.clone();
    recut.chunk.max_passage_chars = 800;
    assert_eq!(redo(&base, &recut, home.path()), Redo::CutAgain);

    // Changing model, provider or dimensions => EmbedAgain (wins over CutAgain).
    let mut other_model = recut.clone();
    other_model.embed.model = "intfloat/multilingual-e5-base".to_owned();
    assert_eq!(redo(&base, &other_model, home.path()), Redo::EmbedAgain);

    let other_provider = apply_answers(
        &base,
        &Answers {
            runtime: Runtime::Ollama,
            model: "nomic-embed-text".to_owned(),
            ..Answers::recommended()
        },
    );
    assert_eq!(redo(&base, &other_provider, home.path()), Redo::EmbedAgain);

    let mut other_dims = base.clone();
    other_dims.embed.provider = "openai".to_owned();
    other_dims.embed.model = "text-embedding-3-small".to_owned();
    let mut dims_changed = other_dims.clone();
    dims_changed.embed.dimensions = Some(512);
    assert_eq!(
        redo(&other_dims, &dims_changed, home.path()),
        Redo::EmbedAgain
    );
}
