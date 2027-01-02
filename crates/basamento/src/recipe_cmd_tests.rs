use super::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs;

use basamento_core::config::{self, Config, CONFIG_FILE};
use basamento_core::embed::catalogue;
use basamento_core::embed::fetch;
use basamento_core::embed::remote::OllamaModel;
use basamento_core::embed::MODEL_ID;
use basamento_core::recipe::{current, OptionItem, Question, Redo, Runtime};
use basamento_core::scan::IGNORE_FILE;
use tempfile::TempDir;

struct FakeTags;

impl OllamaTags for FakeTags {
    fn list(&self, _url: &str) -> Result<Vec<OllamaModel>> {
        Ok(vec![OllamaModel {
            name: "nomic-embed-text".to_owned(),
            size: 274_000_000,
        }])
    }
}

struct SelectRecord {
    question: Question,
    current: Option<String>,
    prefer_recommended: bool,
    options: Vec<OptionItem>,
}

struct ScriptedPrompts {
    selects: VecDeque<Option<usize>>,
    confirms: VecDeque<Option<bool>>,
    seen_selects: Vec<SelectRecord>,
    confirm_defaults: Vec<bool>,
}

impl ScriptedPrompts {
    fn new(selects: Vec<Option<usize>>, confirms: Vec<Option<bool>>) -> Self {
        Self {
            selects: selects.into(),
            confirms: confirms.into(),
            seen_selects: Vec::new(),
            confirm_defaults: Vec::new(),
        }
    }
}

impl WizardPrompts for ScriptedPrompts {
    fn select(&mut self, question: Question, options: &[OptionItem]) -> Result<Option<usize>> {
        self.select_with_default(question, options, None)
    }

    fn select_with_default(
        &mut self,
        question: Question,
        options: &[OptionItem],
        current: Option<&str>,
    ) -> Result<Option<usize>> {
        self.select_options(question, options, current, false)
    }

    fn select_options(
        &mut self,
        question: Question,
        options: &[OptionItem],
        current: Option<&str>,
        prefer_recommended: bool,
    ) -> Result<Option<usize>> {
        self.seen_selects.push(SelectRecord {
            question,
            current: current.map(str::to_owned),
            prefer_recommended,
            options: options.to_vec(),
        });
        let picked = self.selects.pop_front().expect("scripted select");
        if let Some(index) = picked {
            assert!(index < options.len(), "scripted pick out of range");
        }
        Ok(picked)
    }

    fn confirm(&mut self, prompt: &str) -> Result<Option<bool>> {
        self.confirm_default(prompt, true)
    }

    fn confirm_default(&mut self, _prompt: &str, default: bool) -> Result<Option<bool>> {
        self.confirm_defaults.push(default);
        Ok(self.confirms.pop_front().expect("scripted confirm"))
    }

    fn text(&mut self, _prompt: &str) -> Result<Option<String>> {
        Ok(None)
    }
}

struct FakeEffects {
    emitted: RefCell<Vec<String>>,
    writes: Cell<usize>,
    syncs: Cell<usize>,
}

impl FakeEffects {
    fn new() -> Self {
        Self {
            emitted: RefCell::new(Vec::new()),
            writes: Cell::new(0),
            syncs: Cell::new(0),
        }
    }

    fn output(&self) -> String {
        self.emitted.borrow().join("\n")
    }
}

impl WizardEffects for FakeEffects {
    fn emit(&self, text: &str) -> Result<()> {
        self.emitted.borrow_mut().push(text.to_owned());
        Ok(())
    }

    fn write_new(
        &self,
        _root: &Path,
        _name: Option<&str>,
        _answers: &Answers,
    ) -> Result<WizardWritten> {
        Err(basamento_core::Error::Internal(
            "not used by recipe tests".to_owned(),
        ))
    }

    fn sync_now(&self, _written: &WizardWritten) -> Result<()> {
        Err(basamento_core::Error::Internal(
            "not used by recipe tests".to_owned(),
        ))
    }

    fn ask_once(&self, _written: &WizardWritten, _question: &str) -> Result<()> {
        Err(basamento_core::Error::Internal(
            "not used by recipe tests".to_owned(),
        ))
    }
}

