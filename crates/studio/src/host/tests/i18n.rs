use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};
use asterune_game_core::gui::GuiLayoutStats;
use serde_json::Value;

use super::show_panel;
use crate::i18n::PREFERENCE;
use crate::i18n::languages::REGISTRY;
use crate::studio_assets::STUDIO_MAIN;
use crate::{i18n, settings, test_support};

const MESSAGE_FORMAT: &str =
    include_str!("../../../../../engine/assets/studio/i18n/MessageFormat.astra");
const VECTORS: &str = include_str!("../../../../message/tests/vectors.json");

fn to_lua(lua: &mlua::Lua, value: &Value) -> mlua::Value {
    match value {
        Value::Null => mlua::Value::Nil,
        Value::Bool(flag) => mlua::Value::Boolean(*flag),
        Value::Number(number) => mlua::Value::Number(number.as_f64().unwrap_or(0.0)),
        Value::String(text) => mlua::Value::String(lua.create_string(text).expect("a string")),
        Value::Array(items) => {
            let table = lua.create_table().expect("a table");
            for (index, item) in items.iter().enumerate() {
                table.set(index + 1, to_lua(lua, item)).expect("set");
            }
            mlua::Value::Table(table)
        }
        Value::Object(map) => {
            let table = lua.create_table().expect("a table");
            for (key, item) in map {
                table.set(key.as_str(), to_lua(lua, item)).expect("set");
            }
            mlua::Value::Table(table)
        }
    }
}

fn languages() -> Value {
    serde_json::from_str(REGISTRY).expect("the registry parses")
}

