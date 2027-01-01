use super::catalog::{self, Catalog};
use super::languages::registry;
use super::message::{self, Arg, Grammar};
use super::*;

const VECTORS: &str = include_str!("../../../message/tests/vectors.json");

#[test]
fn leaving_cjk_language_restores_system_or_default_han_forms() {
    use asterune_text::HanRegion;
    assert_eq!(han_region_for(&build("ja", None)), HanRegion::Japanese);
    let mut english = build("en", None);
    english.system_tag = None;
    assert_eq!(han_region_for(&english), HanRegion::SimplifiedChinese);
    english.system_tag = Some("zh-TW".to_owned());
    assert_eq!(han_region_for(&english), HanRegion::TraditionalChinese);
}

#[test]
fn prepared_languages_and_coverage_are_reused_until_reload() {
    let _pin = pin_for_test("en");
    let first = activate("de");
    let state = first.shell_state();
    let french = activate("fr");
    assert!(Arc::ptr_eq(&first.snapshot, &french.snapshot));
    assert_eq!(french.shell_state()["languages"], state["languages"]);
    assert!(Arc::ptr_eq(&first, &activate("de")));
    let fresh = reload_preference();
    assert_ne!(fresh.shell_state()["generation"], state["generation"]);
    assert!(!Arc::ptr_eq(&first, &activate("de")));
}