impl RecipeEffects for FakeEffects {
    fn write_changes(
        &self,
        root: &Path,
        before: &Answers,
        after: &Answers,
        replaced_provider: Option<&str>,
    ) -> Result<Config> {
        self.writes.set(self.writes.get() + 1);
        current::write_changed_answers_with_provider(root, before, after, replaced_provider)
    }

    fn sync_root(&self, _root: &Path) -> Result<()> {
        self.syncs.set(self.syncs.get() + 1);
        Ok(())
    }
}

fn write_stub_default_model(home: &Path) {
    let dir = fetch::models_dir(home);
    fs::create_dir_all(&dir).expect("models dir");
    let entry = catalogue::find(MODEL_ID).expect("default model");
    fs::write(dir.join(entry.model.file), b"m").expect("model");
    fs::write(dir.join(entry.tokenizer.file), b"t").expect("tokenizer");
}

#[test]
fn scripted_model_change_defaults_confirm_to_no_keeps_comments_and_syncs() {
    let dir = TempDir::new().expect("temp dir");
    let home = TempDir::new().expect("home");
    write_stub_default_model(home.path());
    let toml = "# collection header\n[embed]\nmodel = \"intfloat/multilingual-e5-small\" # pinned\n\n[retrieve]\nmode = \"hybrid\" # keep me\n";
    fs::write(dir.path().join(CONFIG_FILE), toml).expect("config");
    let cfg = config::load(dir.path()).expect("load");
    // Keep all=0, same=0, speed=0, onnx=0, pick e5-base (index 1), hybrid=2.
    let mut prompts = ScriptedPrompts::new(
        vec![Some(0), Some(0), Some(0), Some(0), Some(1), Some(2)],
        vec![Some(true), Some(true)],
    );
    let effects = FakeEffects::new();
    let outcome = run_recipe(
        dir.path(),
        &cfg,
        &mut prompts,
        &FakeTags,
        home.path(),
        &effects,
    )
    .expect("run_recipe");
    assert!(matches!(outcome, RecipeOutcome::Written(_)));
    assert_eq!(effects.writes.get(), 1);
    assert_eq!(effects.syncs.get(), 1);
    assert_eq!(prompts.confirm_defaults, vec![false, true]);
    let out = effects.output();
    assert!(out.contains("embeds every passage again"), "{out}");
    assert!(out.contains("model"), "{out}");
    // The wizard prints the short model lines once after the write, so the sync it
    // offers can skip its own copy.
    assert_eq!(out.matches("I embed with ").count(), 1, "{out}");
    assert!(
        out.contains("I embed with intfloat/multilingual-e5-base"),
        "{out}"
    );
    assert!(out.contains("this machine"), "{out}");
    assert!(out.contains("1.0 GB"), "{out}");
    assert!(out.contains("[embed] model"), "{out}");
    assert!(out.contains("My second pass"), "{out}");
    assert!(!out.contains("dimensions"), "{out}");
    assert!(!out.contains("tokens"), "{out}");
    assert_eq!(out.matches(recipe::EVAL_HINT).count(), 1, "{out}");
    let saved = fs::read_to_string(dir.path().join(CONFIG_FILE)).expect("saved");
    assert!(saved.contains("# collection header"), "{saved}");
    assert!(saved.contains("# pinned"), "{saved}");
    assert!(saved.contains("# keep me"), "{saved}");
    assert!(saved.contains("intfloat/multilingual-e5-base"), "{saved}");
}