#[test]
fn astra_formatter_agrees_with_shared_vectors() {
    let lua = mlua::Lua::new();
    let module: mlua::Table = lua
        .load(MESSAGE_FORMAT)
        .set_name("MessageFormat")
        .eval()
        .expect("MessageFormat loads");
    lua.globals().set("MessageFormat", module).expect("set");
    let vectors: Value = serde_json::from_str(VECTORS).expect("vectors parse");
    lua.globals()
        .set("VECTORS", to_lua(&lua, &vectors))
        .expect("set");
    lua.globals()
        .set("LANGUAGES", to_lua(&lua, &languages()["languages"]))
        .expect("set");
    let failures: mlua::Table = lua
        .load(
            r#"
local grammars = {}
for _, language in LANGUAGES do
	grammars[language.code] = {
		cardinal = MessageFormat.compileRules(language.plural),
		ordinal = MessageFormat.compileRules(language.ordinal),
		number = language.number or {},
	}
end
local failures = {}
for _, vector in VECTORS do
	local parsed = MessageFormat.parse(vector.message)
	if not parsed.ok then
		table.insert(failures, `{vector.locale} {vector.message}: {parsed.error}`)
		continue
	end
	local grammar = grammars[vector.locale]
	local ok, got = pcall(MessageFormat.format, parsed.value, vector.args, grammar)
	if not ok then
		table.insert(failures, `{vector.locale} {vector.message}: {got}`)
	elseif got ~= vector.expected then
		table.insert(failures, `{vector.locale} {vector.message}: got "{got}", expected "{vector.expected}"`)
	end
end
-- What does not parse is explained, as in Rust.
for _, case in {
	{ "{", "name" },
	{ "{n, plural, one {x}}", "'other'" },
	{ "{n, plural, lots {x} other {y}}", "plural category" },
	{ "{n, select, a {x}}", "'other'" },
	{ "{n, colour}", "argument type" },
	{ "a } b", "unmatched" },
	{ "{n, number, ::sparkly}", "skeleton" },
	{ "{n, plural, one {x} one {y} other {z}}", "twice" },
} do
	local parsed = MessageFormat.parse(case[1])
	if parsed.ok or not string.find(parsed.error, case[2], 1, true) then
		table.insert(failures, `{case[1]} should fail with {case[2]}, got {if parsed.ok then "nodes" else parsed.error}`)
	end
end
return failures
"#,
        )
        .set_name("vectors")
        .eval()
        .expect("the vectors run");
    let failures: Vec<String> = failures
        .sequence_values::<String>()
        .map(|failure| failure.expect("a failure message"))
        .collect();
    assert!(
        failures.is_empty(),
        "{} failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn scratch_project(tag: &str) -> crate::StudioProject {
    test_support::scratch_project(&format!("studio-{tag}"), "Scratch")
}

fn mount(tag: &str, capture: bool) -> (std::rc::Rc<super::StudioHost>, ShellProbe) {
    mount_project(scratch_project(tag), capture)
}

fn mount_project(
    project: crate::StudioProject,
    capture: bool,
) -> (std::rc::Rc<super::StudioHost>, ShellProbe) {
    mount_host(super::StudioHost::new(project), capture)
}

fn mount_host(
    host: std::rc::Rc<super::StudioHost>,
    capture: bool,
) -> (std::rc::Rc<super::StudioHost>, ShellProbe) {
    let bridge: std::rc::Rc<dyn asterune_engine::HostBridge> = std::rc::Rc::clone(&host) as _;
    let config = ShellConfig {
        title: "Studio test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    };
    let probe = shell::probe(&config, bridge, (1600, 900), 12, capture)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    (host, probe)
}

fn choose_language(probe: &mut ShellProbe, code: &str) {
    assert!(
        probe.press("Select_appearance.language", 12),
        "{:?}",
        probe.logs
    );
    assert!(
        probe.press(&format!("Option_{code}"), 30),
        "no option for {code}: {:?}",
        probe.logs
    );
}

#[test]
fn language_selection_relocalizes_studio() {
    let (host, mut probe) = mount("i18n-switch", false);
    assert!(probe.press("SettingsButton", 20), "{:?}", probe.logs);
    assert!(probe.press("Rail_general", 20), "{:?}", probe.logs);
    let rail = probe.text_under("Rail_general").join(" ");
    assert!(rail.contains("General"), "{rail}");

    choose_language(&mut probe, "en-XA");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let rail = probe.text_under("Rail_general").join(" ");
    assert!(
        rail.contains('[') && !rail.contains("General"),
        "the rail is in the pseudo-locale: {rail}"
    );
    assert_eq!(i18n::current().locale.code, "en-XA", "and so is the host");
    let refused = super::HostBridge::invoke(&*host, "i18n.nothing", &serde_json::json!({}))
        .expect_err("no such method");
    assert!(refused.message.contains("i18n.nothing"), "{refused}");
    let state = settings::resolved();
    assert_eq!(state[PREFERENCE], "en-XA", "the choice is remembered");

    choose_language(&mut probe, "system");
    let rail = probe.text_under("Rail_general").join(" ");
    assert!(
        rail.contains("General") && !rail.contains('['),
        "back in English: {rail}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn language_switches_preserve_controls_and_update_on_next_frame() {
    use asterune_game_core::instance::{ClassId, InstanceComponent};
    let mut project = scratch_project("i18n-preserve");
    let root = project.document().root();
    let world_root = project
        .document_mut()
        .edit("Populate", |arena| {
            let world_root = arena
                .find_first_child_of_class(root, ClassId::World, false)
                .unwrap();
            for index in 0..80 {
                let id = arena.allocate(
                    ClassId::Folder,
                    format!("Folder{index}"),
                    InstanceComponent::None,
                );
                arena.set_parent(id, Some(world_root))?;
            }
            Ok(world_root)
        })
        .unwrap();
    project.document_mut().set_selection([world_root]);
    let (host, mut probe) = mount_project(project, false);
    let revision = host.project.borrow().document().revision();
    assert!(probe.press(&format!("Twisty_{world_root}"), 4));
    let [sx, sy, sw, sh] = probe.rect("TreeView").unwrap();
    probe.scroll_at((sx + sw / 2.0, sy + sh / 2.0), -3.0, 3);
    let scroll = probe.canvas_position("TreeView").unwrap();
    assert!(
        scroll[1] > 0.0,
        "the explorer must be scrolled for the check"
    );
    assert!(probe.press("SettingsButton", 20));
    assert!(probe.press("Rail_general", 20));
    let names = [
        "SettingsHost",
        "SettingsSearchBox",
        "SettingsBody",
        "SettingsPages",
        "Rail_general",
        "EngineViewport",
        "OutputHost",
        "TreeView",
        "PropertiesHost",
    ];
    let instances: Vec<_> = names
        .iter()
        .map(|name| {
            (
                *name,
                probe
                    .instance_id(name)
                    .unwrap_or_else(|| panic!("missing {name}")),
            )
        })
        .collect();
    let [x, y, w, h] = probe.rect("SettingsSearchBox").unwrap();
    probe.mouse_down((x + w / 2.0, y + h / 2.0), 1);
    probe.mouse_up(1);
    assert_eq!(probe.focused_box().as_deref(), Some("SettingsSearchBox"));
    let idle = std::time::Instant::now();
    probe.step(1);
    eprintln!("idle probe frame in {:?}", idle.elapsed());

    for code in ["en-XA", "de", "fr", "en-XA", "system"] {
        assert!(probe.press("Select_appearance.language", 1));
        let layouts = GuiLayoutStats::peek();
        let start = std::time::Instant::now();
        assert!(
            probe.press(&format!("Option_{code}"), 1),
            "{code}: {:?}",
            probe.logs
        );
        eprintln!(
            "{code}: language switch and one probe frame in {:?}; layout {:?}",
            start.elapsed(),
            GuiLayoutStats::peek().since(layouts)
        );
        assert_eq!(
            probe.focused_box().as_deref(),
            Some("SettingsSearchBox"),
            "{code}: focus survives"
        );
        assert_eq!(
            probe.canvas_position("TreeView"),
            Some(scroll),
            "{code}: scroll survives"
        );
        for (name, id) in &instances {
            assert_eq!(
                probe.instance_id(name),
                Some(*id),
                "{code}: {name} was remounted"
            );
        }
        let text = probe.text_under("Rail_general").join(" ");
        let expected = i18n::current().translate(None, "settings.general.general", &[]);
        assert!(
            text.contains(&expected),
            "{code}: the next frame must be translated: {text}"
        );
        let group = i18n::current().translate(None, "properties.labels.instance", &[]);
        assert!(
            probe.text_under("PropertiesHost").contains(&group),
            "{code}: host-translated properties must update too: {:?}",
            probe.text_under("PropertiesHost")
        );
        assert_eq!(
            host.project.borrow().document().revision(),
            revision,
            "switching language must not announce a document edit"
        );
        assert_eq!(
            host.project
                .borrow()
                .document()
                .selection()
                .collect::<Vec<_>>(),
            vec![world_root]
        );
        assert!(probe.logs.is_empty(), "{code}: {:?}", probe.logs);
    }
}

#[test]
fn language_switches_refresh_cached_rig_and_graph_descriptions() {
    use asterune_engine::HostBridge;
    use serde_json::json;
    let (host, rig) = super::animgraph::with_rig("i18n-panel-readouts");
    host.invoke("rig.addControl", &json!({ "rig": rig, "preset": "head" }))
        .unwrap();
    let (host, mut probe) = mount_host(host, false);
    let revision = host.project.borrow().document().revision();
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 4));
    assert!(probe.press("AnimationView_graph", 4));
    show_panel(&host, &mut probe, "Rig");
    assert!(probe.press("Tab_Rig", 4));
    assert!(probe.press("SettingsButton", 4));
    assert!(probe.press("Rail_general", 4));

    let rig_detail = |host: &super::StudioHost| {
        host.invoke("rig.state", &json!({ "id": rig })).unwrap()["rig"]["controls"][0]["detail"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    for code in ["en-XA", "system"] {
        assert!(probe.press("Select_appearance.language", 1));
        assert!(probe.press(&format!("Option_{code}"), 1));
        if code == "en-XA" {
            assert!(
                probe.text_under("RigPanel").contains(&rig_detail(&host)),
                "the visible rig's cached host text follows the language"
            );
        } else {
            let template = i18n::current().translate(None, "animgraph.labels.locomotion", &[]);
            assert!(
                probe
                    .text_under("GraphNew_locomotion")
                    .iter()
                    .any(|text| text.contains(&template)),
                "the visible graph's cached template follows the language"
            );
        }
        probe.key("Escape", false, false, 1);
        if code == "en-XA" {
            show_panel(&host, &mut probe, "Animation");
            assert!(probe.press("Tab_Animation", 1));
            let template = i18n::current().translate(None, "animgraph.labels.locomotion", &[]);
            assert!(
                probe
                    .text_under("GraphNew_locomotion")
                    .iter()
                    .any(|text| text.contains(&template)),
                "a reopened graph also refreshes its cached host text"
            );
            assert!(probe.press("SettingsButton", 4));
            assert!(probe.press("Rail_general", 4));
        } else {
            show_panel(&host, &mut probe, "Rig");
            assert!(probe.press("Tab_Rig", 1));
            assert!(
                probe.text_under("RigPanel").contains(&rig_detail(&host)),
                "a reopened rig also refreshes its cached host text"
            );
        }
        assert_eq!(host.project.borrow().document().revision(), revision);
        assert!(probe.logs.is_empty(), "{code}: {:?}", probe.logs);
    }
}

#[test]
fn shell_reuses_warmed_languages_and_invalidates_them_on_reload() {
    let lua = mlua::Lua::new();
    let formatter: mlua::Table = lua.load(MESSAGE_FORMAT).eval().unwrap();
    lua.globals().set("MessageFormat", formatter).unwrap();
    lua.load(
        r#"
task = { spawn = function(callback, ...) callback(...) end }
parseCount, ruleCount = 0, 0
-- The module is frozen: count its calls through a table in front of it.
local formatter = MessageFormat
MessageFormat = setmetatable({
	parse = function(...) parseCount += 1; return formatter.parse(...) end,
	compileRules = function(...) ruleCount += 1; return formatter.compileRules(...) end,
}, { __index = formatter })
"#,
    )
    .exec()
    .unwrap();
    let source = include_str!("../../../../../engine/assets/studio/i18n/I18n.astra")
        .replace("require(\"./MessageFormat\")", "MessageFormat")
        .replace(
            "require(\"@studio-internal/host/Transport\")",
            "{ studio = function() return {} end }",
        )
        .replace(
            "require(\"@studio-internal/host/generated/I18nHost\")",
            "{ client = function() return { state = function() return { ok = false, error = { code = \"failed\" } } end } end }",
        )
        .replace("require(\"@asterune/runtime\")", "{}");
    let module: mlua::Table = lua.load(&source).set_name("I18n").eval().unwrap();
    lua.globals().set("I18n", module).unwrap();
    lua.load(r#"
local function state(locale, generation, text)
    return { locale = locale, preference = locale, generation = generation, number = {},
        layers = {{ language = locale, plural = {}, ordinal = {}, contexts = {},
            messages = { ["test.greeting"] = text } }} }
end
local english = state("en", 1, "Hello {name}")
local german = state("de", 1, "Hallo {name}")
assert(I18n.apply(german))
assert(I18n.tr("test.greeting", { name = "Ada" }) == "Hallo Ada")
assert(I18n.apply(english))
local parsed, rules, revision = parseCount, ruleCount, I18n.revision()
assert(not I18n.apply(english))
assert(I18n.revision() == revision)
assert(I18n.apply(german))
assert(I18n.tr("test.greeting", { name = "Ada" }) == "Hallo Ada")
assert(parseCount == parsed and ruleCount == rules, "returning to a language must reuse its caches")
assert(I18n.apply(state("de", 2, "Guten Tag {name}")))
assert(I18n.tr("test.greeting", { name = "Ada" }) == "Guten Tag Ada", "a reload must replace old text")
assert(parseCount > parsed and ruleCount > rules)

local en = { language = "en", messages = { ["test.search"] = "echo room acoustics", ["test.parts"] = "{n, plural, one {# part} other {# parts}}" } }
assert(I18n.apply({ locale = "ru", generation = 3, layers = {
    { language = "ru", plural = { one = "v = 0 and i % 10 = 1 and i % 100 != 11", few = "v = 0 and i % 10 = 2..4 and i % 100 != 12..14", many = "v = 0 and i % 10 = 0 or v = 0 and i % 10 = 5..9 or v = 0 and i % 100 = 11..14" }, messages = { ["test.search"] = "эхо комната акустика" } }, en,
} }))
assert(I18n.tr("test.parts", { n = 21 }) == "21 parts", "English fallback must retain English plural rules")
assert(I18n.keywords("test.search") == "эхо комната акустика echo room acoustics")
assert(I18n.keywords("test.parts") ~= "test.parts", "search must resolve English copy")
"#).set_name("cache and reload").exec().unwrap();
}

#[test]
#[ignore]
fn i18n_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("i18n-capture", true);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping");
        return;
    }
    let shot = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let image = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let path = dir.join(name);
            image.save(&path).expect("save");
            eprintln!("wrote {}", path.display());
        }
    };
    assert!(probe.press("SettingsButton", 20));
    assert!(probe.press("Rail_general", 20));
    shot(&mut probe, "i18n-language-page.png");
    let code = asterune_env::LANGUAGE
        .string()
        .unwrap_or_else(|| "en-XA".to_owned());
    choose_language(&mut probe, &code);
    probe.step(12);
    shot(&mut probe, "i18n-language-page-chosen.png");
    let pages: Vec<String> = probe
        .elements
        .iter()
        .filter_map(|(name, _)| name.strip_prefix("Rail_").map(str::to_owned))
        .collect();
    for page in pages {
        assert!(probe.press(&format!("Rail_{page}"), 20), "{page}");
        probe.step(8);
        shot(&mut probe, &format!("i18n-settings-{page}.png"));
    }
    probe.key("Escape", false, false, 12);
    shot(&mut probe, "i18n-shell.png");
}