#[test]
fn reload_refreshes_user_catalogs_and_coverage_together() {
    let folder = asterune_testkit::scratch_path("i18n-reload");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("de.json");
    std::fs::write(
        &path,
        r#"{"language":"de","messages":{"test.greeting":"Hallo {name}","common.actions.save":"Speichern"}}"#,
    )
    .unwrap();
    let snapshot = Arc::new(CatalogSnapshot::new(Some(folder.clone())));
    let first = build_with_snapshot("de", Arc::clone(&snapshot));
    let before = first.shell_state();
    std::fs::write(
        &path,
        r#"{"language":"de","messages":{"test.greeting":"Guten Tag {name}","common.actions.save":"Speichern","common.actions.cancel":"Abbrechen"}}"#,
    )
    .unwrap();
    let cached = build_with_snapshot("de", snapshot);
    let args = [("name", Arg::from("Ada"))];
    assert_eq!(cached.translate(None, "test.greeting", &args), "Hallo Ada");
    let fresh = build("de", Some(&folder));
    assert_eq!(
        fresh.translate(None, "test.greeting", &args),
        "Guten Tag Ada"
    );
    assert_ne!(
        first.shell_state()["generation"],
        fresh.shell_state()["generation"]
    );
    let translated = |state: &Value| {
        state["languages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|language| language["code"] == "de")
            .unwrap()["translated"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(translated(&cached.shell_state()), translated(&before));
    assert_eq!(translated(&fresh.shell_state()), translated(&before) + 1);
    std::fs::remove_dir_all(folder).unwrap();
}

fn args_of(value: &Value) -> Vec<(String, Arg)> {
    value
        .as_object()
        .map(|map| {
            map.iter()
                .map(|(name, value)| {
                    let arg = match value {
                        Value::Number(number) => Arg::Number(number.as_f64().unwrap()),
                        Value::String(text) => Arg::Text(text.clone()),
                        other => Arg::Text(other.to_string()),
                    };
                    (name.clone(), arg)
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn shared_vectors_format_as_expected() {
    let vectors: Vec<Value> = serde_json::from_str(VECTORS).unwrap();
    let mut failures = Vec::new();
    for vector in &vectors {
        let code = vector["locale"].as_str().unwrap();
        let language = registry()
            .get(code)
            .unwrap_or_else(|| panic!("{code} is listed"));
        let source = vector["message"].as_str().unwrap();
        let owned = args_of(&vector["args"]);
        let args: Vec<(&str, Arg)> = owned.iter().map(|(n, a)| (n.as_str(), a.clone())).collect();
        let parsed = match message::parse(source) {
            Ok(parsed) => parsed,
            Err(error) => {
                failures.push(format!("{code} {source:?}: {error}"));
                continue;
            }
        };
        let got = parsed.format(
            args.as_slice(),
            &Grammar {
                cardinal: &language.cardinal,
                ordinal: &language.ordinal,
                symbols: &language.symbols,
            },
        );
        let expected = vector["expected"].as_str().unwrap();
        if got != expected {
            failures.push(format!(
                "{code} {source:?} {}: got {got:?}, expected {expected:?}",
                vector["args"]
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {}:\n{}",
        failures.len(),
        vectors.len(),
        failures.join("\n")
    );
}

#[test]
fn every_listed_language_has_catalog_and_valid_rules() {
    let registry = registry();
    for language in &registry.languages {
        if language.pseudo {
            assert!(catalog::built_in(&language.code).is_none());
        } else {
            let built = catalog::built_in(&language.code)
                .unwrap_or_else(|| panic!("locales/{}/ is embedded", language.code));
            assert_eq!(
                built.language, language.code,
                "the catalog names its language"
            );
        }
        assert!(
            catalog::LANGUAGE_CHOICES.contains(&language.code.as_str()),
            "{} can be chosen in Settings",
            language.code
        );
        for fallback in &language.fallback {
            assert!(
                registry.get(fallback).is_some(),
                "{} falls back to {fallback}",
                language.code
            );
        }
    }
    for (code, _) in catalog::BUILT_IN {
        assert!(
            registry.get(code).is_some(),
            "{code}/ belongs to a listed language"
        );
    }
    for choice in catalog::LANGUAGE_CHOICES {
        assert!(
            *choice == "system" || registry.get(choice).is_some(),
            "{choice} is listed"
        );
    }
}

#[test]
fn system_tags_find_closest_language() {
    let registry = registry();
    let found = |tag: &str| {
        registry
            .match_tag(tag)
            .map(|language| language.code.as_str())
    };
    assert_eq!(found("en_US.UTF-8"), Some("en"));
    assert_eq!(found("en_AU.UTF-8"), Some("en-GB"));
    assert_eq!(found("de_AT.UTF-8@euro"), Some("de"));
    assert_eq!(found("pt_BR"), Some("pt-BR"));
    assert_eq!(found("pt"), Some("pt-BR"));
    assert_eq!(found("pt-AO"), Some("pt-PT"));
    assert_eq!(found("zh_CN.UTF-8"), Some("zh-Hans"));
    assert_eq!(found("zh-Hant-TW"), Some("zh-Hant"));
    assert_eq!(found("zh-hk"), Some("zh-Hant"));
    assert_eq!(found("es_MX"), Some("es-419"));
    assert_eq!(found("es_ES"), Some("es"));
    assert_eq!(found("nn_NO"), Some("nb"));
    assert_eq!(found("iw_IL"), Some("he"));
    assert_eq!(found("sr-Latn-RS"), Some("sr"));
    assert_eq!(found("C"), None);
    assert_eq!(found("POSIX"), None);
    assert_eq!(found("C.UTF-8"), None);
    assert_eq!(found("xx_YY"), None);
}

#[test]
fn translation_fallback_preserves_language_grammar() {
    // Russian says "21 файл" with its 'one' case. Its English fallback must
    // not borrow Russian's rules, or it would say "21 file".
    let english = source_catalog(&[
        ("test.files", "{n, plural, one {# file} other {# files}}"),
        ("test.days", "{n, plural, one {# day} other {# days}}"),
    ]);
    let russian = Catalog {
        language: "ru".into(),
        messages: [(
            "test.days".to_owned(),
            "{n, plural, one {# день} few {# дня} many {# дней} other {# дня}}".to_owned(),
        )]
        .into(),
        ..Catalog::default()
    };
    let ru = registry().get("ru").unwrap();
    let en = registry().english();
    let active = Active {
        locale: ru,
        preference: "ru".into(),
        system_tag: None,
        system: None,
        layers: vec![
            Layer {
                language: ru,
                translations: catalog::index(&russian),
                catalog: russian,
            },
            Layer {
                language: en,
                translations: catalog::index(&english),
                catalog: english,
            },
        ],
        parsed: Mutex::new(HashMap::new()),
        symbols: ru.symbols.clone(),
        date: ru.date.clone(),
        undrawable: 0,
        problems: Vec::new(),
        snapshot: Arc::new(CatalogSnapshot::new(None)),
        shell: OnceLock::new(),
    };
    let days = active.translate(None, "test.days", &[("n", Arg::from(21))]);
    assert_eq!(days, "21 день");
    let files = active.translate(None, "test.files", &[("n", Arg::from(21))]);
    assert_eq!(files, "21 files", "English text keeps English plurals");
    let many = active.translate(None, "test.files", &[("n", Arg::from(12345))]);
    assert_eq!(many, "12\u{a0}345 files");
    assert_eq!(
        active.translate(None, "Not translated", &[]),
        "Not translated"
    );
}

#[test]
fn missing_glyphs_trigger_english_fallback() {
    let folder = asterune_testkit::scratch_path("i18n-undrawable");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("hi.json"),
        r#"{"language": "hi", "messages": {"common.actions.save": "सहेजें", "common.actions.cancel": "Radd"}}"#,
    )
    .unwrap();
    assert!(!renderable("सहेजें"));
    let hindi = build("hi", Some(&folder));
    assert_eq!(hindi.translate(None, "common.actions.save", &[]), "Save");
    assert_eq!(hindi.translate(None, "common.actions.cancel", &[]), "Radd");
    assert_eq!(hindi.undrawable, 1);
    std::fs::remove_dir_all(&folder).ok();
}

#[test]
fn right_to_left_and_cjk_translations_are_kept() {
    let folder = asterune_testkit::scratch_path("i18n-drawable");
    std::fs::create_dir_all(&folder).unwrap();
    for (code, save) in [
        ("ja", "保存"),
        ("ko", "저장"),
        ("zh-Hant", "儲存"),
        ("ar", "حفظ"),
        ("he", "שמירה"),
        ("fa", "ذخیره"),
        ("ur", "محفوظ کریں"),
    ] {
        std::fs::write(
            folder.join(format!("{code}.json")),
            format!(r#"{{"language": "{code}", "messages": {{"common.actions.save": "{save}"}}}}"#),
        )
        .unwrap();
        let active = build(code, Some(&folder));
        assert_eq!(
            active.translate(None, "common.actions.save", &[]),
            save,
            "{code}"
        );
        assert_eq!(active.undrawable, 0, "{code}");
    }
    let arabic = build("ar", None);
    let written = arabic.translate(None, "{n, number}", &[("n", Arg::from(1234))]);
    assert_eq!(written, "١٬٢٣٤");
    std::fs::remove_dir_all(&folder).ok();
}

#[test]
fn regional_locale_prefers_related_language_over_english() {
    let _english = pin_for_test("pt-PT");
    let active = current();
    let chain: Vec<&str> = active
        .layers
        .iter()
        .map(|layer| layer.language.code.as_str())
        .collect();
    assert_eq!(chain, ["pt-PT", "pt-BR", "en"]);
    drop(_english);
    let _pinned = pin_for_test("de");
    let chain: Vec<String> = current()
        .layers
        .iter()
        .map(|layer| layer.language.code.clone())
        .collect();
    assert_eq!(chain, ["de", "en"]);
}

#[test]
fn translation_context_distinguishes_homonyms() {
    let catalog = Catalog {
        language: "de".into(),
        messages: [("Open".to_owned(), "Offen".to_owned())].into(),
        contexts: [(
            "verb".to_owned(),
            [("Open".to_owned(), "Öffnen".to_owned())].into(),
        )]
        .into(),
    };
    assert_eq!(catalog.get(None, "Open"), Some("Offen"));
    assert_eq!(catalog.get(Some("verb"), "Open"), Some("Öffnen"));
    assert_eq!(catalog.get(Some("noun"), "Open"), None);
    let mut empty = catalog.clone();
    empty.messages.insert("Close".into(), String::new());
    assert_eq!(
        empty.get(None, "Close"),
        None,
        "an empty translation is none"
    );
}

#[test]
fn pseudo_locale_changes_text_but_not_syntax() {
    let source = "{n, plural, one {# file in {place}} other {# files in {place}}}";
    let pseudo = message::pseudo(&message::parse(source).unwrap()).to_source();
    let parsed = message::parse(&pseudo).expect("the pseudo message still parses");
    assert_eq!(
        parsed.arguments(),
        message::parse(source).unwrap().arguments()
    );
    let english = registry().english();
    let text = parsed.format(
        [("n", Arg::from(2)), ("place", Arg::from("Lobby"))].as_slice(),
        &Grammar {
            cardinal: &english.cardinal,
            ordinal: &english.ordinal,
            symbols: &english.symbols,
        },
    );
    assert!(text.starts_with('[') && text.ends_with(']'), "{text}");
    assert!(
        text.contains("2 ƒîļéš îñ Lobby"),
        "values are not accented: {text}"
    );
    assert!(
        super::renderable(&text),
        "every pseudo letter is in Studio's font: {text}"
    );
    let apostrophes = message::pseudo(&message::parse("Don''t '{'x'}'").unwrap()).to_source();
    assert!(message::parse(&apostrophes).is_ok(), "{apostrophes}");
}

#[test]
fn source_messages_are_checked_against_english() {
    assert!(extract::check_source_message("{n, plural, one {# a} other {# b}}").is_ok());
    let few = extract::check_source_message("{n, plural, one {a} few {b} other {c}}").unwrap_err();
    assert!(few.contains("no 'few'"), "{few}");
    let quoted = extract::check_source_message("Created '{name}'").unwrap_err();
    assert!(quoted.contains("apostrophe"), "{quoted}");
    assert!(extract::check_source_message("Use '{'braces'}'").is_ok());
}

#[test]
fn translations_are_checked_against_language() {
    let english = Catalog {
        language: "en".into(),
        messages: [
            (
                "test.days".to_owned(),
                "{n, plural, one {# day} other {# days}}".to_owned(),
            ),
            ("test.greeting".to_owned(), "Hello {name}".to_owned()),
        ]
        .into(),
        ..Catalog::default()
    };
    let russian = Catalog {
        language: "ru".into(),
        messages: [
            (
                "test.days".to_owned(),
                "{n, plural, one {# день} other {# дня}}".to_owned(),
            ),
            ("test.greeting".to_owned(), "Привет {nmae}".to_owned()),
            ("test.obsolete".to_owned(), "Нет".to_owned()),
        ]
        .into(),
        ..Catalog::default()
    };
    let problems = check_catalog(registry().get("ru").unwrap(), &russian, &english).join("\n");
    assert!(problems.contains("needs a 'few' case"), "{problems}");
    assert!(problems.contains("needs a 'many' case"), "{problems}");
    assert!(problems.contains("does not use {name}"), "{problems}");
    assert!(problems.contains("reads {nmae}"), "{problems}");
    assert!(problems.contains("obsolete"), "{problems}");
    let japanese = Catalog {
        language: "ja".into(),
        messages: [(
            "test.days".to_owned(),
            "{n, plural, one {# 日} other {# 日}}".to_owned(),
        )]
        .into(),
        ..Catalog::default()
    };
    let problems = check_catalog(registry().get("ja").unwrap(), &japanese, &english).join("\n");
    assert!(problems.contains("no 'one' plural"), "{problems}");
}

fn source_catalog(messages: &[(&str, &str)]) -> Catalog {
    Catalog {
        language: "en".into(),
        messages: messages
            .iter()
            .map(|(id, text)| ((*id).to_owned(), (*text).to_owned()))
            .collect(),
        ..Catalog::default()
    }
}

#[test]
fn astra_extractor_reports_calls_and_diagnostics() {
    let source = r#"
local I18n = require(script.I18n)
local tr, mark = I18n.tr, I18n.mark
local PAGE = { label = mark("test.general"), caption = tr("test.too_early") }
local function draw(count, name)
    -- i18n: the button that saves the place
    local save = tr("test.save")
    local open = tr("test.open")
    local parts = tr("test.parts", { count = count })
    local missing = tr("test.greeting")
    local typo = tr("test.greeting", { nmae = name })
    local joined = tr("test." .. name)
    local interpolated = tr(`test.{name}`)
    local dynamic = tr(PAGE.label)
    return { Text = "Not translated", label = "class/icon-name", title = "" }
end
"#;
    let mut out = extract::Extraction::with_source(source_catalog(&[
        ("test.general", "General"),
        ("test.too_early", "Too early"),
        ("test.save", "Save"),
        ("test.open", "Open"),
        (
            "test.parts",
            "{count, plural, one {# part} other {# parts}}",
        ),
        ("test.greeting", "Hello {name}"),
    ]));
    extract::astra("view/Test.astra", source, &mut out);
    let ids: Vec<_> = out.entries.keys().map(|(_, id)| id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "test.general",
            "test.greeting",
            "test.open",
            "test.parts",
            "test.save",
            "test.too_early"
        ]
    );
    let save = &out.entries[&(None, "test.save".to_owned())];
    assert!(save.notes.contains("the button that saves the place"));
    let problems: Vec<_> = out.problems.iter().map(ToString::to_string).collect();
    let all = problems.join("\n");
    for wanted in [
        "module loads",
        "given no values",
        "{name}, which it is not given",
        "does not use argument {nmae}",
        "joined string",
        "interpolated string",
    ] {
        assert!(all.contains(wanted), "{all}");
    }
    assert_eq!(problems.len(), 6, "{all}");
    let untranslated: Vec<_> = out.untranslated.iter().map(|p| p.message.clone()).collect();
    assert_eq!(untranslated, ["Text = \"Not translated\""]);
    let template = extract::template(&out);
    let greeting = template["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "test.greeting")
        .unwrap();
    assert_eq!(greeting["source"], "Hello {name}");
    assert_eq!(greeting["arguments"], serde_json::json!(["name"]));
}

#[test]
fn rust_extractor_reads_macros() {
    let source = r##"
fn notice(count: usize, from: &str) -> String {
    // A comment that says tr!("Not this") is not a call.
    let quoted = "nor tr!(\"this\")";
    // i18n: shown after an import
    let done = tr!("test.imported", count = count);
    let typed = tr!(Policy, "test.imported", count = count);
    let raw = tr!(r#"test.raw"#);
    let lost = tr!("test.from");
    let later = mark!("test.later");
    let lifetime: &'static str = "x";
    format!("{done}{raw}{lost}{later}{quoted}{lifetime}")
}

"##;
    let mut out = extract::Extraction::with_source(source_catalog(&[
        (
            "test.imported",
            "Imported {count, plural, one {# asset} other {# assets}}",
        ),
        ("test.raw", "Raw \"quoted\" text"),
        ("test.from", "Imported from ''{from}''"),
        ("test.later", "Later"),
    ]));
    extract::rust_source("src/test.rs", source, &mut out);
    let ids: Vec<_> = out.entries.keys().map(|(_, id)| id.as_str()).collect();
    assert_eq!(
        ids,
        ["test.from", "test.imported", "test.later", "test.raw"]
    );
    assert!(
        out.entries[&(None, "test.imported".to_owned())]
            .notes
            .contains("shown after an import")
    );
    let problems: Vec<_> = out.problems.iter().map(ToString::to_string).collect();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].contains("{from}, which it is not given"),
        "{problems:?}"
    );
}

#[test]
fn invalid_message_ids_or_sources_block_write() {
    let mut out =
        extract::Extraction::with_source(source_catalog(&[("test.bad", "Hello '{name}'")]));
    extract::rust_source(
        "src/test.rs",
        r#"tr!("test.missing"); tr!("English text"); tr!("test.bad");"#,
        &mut out,
    );
    assert_eq!(out.problems.len(), 3);
    assert!(
        extract::write(&out)
            .unwrap_err()
            .to_string()
            .contains("No catalogs were written")
    );
}

#[test]
fn english_catalog_is_current() {
    let scanned = extract::scan();
    let problems: Vec<String> = scanned.problems.iter().map(ToString::to_string).collect();
    assert!(
        problems.is_empty(),
        "{} translation problems:\n{}",
        problems.len(),
        problems.join("\n")
    );
    let fresh = extract::english(&scanned);
    if asterune_env::BLESS.flag() {
        extract::write(&scanned).expect("write the catalogs");
        return;
    }
    let on_disk = catalog::built_in("en").unwrap();
    let missing: Vec<String> = fresh
        .entries()
        .filter(|(context, id, _)| on_disk.get(*context, id).is_none())
        .map(|(context, id, _)| format!("{context:?} {id:?}"))
        .take(20)
        .collect();
    let stale: Vec<String> = on_disk
        .entries()
        .filter(|(context, id, _)| fresh.get(*context, id).is_none())
        .map(|(context, id, _)| format!("{context:?} {id:?}"))
        .take(20)
        .collect();
    assert!(
        missing.is_empty() && stale.is_empty(),
        "locales/en/ is out of date (run `cargo run -- i18n extract`).\nnot in it: {missing:#?}\nno longer used: {stale:#?}"
    );
}

#[test]
fn built_in_translations_are_valid() {
    let english = catalog::built_in("en").unwrap();
    let mut problems = Vec::new();
    for language in &registry().languages {
        if language.pseudo {
            continue;
        }
        let built = catalog::built_in(&language.code).unwrap();
        for problem in check_catalog(language, &built, &english) {
            problems.push(format!("{}: {problem}", language.code));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn catalog_fragments_validate_ids_namespaces_and_duplicates() {
    assert!(catalog::valid_id("plugins.permissions.requested"));
    for id in [
        "Save",
        "save",
        "common..save",
        "Common.save",
        "common.save-file",
        "common.2save",
    ] {
        assert!(!catalog::valid_id(id), "{id}");
    }
    assert!(
        Catalog::parse(
            r#"{"language":"en","messages":{"common.save":"Save","common.save":"Again"}}"#
        )
        .unwrap_err()
        .contains("duplicate key")
    );
    assert!(Catalog::parse(r#"{"language":"en","contexts":{"custom":{"common.save":"Save","common.save":"Again"}}}"#)
        .unwrap_err().contains("duplicate key"));
    let folder = asterune_testkit::scratch_path("i18n-fragments");
    let source = folder.join("en");
    std::fs::create_dir_all(source.join("common")).unwrap();
    std::fs::write(
        source.join("common.json"),
        r#"{"language":"en","messages":{"common.actions.save":"Save"}}"#,
    )
    .unwrap();
    std::fs::write(
        source.join("common/actions.json"),
        r#"{"language":"en","messages":{"common.actions.save":"Duplicate"}}"#,
    )
    .unwrap();
    let (_, problems) = catalog::read_directory(&source, "en");
    assert!(
        problems.join("\n").contains("duplicate message ID"),
        "{problems:?}"
    );
    std::fs::write(
        source.join("common/actions.json"),
        r#"{"language":"de","messages":{}}"#,
    )
    .unwrap();
    let (_, problems) = catalog::read_directory(&source, "en");
    assert!(
        problems.join("\n").contains("expected language"),
        "{problems:?}"
    );
    std::fs::write(
        source.join("common/actions.json"),
        r#"{"language":"en","messages":{"plugins.actions.install":"Install"}}"#,
    )
    .unwrap();
    let (loaded, problems) = catalog::read_directory(&source, "en");
    assert!(
        problems.join("\n").contains("does not belong to namespace"),
        "{problems:?}"
    );
    assert_eq!(loaded.get(None, "common.actions.save"), Some("Save"));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn feature_override_precedes_file_with_empty_fallback() {
    let folder = asterune_testkit::scratch_path("i18n-overrides");
    std::fs::create_dir_all(folder.join("de")).unwrap();
    std::fs::write(
        folder.join("de.json"),
        r#"{"language":"de","messages":{"common.actions.save":"Sichern"}}"#,
    )
    .unwrap();
    std::fs::write(folder.join("de/common.json"), r#"{"language":"de","messages":{"common.actions.save":"Speichern","common.actions.cancel":""}}"#).unwrap();
    let active = build("de", Some(&folder));
    assert!(active.problems.is_empty(), "{:?}", active.problems);
    assert_eq!(
        active.translate(None, "common.actions.save", &[]),
        "Speichern"
    );
    assert_eq!(
        active.translate(None, "common.actions.cancel", &[]),
        "Cancel"
    );
    let state = active.shell_state();
    let english = state["layers"].as_array().unwrap().last().unwrap();
    assert_eq!(english["messages"]["common.actions.save"], "Save");
    assert_eq!(
        english["messages"].as_object().unwrap().len(),
        catalog::built_in("en").unwrap().messages.len()
    );
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn translator_templates_are_current() {
    let scanned = extract::scan();
    assert!(scanned.problems.is_empty(), "{:?}", scanned.problems);
    let mut expected: std::collections::BTreeMap<String, Vec<Value>> = Default::default();
    for entry in extract::template(&scanned)["messages"].as_array().unwrap() {
        expected
            .entry(catalog::domain(entry["id"].as_str().unwrap()))
            .or_default()
            .push(entry.clone());
    }
    let root = extract::locales_dir().join("_meta/templates");
    let files = catalog::catalog_files(&root).unwrap();
    assert_eq!(
        files.len(),
        expected.len(),
        "obsolete templates: run i18n extract"
    );
    for (domain, messages) in expected {
        let path = root.join(format!("{domain}.json"));
        let on_disk: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            on_disk,
            serde_json::json!({ "messages": messages }),
            "{}: run i18n extract",
            path.display()
        );
    }
}

#[test]
fn document_messages_keep_application_language_through_helpers() {
    let _pin = pin_for_test("en-XA");
    let expected = tr!("document.errors.name_must_finite", name = "Position");
    assert_ne!(expected, "Position must be finite");
    let mut document = crate::StudioDocument::blank();
    let part = document
        .insert_instance(asterune_game_core::instance::ClassId::Object, None)
        .unwrap();
    let error = document
        .set_reflected_property(
            part,
            "Position",
            asterune_game_core::reflection::Variant::Vector3([f32::NAN, 0.0, 0.0]),
        )
        .unwrap_err();
    assert_eq!(error.to_string(), expected);
    let expected = tr!("document.messages.place_no_data_model_root");
    let error = crate::StudioDocument::from_arena(Default::default())
        .err()
        .expect("invalid document");
    assert_eq!(error.to_string(), expected);
}

#[test]
fn catalog_stamp_changes_with_catalog() {
    let dir = asterune_testkit::scratch("i18n-stamp");
    let write = |file: &str, text: &str| {
        std::fs::create_dir_all(dir.join("de")).unwrap();
        std::fs::write(dir.join("de").join(file), text).unwrap();
        catalog::stamp(&dir)
    };
    let first = write("common.json", "{}");
    assert_eq!(first, catalog::stamp(&dir));
    let edited = write("common.json", r#"{ "messages": {} }"#);
    assert_ne!(first, edited);
    assert_ne!(edited, write("tools.json", "{}"));
}