#[test]
fn scripted_mode_only_change_defaults_confirm_to_yes() {
    let dir = TempDir::new().expect("temp dir");
    let home = TempDir::new().expect("home");
    write_stub_default_model(home.path());
    fs::write(
        dir.path().join(CONFIG_FILE),
        "[retrieve]\nmode = \"hybrid\"\n",
    )
    .expect("config");
    let cfg = config::load(dir.path()).expect("load");
    // Change only mode from hybrid (2) to words (0); decline sync.
    let mut prompts = ScriptedPrompts::new(
        vec![Some(0), Some(0), Some(0), Some(0), Some(0), Some(0)],
        vec![Some(true), Some(false)],
    );
    let effects = FakeEffects::new();
    let outcome = run_recipe(
        dir.path(),
        &cfg,
        &mut prompts,
        &FakeTags,
        home.path(),
        &effects,
    )
    .expect("run_recipe");
    assert!(matches!(outcome, RecipeOutcome::Written(_)));
    assert_eq!(prompts.confirm_defaults, vec![true, true]);
    assert_eq!(effects.syncs.get(), 0);
    let out = effects.output();
    assert!(
        out.contains("does not need to redo or download anything"),
        "{out}"
    );
    assert!(out.contains("basamento sync"), "{out}");
    let saved = fs::read_to_string(dir.path().join(CONFIG_FILE)).expect("saved");
    assert!(saved.contains("mode = \"words\""), "{saved}");
}

#[test]
fn no_change_does_not_write_and_says_so() {
    let dir = TempDir::new().expect("temp dir");
    let home = TempDir::new().expect("home");
    let original = "# untouched\n[retrieve]\nmode = \"hybrid\"\n";
    fs::write(dir.path().join(CONFIG_FILE), original).expect("config");
    let cfg = config::load(dir.path()).expect("load");
    let mut prompts = ScriptedPrompts::new(
        vec![Some(0), Some(0), Some(0), Some(0), Some(0), Some(2)],
        vec![],
    );
    let effects = FakeEffects::new();
    let outcome = run_recipe(
        dir.path(),
        &cfg,
        &mut prompts,
        &FakeTags,
        home.path(),
        &effects,
    )
    .expect("run_recipe");
    assert_eq!(outcome, RecipeOutcome::Unchanged);
    assert_eq!(effects.writes.get(), 0);
    let out = effects.output();
    assert!(out.contains("No changes"), "{out}");
    assert_eq!(out.matches(recipe::EVAL_HINT).count(), 1, "{out}");
    assert_eq!(
        fs::read_to_string(dir.path().join(CONFIG_FILE)).expect("read"),
        original
    );
}

#[test]
fn cancel_on_prompt_or_confirm_writes_nothing() {
    let dir = TempDir::new().expect("temp dir");
    let home = TempDir::new().expect("home");
    let original = "# keep\n[retrieve]\nmode = \"hybrid\"\n";
    fs::write(dir.path().join(CONFIG_FILE), original).expect("config");
    let cfg = config::load(dir.path()).expect("load");

    let mut cancel_early = ScriptedPrompts::new(vec![None], vec![]);
    let effects = FakeEffects::new();
    let outcome = run_recipe(
        dir.path(),
        &cfg,
        &mut cancel_early,
        &FakeTags,
        home.path(),
        &effects,
    )
    .expect("run_recipe");
    assert_eq!(outcome, RecipeOutcome::Cancelled);
    assert_eq!(effects.writes.get(), 0);
    assert!(effects.output().contains("folder untouched"));

    let mut decline = ScriptedPrompts::new(
        vec![Some(0), Some(0), Some(0), Some(0), Some(0), Some(0)],
        vec![Some(false)],
    );
    let effects = FakeEffects::new();
    let outcome = run_recipe(
        dir.path(),
        &cfg,
        &mut decline,
        &FakeTags,
        home.path(),
        &effects,
    )
    .expect("run_recipe");
    assert_eq!(outcome, RecipeOutcome::Cancelled);
    assert_eq!(effects.writes.get(), 0);
    assert_eq!(
        fs::read_to_string(dir.path().join(CONFIG_FILE)).expect("read"),
        original
    );
}