fn plain_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_alphabetic())
        .filter(|word| word.len() >= 3 && word.chars().any(|c| !"bmqvxBFMQ".contains(c)))
        .map(str::to_owned)
        .collect()
}

#[test]
#[ignore]
fn pseudo_locale_report() {
    let capture = asterune_env::CAPTURE.os().map(std::path::PathBuf::from);
    let _process = capture
        .as_ref()
        .map(|_| asterune_engine::GpuLease::acquire());
    let (_host, mut probe) = mount("i18n-report", capture.is_some());
    let shot = |probe: &mut ShellProbe, name: &str| {
        let Some(dir) = &capture else { return };
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let image = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            image.save(dir.join(name)).expect("save");
        }
    };
    let mut seen = std::collections::BTreeSet::new();
    let collect =
        |probe: &ShellProbe, seen: &mut std::collections::BTreeSet<String>, place: &str| {
            for (name, _) in &probe.elements {
                let Some(text) = probe.content(name) else {
                    continue;
                };
                if !plain_words(&text).is_empty() && seen.insert(text.clone()) {
                    println!("{place}: {text:?}");
                }
            }
        };
    assert!(probe.press("SettingsButton", 20));
    assert!(probe.press("Rail_general", 20));
    choose_language(&mut probe, "en-XA");
    probe.step(12);
    let pages: Vec<String> = probe
        .elements
        .iter()
        .filter_map(|(name, _)| name.strip_prefix("Rail_").map(str::to_owned))
        .collect();
    for page in pages {
        if probe.press(&format!("Rail_{page}"), 20) {
            probe.step(6);
            collect(&probe, &mut seen, &format!("settings/{page}"));
        }
    }
    probe.key("Escape", false, false, 12);
    collect(&probe, &mut seen, "shell");
    for tab in [
        "Home", "Model", "Terrain", "Animate", "Test", "View", "Script", "Plugins",
    ] {
        if probe.press(&format!("Tab_{tab}"), 12) {
            collect(&probe, &mut seen, &format!("ribbon/{tab}"));
            shot(&mut probe, &format!("pseudo-ribbon-{tab}.png"));
        }
    }
    for panel in [
        "Terrain",
        "Rig",
        "Problems",
        "Find",
        "Profiler",
        "Network",
        "Devices",
        "Debugger",
        "Assets",
        "Animation",
    ] {
        if !probe.holds(&format!("Tab_{panel}")) {
            probe.press("Tab_View", 12);
            let entry = format!("MenuEntry_dock-panel-{}", panel.to_lowercase());
            if !(probe.press("Ribbon_panels", 12) && probe.press(&entry, 20)) {
                println!("panel/{panel}: could not be opened");
                probe.key("Escape", false, false, 6);
                continue;
            }
        }
        if probe.press(&format!("Tab_{panel}"), 20) {
            probe.step(10);
            collect(&probe, &mut seen, &format!("panel/{panel}"));
            shot(&mut probe, &format!("pseudo-panel-{panel}.png"));
        } else {
            println!("panel/{panel}: no tab to show it");
        }
    }
    probe.key("KeyK", true, false, 12);
    collect(&probe, &mut seen, "command bar");
    shot(&mut probe, "pseudo-command-bar.png");
    println!("{} texts with plain words", seen.len());
}
