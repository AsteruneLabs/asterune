use asterune_engine::shell::ShellProbe;

use crate::plugins::{DocumentAccess, Origin, Permissions, Store, store, validate};
use crate::{TestOptions, TestOutcome as Outcome, run_plugin_tests};

const MANIFEST: &str = r#"{
  "name": "@test/counter",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Counter",
    "api": 2,
    "permissions": {
      "document": "write"
    }
  }
}
"#;

const MAIN: &str = r#"
local UI = require("@studio/ui")

return function(plugin)
	local doc = plugin.document
	plugin:command({ id = "make-wall", title = "Make a wall", shortcut = "Ctrl+Alt+W", run = function()
		local edited = doc:edit("Make a wall", function(edit)
			local wall = edit:create("Object", { Recipe = "Block", Name = "Wall", Parent = doc:service("World").value, Geometry = { Size = Vector3.new(8, 4, 1) } })
			edit:select({ wall })
		end)
		assert(edited.ok, tostring(edited.error))
		print("made a wall")
	end })
	plugin:command({ id = "grow", title = "Grow", when = { selection = "single", class = "Object" }, run = function(context)
		local part = context.instances[1]
		local edited = doc:edit("Grow", function(edit)
			edit:set(part, { Geometry = { Size = part.Geometry.Size * 2 } })
		end)
		assert(edited.ok, tostring(edited.error))
	end })
	plugin:command({ id = "explode", title = "Explode", run = function()
		error("kaboom")
	end })
	plugin:dock({
		id = "main",
		title = "Counter",
		render = UI.component(function(self)
			local count = self.state(#doc:query({ name = "Added" }).value)
			self.effect(function()
				local subscriptions = plugin:scope("panel observations")
				assert(doc.changed:subscribe(subscriptions, function()
					count.set(#doc:query({ name = "Added" }).value)
				end).ok)
				return function()
					subscriptions:close()
				end
			end)
			return function()
				return UI.Column({
					UI.Text({ text = `parts: {count.get()}` }),
					UI.Button({ name = "AddPart", label = "Add a part", onClick = function()
						local edited = doc:edit("Add a part", function(edit)
							edit:create("Object", { Recipe = "Block", Name = "Added", Parent = doc:service("World").value })
						end)
						assert(edited.ok, tostring(edited.error))
					end }),
				})
			end
		end),
	})
	plugin:tool({
		id = "stamp",
		title = "Stamp",
		onPress = function(event)
			local edited = doc:edit("Stamp", function(edit)
				edit:create("Object", { Recipe = "Block", Name = "Stamp", Parent = doc:service("World").value, Position = event.position + Vector3.new(0, 1, 0) })
			end)
			assert(edited.ok, tostring(edited.error))
		end,
	})
	plugin:exporter({
		id = "names",
		label = "Part names",
		extensions = { "txt" },
		when = "selection",
		export = function(context)
			local names = {}
			for _, part in context.instances do
				names[#names + 1] = part.Name
			end
			table.sort(names)
			return table.concat(names, "\n"), "names.txt"
		end,
	})
end
"#;

const MATH: &str = r#"
local Math = {}
function Math.double(x: number): number
	return x * 2
end
return Math
"#;

const SPEC: &str = r#"
local T = require("@studio/test")
local Math = require("../editor/Math")

T.describe("Math", function()
	T.it("doubles", function()
		T.expect(Math.double(4)).toBe(8)
		T.expect({ a = 1, b = { 2 } }).toEqual({ a = 1, b = { 2 } })
		T.expect(function() error("nope") end).toThrow("nope")
		T.expect(3).never.toBe(4)
	end)
end)

T.describe("Commands", function()
	T.it("makes a wall and selects it", function()
		T.run("make-wall")
		local selected = T.plugin.selection:get().value
		T.expect(#selected).toBe(1)
		T.expect(selected[1].Name).toBe("Wall")
		T.expect(T.output()).toContain("made a wall")
	end)

	T.it("grows one part, and undo takes it back", function()
		local ok, why = T.available("grow")
		T.expect(ok).toBe(false)
		T.expect(why).toBe("Select one object first")
		local part = T.fixture(function(edit)
			return edit:create("Object", { Recipe = "Block", Name = "Box", Geometry = { Size = Vector3.new(2, 2, 2) } })
		end)
		T.select({ part })
		T.run("grow")
		T.expect(part.Geometry.Size).toBeNear(Vector3.new(4, 4, 4))
		T.undo()
		T.expect(part.Geometry.Size).toBeNear(Vector3.new(2, 2, 2))
	end)

	T.it("starts from a clean place", function()
		T.expect(#T.plugin.document:query({ name = "Box" }).value).toBe(0)
		T.expect(#T.plugin.document:query({ name = "Wall" }).value).toBe(0)
	end)

	T.it("runs from its shortcut", function()
		T.key("Ctrl+Alt+W")
		T.expect(#T.plugin.document:query({ name = "Wall" }).value).toBe(1)
	end)

	T.it("reads an error it expects", function()
		T.expect(function() T.run("explode") end).toThrow("kaboom")
		T.expect(#T.errors()).toBe(0)
	end)
end)

T.describe("Panel", function()
	T.it("counts parts and adds one", function()
		T.expect(T.panel("main")).toContain("parts: 0")
		T.button("AddPart", "main")
		T.waitFor(function()
			return table.find(T.panel("main"), "parts: 1")
		end)
	end)
end)

T.describe("Exporter", function()
	T.it("lists part names", function()
		T.fixture(function(edit)
			edit:select({ edit:create("Object", { Recipe = "Block", Name = "Beta" }), edit:create("Object", { Recipe = "Block", Name = "Alpha" }) })
		end)
		local contents, name = T.export("names")
		T.expect(contents).toBe("Alpha\nBeta")
		T.expect(name).toBe("names.txt")
	end)
end)

T.describe("Failures", function()
	T.it("reports a failed expectation", function()
		T.expect(1 + 1).toBe(3)
	end)
	T.it("reports a plugin error", function()
		T.run("explode")
	end)
	T.skip("is skipped", function() end)
end)
"#;

const TOOL_SPEC: &str = r#"
local T = require("@studio/test")

T.it("stamps where it is clicked", function()
	T.fixture(function(edit)
		edit:create("Object", { Recipe = "Block", Name = "Ground", Physics = "Static", Position = Vector3.new(0, 0, 0), Geometry = { Size = Vector3.new(64, 1, 64) } })
	end)
	T.plugin.viewport:lookAt(Vector3.new(0, 30, 30), Vector3.zero, { instant = true })
	T.step(3)
	T.tool("stamp")
	T.click(Vector3.new(0, 0.5, 0))
	local stamps = T.plugin.document:query({ name = "Stamp" }).value
	T.expect(#stamps).toBe(1)
	T.expect(stamps[1].Position).toBeNear(Vector3.new(0, 1.5, 0), 0.75)
	T.key("Escape")
end)
"#;

fn plugin_folder(tag: &str) -> std::path::PathBuf {
    let dir = asterune_testkit::scratch_path(&format!("plugin-dev-{tag}"));
    for (path, text) in [
        ("package.json", MANIFEST),
        ("editor/init.astra", MAIN),
        ("editor/Math.astra", MATH),
        ("tests/counter.spec.astra", SPEC),
        ("tests/tool.spec.astra", TOOL_SPEC),
    ] {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

#[test]
fn plugin_specs_run_in_studio() {
    let _gpu = asterune_engine::GpuLease::acquire();
    let dir = plugin_folder("specs");
    let report = run_plugin_tests(
        &dir,
        &TestOptions {
            timeout: Some(std::time::Duration::from_secs(120)),
            ..Default::default()
        },
    )
    .expect("the run");
    let _ = std::fs::remove_dir_all(&dir);
    let summary: Vec<String> = report
        .results
        .iter()
        .map(|result| {
            format!(
                "{} {} :: {}",
                result.outcome.name(),
                result.name,
                result.message.clone().unwrap_or_default()
            )
        })
        .collect();
    let summary = summary.join("\n");
    assert!(
        report.fatal.is_none(),
        "fatal {:?}\n{summary}",
        report.fatal
    );
    let outcome = |name: &str| {
        report
            .results
            .iter()
            .find(|result| result.name == name)
            .unwrap_or_else(|| panic!("no result for {name:?} in\n{summary}"))
    };
    for name in [
        "Math › doubles",
        "Commands › makes a wall and selects it",
        "Commands › grows one part, and undo takes it back",
        "Commands › starts from a clean place",
        "Commands › runs from its shortcut",
        "Commands › reads an error it expects",
        "Panel › counts parts and adds one",
        "Exporter › lists part names",
        "stamps where it is clicked",
    ] {
        assert_eq!(outcome(name).outcome, Outcome::Passed, "{name}\n{summary}");
    }
    let failed = outcome("Failures › reports a failed expectation");
    assert_eq!(failed.outcome, Outcome::Failed);
    assert_eq!(
        failed.message.as_deref(),
        Some("tests/counter.spec.astra:76: expected 2 to be 3"),
        "{summary}"
    );
    let raised = outcome("Failures › reports a plugin error");
    assert_eq!(raised.outcome, Outcome::Failed);
    assert!(
        raised
            .message
            .as_deref()
            .unwrap_or_default()
            .starts_with("the command \"explode\" raised an error: editor/init.astra:22: kaboom"),
        "{summary}"
    );
    assert_eq!(outcome("Failures › is skipped").outcome, Outcome::Skipped);
    assert!(
        report.output.iter().any(|line| line == "made a wall"),
        "{:?}",
        report.output
    );

    let dir = plugin_folder("filter");
    let report = run_plugin_tests(
        &dir,
        &TestOptions {
            filter: Some("math".into()),
            timeout: Some(std::time::Duration::from_secs(60)),
            ..Default::default()
        },
    )
    .expect("the filtered run");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(report.results.len(), 1, "{:?}", report.results);
    assert!(report.passed());
}

#[test]
fn plugins_panel_validates_plugin() {
    use super::plugin::{Bench, mount};
    let bench = Bench::new("validate");
    bench.plugin(
        "checked",
        r#"{ "name": "@test/checked", "version": "1.0.0", "asterune": "*", "roles": ["editor"], "editor": { "name": "Checked", "api": 2 } }"#,
        &[
            (
                "editor/init.astra",
                "local Helper = require(\"./Helper\")\nreturn function(plugin)\nend\n",
            ),
            (
                "tests/checked.spec.astra",
                "local T = require(\"@studio/test\")\nT.it(\"runs\", function() end)\n",
            ),
        ],
    );
    let _gpu = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(bench.project(), false);
    probe.step(4);
    probe.press("Tab_Plugins", 6);
    probe.press("Ribbon_plugins-manager", 10);
    assert!(super::plugin::open_plugin(&mut probe, "@test/checked"));
    assert!(probe.press("PluginValidate_@test/checked", 6), "Validate");
    let card = probe.text_under("PluginValidation_@test/checked");
    assert!(
        card.iter().any(|line| line == "1 error, 0 warnings"),
        "{card:?}"
    );
    assert!(
        card.iter()
            .any(|line| line
                == "editor/init.astra:1: Plugin module not found: require(\"./Helper\")"),
        "{card:?}"
    );
    assert!(
        card.iter()
            .any(|line| line.starts_with("1 spec file · asterune-studio plugin test")),
        "{card:?}"
    );
    assert!(probe.press("PluginDismissValidation_@test/checked", 6));
    assert!(!probe.holds("PluginValidation_@test/checked"));
}

#[test]
#[ignore]
fn dev_tools_capture() {
    use super::plugin::{Bench, example, mount, output, wait_for};
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let bench = Bench::new("dev-capture");
    bench.plugin(
        "checked",
        r#"{ "name": "@test/checked", "version": "1.0.0", "asterune": "*", "roles": ["editor"], "editor": { "name": "Checked" } }"#,
        &[
            (
                "editor/init.astra",
                "local Helper = require(\"./Helper\")\nlocal Test = require(\"@studio/test\")\nreturn function(plugin)\n\tplugin:command({ id = \"go\", title = \"Go\", run = function() end })\nend\n",
            ),
            ("editor/Broken.astra", "local x = \nreturn x\n"),
        ],
    );
    bench.plugin(
        "camera",
        r#"{ "name": "@test/camera", "version": "1.0.0", "asterune": "*", "roles": ["editor"], "editor": { "name": "Camera" } }"#,
        &[(
            "editor/init.astra",
            "return function(plugin)\n\ttask.defer(function()\n\t\tplugin.viewport:lookAt(Vector3.new(0, 38, 46), Vector3.new(0, 0, 4), { instant = true })\n\t\tprint(\"aimed\")\n\tend)\nend\n",
        )],
    );
    {
        let mut store = Store::load();
        store.linked.push(example("scatter-brush"));
        let key = store::state_key(Origin::Linked, "@asterune/scatter-brush", None);
        let write = Permissions {
            document: DocumentAccess::Write,
            ..Default::default()
        };
        store.update(&key, |state| state.approved = Some(write.digest()));
        store.save().unwrap();
    }
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), true);
    {
        let mut project = host.project.borrow_mut();
        super::mcp::edit(
            project.document_mut(),
            &serde_json::json!({ "label": "Ground", "operations": [{
                "op": "create", "class": "Object", "recipe": "Block", "physics": "Static", "name": "Meadow",
                "properties": { "Geometry.Size": [90, 1, 90], "Position": [0, -0.5, 0], "Renderable.Color": [96, 140, 82] },
            }] }),
        )
        .unwrap();
    }
    host.announce_document();
    probe.step(6);
    assert!(wait_for(&mut probe, |probe| output(probe).contains("aimed")));
    probe.press_key("KeyB", true, false, true, None, 6);
    assert!(probe.holds("ActivePluginTool"), "the brush is active");
    let hole = probe.rect("EngineViewport").expect("the 3D view");
    let at = |fx: f32, fy: f32| (hole[0] + hole[2] * fx, hole[1] + hole[3] * fy);
    for (from, to) in [((0.3, 0.55), (0.62, 0.6)), ((0.4, 0.7), (0.55, 0.42))] {
        probe.mouse_move(at(from.0, from.1), 2);
        probe.mouse_down(at(from.0, from.1), 2);
        for step in 1..=10 {
            let t = step as f32 / 10.0;
            probe.mouse_move(
                at(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t),
                2,
            );
        }
        probe.mouse_up(3);
    }
    probe.mouse_move(at(0.7, 0.45), 6);
    probe.step(10);
    probe.capture();
    let save = |probe: &mut ShellProbe, name: &str| {
        if let Some(rgba) = probe.rgba.take() {
            let path = dir.join(name);
            image::RgbaImage::from_raw(1600, 900, rgba)
                .expect("rgba")
                .save(&path)
                .unwrap();
            eprintln!("wrote {}", path.display());
        }
    };
    save(&mut probe, "plugins-scatter-brush.png");

    probe.press_key("Escape", false, false, false, None, 4);
    probe.press("Tab_Plugins", 6);
    probe.press("Ribbon_plugins-manager", 10);
    assert!(super::plugin::open_plugin(&mut probe, "@test/checked"));
    assert!(probe.press("PluginValidate_@test/checked", 8));
    probe.step(6);
    probe.capture();
    save(&mut probe, "plugins-validate.png");
    eprintln!("logs: {:?}", probe.logs);
}

#[test]
fn example_plugins_pass_specs() {
    use super::plugin::example;
    let _gpu = asterune_engine::GpuLease::acquire();
    let folders = [
        "align-tools",
        "csv-level",
        "palette",
        "scatter-brush",
        "path-builder",
    ];
    let _ = asterune_luau_lang::api::shared_engine_env();
    let validations: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = folders
            .iter()
            .map(|&folder| scope.spawn(move || (folder, validate::validate(&example(folder)))))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (folder, validation) in validations {
        assert!(
            validation.findings.is_empty(),
            "{folder}: {:#?}",
            validation.findings
        );
    }
    for folder in ["scatter-brush", "path-builder"] {
        let report = run_plugin_tests(
            &example(folder),
            &TestOptions {
                timeout: Some(std::time::Duration::from_secs(120)),
                ..Default::default()
            },
        )
        .expect("the run");
        let failures: Vec<String> = report
            .results
            .iter()
            .filter(|result| result.outcome != Outcome::Passed)
            .map(|result| format!("{} :: {:?}", result.name, result.message))
            .collect();
        assert!(
            report.passed() && failures.is_empty() && !report.results.is_empty(),
            "{folder}: fatal {:?}\n{}",
            report.fatal,
            failures.join("\n")
        );
    }
}

#[test]
fn plugin_feature_keeps_package_jobs_and_commands_scoped() {
    super::tasks::run_feature_spec(include_str!("plugins_feature.astra"), "plugins_feature");
}