#[test]
fn unknown_model_and_partial_ragignore_offer_keep_what_is_there() {
    let dir = TempDir::new().expect("temp dir");
    let home = TempDir::new().expect("home");
    let model_dir = dir.path().join("my-model");
    fs::create_dir_all(&model_dir).expect("model dir");
    let toml = "[embed]\nmodel = \"custom-own\"\n[embed.local.custom-own]\ndir = \"my-model\"\n\n[retrieve]\nmode = \"hybrid\"\n";
    fs::write(dir.path().join(CONFIG_FILE), toml).expect("config");
    fs::write(dir.path().join(IGNORE_FILE), "*.pdf\n").expect("ragignore");
    let cfg = config::load(dir.path()).expect("load");
    let model_index = catalogue::CATALOGUE.len();
    // Pick "keep" (index 4) for file types, and "keep what is there (custom-own)" for model.
    let mut prompts = ScriptedPrompts::new(
        vec![
            Some(4),
            Some(0),
            Some(0),
            Some(0),
            Some(model_index),
            Some(2),
        ],
        vec![],
    );
    let effects = FakeEffects::new();
    let outcome = run_recipe(
        dir.path(),
        &cfg,
        &mut prompts,
        &FakeTags,
        home.path(),
        &effects,
    )
    .expect("run_recipe");
    assert_eq!(outcome, RecipeOutcome::Unchanged);
    assert_eq!(effects.writes.get(), 0);
    let ft = &prompts.seen_selects[0];
    assert_eq!(ft.question, Question::FileTypes);
    assert_eq!(ft.current.as_deref(), Some("keep"));
    assert!(
        ft.options[4].label.contains("keep what is there"),
        "{:?}",
        ft.options[4]
    );
    let model = &prompts.seen_selects[4];
    assert_eq!(model.question, Question::Model);
    assert_eq!(model.current.as_deref(), Some("custom-own"));
    let kept = &model.options[model_index];
    assert!(kept.label.contains("keep what is there"), "{kept:?}");
    let formatted = init_wizard::display_option_with(kept, true);
    assert!(formatted.contains("(current)"), "{formatted}");
    assert_eq!(
        fs::read_to_string(dir.path().join(IGNORE_FILE)).expect("read"),
        "*.pdf\n"
    );
}

#[test]
fn unknown_runtime_offers_keep_what_is_there_and_leaves_it_untouched() {
    let dir = TempDir::new().expect("temp dir");
    let home = TempDir::new().expect("home");
    let mut cfg = Config::default();
    cfg.embed.provider = "my-provider".to_owned();
    cfg.embed.model = "my-model".to_owned();
    // Runtime options gain "keep" at index 3; model offers only "keep" at index 0.
    let mut prompts = ScriptedPrompts::new(
        vec![Some(0), Some(0), Some(0), Some(3), Some(0), Some(2)],
        vec![],
    );
    let effects = FakeEffects::new();
    let outcome = run_recipe(
        dir.path(),
        &cfg,
        &mut prompts,
        &FakeTags,
        home.path(),
        &effects,
    )
    .expect("run_recipe");
    assert_eq!(outcome, RecipeOutcome::Unchanged);
    assert_eq!(effects.writes.get(), 0);
    let runtime = &prompts.seen_selects[3];
    assert_eq!(runtime.question, Question::Runtime);
    assert_eq!(runtime.current.as_deref(), Some("keep"));
    let kept = &runtime.options[3];
    assert!(kept.label.contains("keep what is there"), "{kept:?}");
    assert!(kept.label.contains("my-provider"), "{kept:?}");
    let formatted = init_wizard::display_option_with(kept, true);
    assert!(formatted.contains("(current)"), "{formatted}");
    let model = &prompts.seen_selects[4];
    assert_eq!(model.question, Question::Model);
    assert_eq!(model.current.as_deref(), Some("keep"));
    assert_eq!(model.options.len(), 1);
    assert!(
        model.options[0].label.contains("my-model"),
        "{:?}",
        model.options[0]
    );
}

#[test]
fn unknown_runtime_kept_with_mode_change_does_not_report_reembed() {
    let dir = TempDir::new().expect("temp dir");
    let home = TempDir::new().expect("home");
    let original = "[embed]\nprovider = \"my-provider\"\nmodel = \"my-model\"\n\n[retrieve]\nmode = \"hybrid\"\n";
    fs::write(dir.path().join(CONFIG_FILE), original).expect("config");
    let mut cfg = Config::default();
    cfg.embed.provider = "my-provider".to_owned();
    cfg.embed.model = "my-model".to_owned();
    let mut prompts = ScriptedPrompts::new(
        vec![Some(0), Some(0), Some(0), Some(3), Some(0), Some(0)],
        vec![Some(false)],
    );
    let effects = FakeEffects::new();
    let outcome = run_recipe(
        dir.path(),
        &cfg,
        &mut prompts,
        &FakeTags,
        home.path(),
        &effects,
    )
    .expect("run_recipe");
    assert_eq!(outcome, RecipeOutcome::Cancelled);
    assert_eq!(effects.writes.get(), 0);
    assert_eq!(prompts.confirm_defaults, vec![true]);
    let out = effects.output();
    assert!(
        out.contains("does not need to redo or download anything"),
        "{out}"
    );
    assert!(!out.contains("runtime:"), "{out}");
}

#[test]
fn replacing_unknown_runtime_with_onnx_writes_provider_and_clears_keys() {
    let dir = TempDir::new().expect("temp dir");
    let home = TempDir::new().expect("home");
    let original = "[embed]\nprovider = \"my-provider\"\nmodel = \"my-model\"\napi_key_env = \"OLD_KEY\"\nbase_url = \"https://old.example/v1\"\ndimensions = 512\n";
    fs::write(dir.path().join(CONFIG_FILE), original).expect("config");
    let mut cfg = Config::default();
    cfg.embed.provider = "my-provider".to_owned();
    cfg.embed.model = "my-model".to_owned();
    cfg.embed.api_key_env = Some("OLD_KEY".to_owned());
    cfg.embed.base_url = Some("https://old.example/v1".to_owned());
    cfg.embed.dimensions = Some(512);
    // Switch from unknown provider to onnx (index 0); pick default onnx model (index 0).
    let mut prompts = ScriptedPrompts::new(
        vec![Some(0), Some(0), Some(0), Some(0), Some(0), Some(2)],
        vec![Some(true), Some(false)],
    );
    let effects = FakeEffects::new();
    let outcome = run_recipe(
        dir.path(),
        &cfg,
        &mut prompts,
        &FakeTags,
        home.path(),
        &effects,
    )
    .expect("run_recipe");
    assert!(matches!(outcome, RecipeOutcome::Written(_)));
    assert_eq!(prompts.seen_selects[4].current, None);
    assert_eq!(prompts.confirm_defaults, vec![false, true]);
    let out = effects.output();
    assert!(out.contains("my-provider -> onnx"), "{out}");
    assert!(out.contains("embeds every passage again"), "{out}");
    let saved = fs::read_to_string(dir.path().join(CONFIG_FILE)).expect("saved");
    assert!(saved.contains("provider = \"onnx\""), "{saved}");
    assert!(!saved.contains("api_key_env"), "{saved}");
    assert!(!saved.contains("base_url"), "{saved}");
    assert!(!saved.contains("dimensions"), "{saved}");
}

#[test]
fn runtime_change_clears_provider_keys_and_drops_previous_model_default() {
    let dir = TempDir::new().expect("temp dir");
    let home = TempDir::new().expect("home");
    let toml = "[embed]\nprovider = \"openai\"\nmodel = \"text-embedding-3-small\"\napi_key_env = \"MY_KEY\"\nbase_url = \"https://proxy.example/v1\"\ndimensions = 512\n";
    fs::write(dir.path().join(CONFIG_FILE), toml).expect("config");
    let cfg = config::load(dir.path()).expect("load");
    // Switch runtime from openai to onnx (index 0); pick default onnx model (index 0).
    let mut prompts = ScriptedPrompts::new(
        vec![Some(0), Some(0), Some(0), Some(0), Some(0), Some(2)],
        vec![Some(true), Some(false)],
    );
    let effects = FakeEffects::new();
    let outcome = run_recipe(
        dir.path(),
        &cfg,
        &mut prompts,
        &FakeTags,
        home.path(),
        &effects,
    )
    .expect("run_recipe");
    assert!(matches!(outcome, RecipeOutcome::Written(_)));
    assert_eq!(prompts.seen_selects[3].current.as_deref(), Some("openai"));
    assert_eq!(prompts.seen_selects[4].current, None);
    let saved = fs::read_to_string(dir.path().join(CONFIG_FILE)).expect("saved");
    assert!(saved.contains("provider = \"onnx\""), "{saved}");
    assert!(!saved.contains("api_key_env"), "{saved}");
    assert!(!saved.contains("base_url"), "{saved}");
    assert!(!saved.contains("dimensions"), "{saved}");
}

#[test]
fn redo_helpers_cover_all_four_variants() {
    for (verdict, expected_reindex) in [
        (Redo::EmbedAgain, true),
        (Redo::CutAgain, true),
        (Redo::DownloadOnly, false),
        (Redo::Nothing, false),
    ] {
        assert_eq!(current::needs_reindex(verdict), expected_reindex);
        assert!(!current::redo_text(verdict).is_empty());
    }
    assert!(current::redo_text(Redo::EmbedAgain).contains("embeds every passage again"));
    assert!(current::redo_text(Redo::CutAgain).contains("cuts the files into passages again"));
    assert!(current::redo_text(Redo::DownloadOnly).contains("only downloads a missing model"));
    assert!(current::redo_text(Redo::Nothing).contains("does not need to redo"));
    assert_eq!(current::file_types_option_id(&[]), None);
    assert_eq!(
        current::answers_from_config(Path::new("/nonexistent"), &Config::default()).runtime,
        Runtime::Onnx
    );
}

#[test]
fn write_changed_answers_keeps_untouched_embed_keys_and_ragignore() {
    let dir = TempDir::new().expect("temp dir");
    let toml = "# note\n[embed]\nprovider = \"openai\"\nmodel = \"text-embedding-3-small\"\napi_key_env = \"MY_KEY\"\ndimensions = 512\n\n[retrieve]\nmode = \"hybrid\"\n";
    fs::write(dir.path().join(CONFIG_FILE), toml).expect("config");
    let cfg = config::load(dir.path()).expect("load");
    let before = current::answers_from_config(dir.path(), &cfg);
    let mut after = before.clone();
    after.mode = "words".to_owned();
    current::write_changed_answers(dir.path(), &before, &after).expect("write");
    let saved = fs::read_to_string(dir.path().join(CONFIG_FILE)).expect("saved");
    assert!(saved.contains("# note"), "{saved}");
    assert!(saved.contains("api_key_env = \"MY_KEY\""), "{saved}");
    assert!(saved.contains("dimensions = 512"), "{saved}");
    assert!(saved.contains("mode = \"words\""), "{saved}");
    assert!(!dir.path().join(IGNORE_FILE).exists());
}

fn assert_cursor(
    record: &SelectRecord,
    expected_prefer_rec: bool,
    expected_current: &str,
    expected_cursor_id: &str,
) {
    assert_eq!(record.prefer_recommended, expected_prefer_rec);
    assert_eq!(record.current.as_deref(), Some(expected_current));
    let cursor = init_wizard::initial_cursor(
        &record.options,
        record.current.as_deref(),
        record.prefer_recommended,
    );
    assert_eq!(record.options[cursor].id, expected_cursor_id);
    let cur = record
        .options
        .iter()
        .find(|o| o.id == expected_current)
        .expect("current option");
    assert!(init_wizard::display_option_with(cur, true).contains("(current)"));
}

#[test]
fn goal_change_preselects_recommended_model_and_sets_rerank() {
    let dir = TempDir::new().expect("temp dir");
    let home = TempDir::new().expect("home");
    let base_id = "intfloat/multilingual-e5-base";
    let rerank_id = basamento_core::rerank::MODEL_NAME;

    // Speed -> Quality: current has non-default model and rerank off.
    let toml_speed = format!(
        "[embed]\nmodel = \"{base_id}\"\n[retrieve]\nmode = \"hybrid\"\nrerank = \"none\"\n"
    );
    fs::write(dir.path().join(CONFIG_FILE), toml_speed).expect("config speed");
    let cfg_speed = config::load(dir.path()).expect("load speed");
    let mut prompts = ScriptedPrompts::new(
        vec![Some(0), Some(0), Some(1), Some(0), Some(0), Some(2)],
        vec![Some(true), Some(false)],
    );
    let effects = FakeEffects::new();
    let outcome = run_recipe(
        dir.path(),
        &cfg_speed,
        &mut prompts,
        &FakeTags,
        home.path(),
        &effects,
    )
    .expect("run_recipe speed->quality");
    let RecipeOutcome::Written(after) = outcome else {
        panic!("expected written");
    };
    assert_eq!(after.rerank, rerank_id);
    assert_eq!(prompts.seen_selects.len(), 6);
    assert_cursor(&prompts.seen_selects[2], false, "speed", "speed");
    assert_cursor(&prompts.seen_selects[4], true, base_id, MODEL_ID);

    // Quality -> Speed: current has non-default model and rerank on.
    let toml_quality = format!(
        "[embed]\nmodel = \"{base_id}\"\n[retrieve]\nmode = \"hybrid\"\nrerank = \"{rerank_id}\"\n"
    );
    fs::write(dir.path().join(CONFIG_FILE), toml_quality).expect("config quality");
    let cfg_quality = config::load(dir.path()).expect("load quality");
    let mut prompts = ScriptedPrompts::new(
        vec![Some(0), Some(0), Some(0), Some(0), Some(0), Some(2)],
        vec![Some(true), Some(false)],
    );
    let effects = FakeEffects::new();
    let outcome = run_recipe(
        dir.path(),
        &cfg_quality,
        &mut prompts,
        &FakeTags,
        home.path(),
        &effects,
    )
    .expect("run_recipe quality->speed");
    let RecipeOutcome::Written(after) = outcome else {
        panic!("expected written");
    };
    assert_eq!(after.rerank, "none");
    assert_eq!(prompts.seen_selects.len(), 6);
    assert_cursor(&prompts.seen_selects[2], false, "quality", "quality");
    assert_cursor(&prompts.seen_selects[4], true, base_id, MODEL_ID);

    // Same goal (Quality -> Quality): keeps current choices preselected and leaves file unchanged.
    fs::write(
        dir.path().join(CONFIG_FILE),
        format!(
            "[embed]\nmodel = \"{base_id}\"\n[retrieve]\nmode = \"hybrid\"\nrerank = \"{rerank_id}\"\n"
        ),
    )
    .expect("restore quality");
    let mut prompts = ScriptedPrompts::new(
        vec![Some(0), Some(0), Some(1), Some(0), Some(1), Some(2)],
        vec![],
    );
    let effects = FakeEffects::new();
    let outcome = run_recipe(
        dir.path(),
        &cfg_quality,
        &mut prompts,
        &FakeTags,
        home.path(),
        &effects,
    )
    .expect("run_recipe quality->quality");
    assert_eq!(outcome, RecipeOutcome::Unchanged);
    assert_cursor(&prompts.seen_selects[4], false, base_id, base_id);
}

#[test]
fn accepting_preselections_with_unknown_rerank_leaves_toml_unchanged() {
    let dir = TempDir::new().expect("temp dir");
    let home = TempDir::new().expect("home");
    let original = "[embed]\nmodel = \"intfloat/multilingual-e5-small\"\n\n[retrieve]\nmode = \"hybrid\"\nrerank = \"custom-reranker\"\n";
    fs::write(dir.path().join(CONFIG_FILE), original).expect("config");
    let mut cfg = Config::default();
    cfg.retrieve.rerank = "custom-reranker".to_owned();
    // Accept preselection Quality (1) since rerank != "none", keep all other defaults.
    let mut prompts = ScriptedPrompts::new(
        vec![Some(0), Some(0), Some(1), Some(0), Some(0), Some(2)],
        vec![],
    );
    let effects = FakeEffects::new();
    let outcome = run_recipe(
        dir.path(),
        &cfg,
        &mut prompts,
        &FakeTags,
        home.path(),
        &effects,
    )
    .expect("run_recipe");
    assert_eq!(outcome, RecipeOutcome::Unchanged);
    assert_eq!(effects.writes.get(), 0);
    assert_cursor(&prompts.seen_selects[2], false, "quality", "quality");
    assert_eq!(
        fs::read_to_string(dir.path().join(CONFIG_FILE)).expect("read"),
        original
    );
}
