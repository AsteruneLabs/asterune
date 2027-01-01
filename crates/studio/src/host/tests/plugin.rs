use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};
use asterune_game_core::instance::{ClassId, InstanceComponent};

use super::*;
use crate::plugins::{DocumentAccess, Origin, Permissions, Store, git, store};
use crate::settings;
use crate::studio_assets::STUDIO_MAIN;

pub(super) struct Bench {
    pub(super) root: std::path::PathBuf,
    pub(super) settings: std::path::PathBuf,
}

impl Bench {
    pub(super) fn new(tag: &str) -> Self {
        let base = asterune_testkit::scratch_path(&format!("plugin-{tag}"));
        let settings = base.join("config");
        std::fs::create_dir_all(&settings).unwrap();
        settings::pin_for_test(Some(settings.join("studio.json")));
        Self {
            root: base.join("project"),
            settings,
        }
    }

    pub(super) fn plugin(
        &self,
        folder: &str,
        manifest: &str,
        files: &[(&str, &str)],
    ) -> std::path::PathBuf {
        let package = self.root.join("packages/test").join(package_folder(folder));
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("package.json"), manifest).unwrap();
        for (path, source) in files {
            let path = package.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, source).unwrap();
        }
        if self.root.join("asterune.json").is_file() {
            self.use_packages();
        }
        package
    }

    fn use_packages(&self) {
        use asterune_game_core::packages::{self, Dependency, PackageManifest, Source};
        let Ok(entries) = std::fs::read_dir(self.root.join("packages/test")) else {
            return;
        };
        let mut requirements = packages::project_requirements(&self.root).unwrap();
        for entry in entries.flatten() {
            let folder = entry.file_name().to_string_lossy().into_owned();
            let manifest = PackageManifest::read(&entry.path()).unwrap();
            requirements.insert(
                manifest.name,
                Dependency {
                    source: Source::Path(format!("packages/test/{folder}").into()),
                    range: None,
                    off: Vec::new(),
                },
            );
        }
        packages::write_requirements(&self.root, &requirements).unwrap();
        packages::update_project(&self.root, None).unwrap();
    }

    pub(super) fn project(&self) -> StudioProject {
        let project =
            StudioProject::create(&self.root, "Plugin bench").expect("create the project");
        self.use_packages();
        project
    }
}

fn package_folder(folder: &str) -> String {
    folder
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_start_matches('-')
        .to_owned()
}

impl Drop for Bench {
    fn drop(&mut self) {
        settings::pin_for_test(None);
        if let Some(base) = self.settings.parent() {
            let _ = std::fs::remove_dir_all(base);
        }
    }
}

pub(super) fn config() -> ShellConfig {
    ShellConfig {
        title: "Studio test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

pub(super) fn mount(project: StudioProject, capture: bool) -> (Rc<StudioHost>, ShellProbe) {
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe = shell::probe(&config(), bridge, (1600, 900), 12, capture)
        .expect("mount the Studio interface");
    (host, probe)
}

const HELLO: &str = r#"{
  "name": "@test/hello",
  "version": "1.2.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Hello Panel"
  }
}
"#;

const HELLO_MAIN: &str = r#"
local Studio = require("@studio")
local UI = require("@studio/ui")
local Words = require("@self/Words")

return function(plugin: Studio.Plugin)
	local count = 0
	plugin:command({
		id = "greet",
		title = "Say hello",
		icon = "sparkle",
		shortcut = "Ctrl+Alt+H",
		run = function()
			count += 1
			print(`hello #{count}`)
		end,
	})
	plugin:dock({
		id = "main",
		title = "Hello",
		icon = "sparkle",
		side = "right",
		open = true,
		render = UI.component(function(self)
			local clicks = self.state(0)
			return function()
				return UI.Column({
					padding = 12,
					UI.Heading({ text = Words.greeting, detail = `v{plugin.version}` }),
					UI.Text({ text = `clicked {clicks.get()}` }),
					UI.Button({
						label = "Click me",
						kind = "primary",
						onClick = function()
							clicks.set(clicks.get() + 1)
						end,
					}),
				})
			end
		end),
	})
	plugin:ribbon({
		group = "Hello",
		items = {
			{ id = "wave", label = "Wave", icon = "sparkle", run = function() print("waved") end },
		},
	})
end
"#;

const HELLO_WORDS: &str = r#"
return { greeting = "Hello from a plugin" }
"#;

pub(super) fn texts(probe: &ShellProbe, name: &str) -> Vec<String> {
    probe.text_under(name)
}

pub(super) fn logged(probe: &ShellProbe) -> String {
    probe.logs.join("\n")
}

#[test]
fn project_plugin_runs_and_panel_opens() {
    let bench = Bench::new("hello");
    bench.plugin(
        "hello",
        HELLO,
        &[
            ("editor/init.astra", HELLO_MAIN),
            ("editor/Words.astra", HELLO_WORDS),
        ],
    );
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), false);
    probe.step(10);
    eprintln!(
        "list: {}",
        host.invoke("plugins.list", &serde_json::Value::Null)
            .unwrap()
    );
    eprintln!("output: {:?}", texts(&probe, "DockPanel_Output"));
    assert!(probe.logs.is_empty(), "logged: {}", logged(&probe));
    let panel = "DockPanel_plugin:@test/hello/main";
    assert!(
        probe.holds(panel),
        "the plugin's panel opens the first time it runs; elements: {:?}",
        probe
            .elements
            .iter()
            .filter(|(name, _)| name.starts_with("DockPanel_") || name.starts_with("Tab_"))
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>()
    );
    let words = texts(&probe, panel);
    assert!(
        words.iter().any(|word| word == "Hello from a plugin"),
        "the panel draws the plugin's module: {words:?}"
    );
    assert!(words.iter().any(|word| word == "clicked 0"), "{words:?}");
    assert!(probe.press("PluginButton", 4), "the plugin's button");
    probe.step(4);
    let words = texts(&probe, panel);
    assert!(
        words.iter().any(|word| word == "clicked 1"),
        "a click re-renders the plugin's own root: {words:?}"
    );
    assert!(probe.logs.is_empty(), "logged: {}", logged(&probe));
}

const SHOWCASE: &str = r#"{
  "name": "@test/showcase",
  "version": "0.3.0",
  "asterune": "*",
  "description": "Scatter, align and measure parts.",
  "roles": ["editor"],
  "editor": {
    "name": "Level Tools",
    "icon": "class/hammer",
    "permissions": {
      "document": "write"
    }
  }
}
"#;

const SHOWCASE_MAIN: &str = r#"
local Studio = require("@studio")
local UI = require("@studio/ui")

return function(plugin: Studio.Plugin)
	plugin:dock({
		id = "tools",
		title = "Level Tools",
		icon = "class/hammer",
		side = "right",
		open = true,
		render = UI.component(function(self)
			local readSelection = self.selection()
			local spacing = self.setting("spacing", 4)
			local axis = self.state("X")
			local snap = self.state(true)
			local name = self.state("Pillar")
			return function()
				local selection = readSelection()
				local rows = {}
				for _, instance in selection do
					table.insert(rows, UI.InstanceItem({ instance = instance }))
				end
				return UI.Scroll({
					padding = 12,
					gap = 12,
					UI.Heading({ text = "Level Tools", icon = "class/hammer", detail = `{#selection} selected` }),
					UI.Callout({ tone = "info", text = "Select parts in the viewport, then align or space them." }),
					UI.Section({
						title = "Arrange",
						icon = "class/arrows-horizontal",
						UI.Segmented({ value = axis.get(), options = { "X", "Y", "Z" }, onChange = axis.set }),
						UI.Slider({ label = "Spacing", value = spacing.get(), min = 0, max = 16, step = 0.5, unit = "m", onChange = spacing.set }),
						UI.Toggle({ label = "Snap to grid", hint = "Round positions to the grid", value = snap.get(), onChange = snap.set }),
						UI.Row({
							UI.Button({ label = "Align", icon = "class/arrows-in-line-vertical", kind = "primary", grow = true, onClick = function() end }),
							UI.Button({ label = "Space", icon = "class/arrows-horizontal", grow = true, onClick = function() end }),
						}),
					}),
					UI.Section({
						title = "Make",
						icon = "plus",
						UI.TextField({ label = "Name", value = name.get(), onChange = name.set }),
						UI.NumberField({ label = "Count", value = 6, min = 1, max = 64, onChange = function() end }),
						UI.Select({ label = "Shape", value = "Block", options = { "Block", "Cylinder", "Ball" }, onChange = function() end }),
						UI.Vector3Field({ label = "Size", value = Vector3.new(2, 8, 2), onChange = function() end }),
					}),
					UI.Section({
						title = "Selection",
						icon = "cursor",
						if #rows > 0 then UI.Card(rows) else UI.Text({ text = "Nothing selected", tone = "muted", size = "caption" }),
						UI.Row({
							UI.Badge({ text = "3 warnings", tone = "warning" }),
							UI.Badge({ text = "ready", tone = "success" }),
							UI.Spacer({}),
							UI.IconButton({ icon = "trash", hint = "Clear" , onClick = function() end }),
						}),
					}),
				})
			end
		end),
	})
	plugin:ribbon({
		group = "Level Tools",
		items = {
			{ label = "Align", icon = "class/arrows-in-line-vertical", run = function() end },
			{ label = "Scatter", icon = "class/dots-nine", size = "small", run = function() end },
			{ label = "Measure", icon = "class/ruler", size = "small", run = function() end },
		},
	})
	plugin:command({ id = "align", title = "Align selection", icon = "class/arrows-in-line-vertical", run = function() end })
	plugin:gizmo({
		id = "origin",
		draw = function(draw)
			draw:box(Transform.new(0, 4, 0), Vector3.new(8, 8, 8), { color = Color.fromRGB(255, 196, 64), thickness = 2 })
			draw:arrow(Vector3.new(0, 0, 0), Vector3.new(10, 0, 0), { color = Color.fromRGB(255, 90, 90) })
			draw:circle(Vector3.new(0, 0.1, 0), Vector3.new(0, 1, 0), 12, { color = Color.fromRGB(120, 200, 255) })
			draw:label(Vector3.new(0, 9, 0), "Spawn zone", {})
			draw:handle("lift", { position = Vector3.new(0, 8, 0), axis = Vector3.new(0, 1, 0), color = Color.fromRGB(120, 255, 160) })
		end,
	})
	plugin:notify("Level Tools is ready", { tone = "success" })
end
"#;

const BROKEN: &str = r#"{
  "name": "@test/broken",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Broken Thing"
  }
}
"#;

const BROKEN_MAIN: &str = r#"
return function(plugin)
	local missing = nil
	return missing.field
end
"#;

const ASKING: &str = r#"{
  "name": "@acme/codegen",
  "version": "2.0.1",
  "asterune": "*",
  "description": "Writes the remote and event boilerplate for you.",
  "roles": ["editor"],
  "editor": {
    "name": "Code Generator",
    "permissions": {
      "document": "write",
      "scripts": true
    }
  }
}
"#;

#[test]
#[ignore]
fn plugin_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the plugin captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let bench = Bench::new("capture");
    bench.plugin(
        "showcase",
        SHOWCASE,
        &[("editor/init.astra", SHOWCASE_MAIN)],
    );
    bench.plugin(
        "hello",
        HELLO,
        &[
            ("editor/init.astra", HELLO_MAIN),
            ("editor/Words.astra", HELLO_WORDS),
        ],
    );
    bench.plugin("broken", BROKEN, &[("editor/init.astra", BROKEN_MAIN)]);
    bench.plugin(
        "codegen",
        ASKING,
        &[("editor/init.astra", "return function() end")],
    );
    let project = bench.project();
    let key = store::state_key(Origin::Project, "@test/showcase", Some(&bench.root));
    let mut store = Store::load();
    store.update(&key, |state| {
        state.approved = Some(
            Permissions {
                document: DocumentAccess::Write,
                ..Default::default()
            }
            .digest(),
        )
    });
    store.save().unwrap();
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(project, true);
    probe.step(20);
    let shoot = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };
    shoot(&mut probe, "plugins-00-docks.png");
    probe.press("Tab_Plugins", 6);
    shoot(&mut probe, "plugins-01-ribbon.png");
    probe.press("Ribbon_plugins-manager", 10);
    probe.step(10);
    shoot(&mut probe, "plugins-02-manager.png");
    assert!(open_plugin(&mut probe, "@test/showcase"));
    shoot(&mut probe, "plugins-03-details.png");
    assert!(open_plugin(&mut probe, "@test/broken"));
    shoot(&mut probe, "plugins-04-failed.png");
    probe.press("Ribbon_plugins-new", 8);
    shoot(&mut probe, "plugins-05-new-form.png");
    eprintln!(
        "form: {:?}",
        probe
            .elements
            .iter()
            .filter(|(n, _)| n.contains("NewPlugin") || n.contains("PackagesWindow"))
            .collect::<Vec<_>>()
    );
    probe.press("Ribbon_plugins-install", 8);
    shoot(&mut probe, "plugins-06-install-form.png");
    probe.key("Escape", false, false, 10);
    assert!(!probe.holds("PackagesWindow"), "the Packages window closed");
    for _ in 0..3 {
        let _ = host.invoke(
            "document.command",
            &serde_json::json!({ "command": { "command": "insertObject",  } }),
        );
    }
    probe.step(4);
    probe.press("Tab_plugin:@test/showcase/tools", 10);
    probe.step(10);
    shoot(&mut probe, "plugins-07-level-tools.png");
    eprintln!("logs: {:?}", probe.logs);
}

pub(super) fn open_plugin(probe: &mut ShellProbe, id: &str) -> bool {
    let row = probe
        .elements
        .iter()
        .map(|(name, _)| name.clone())
        .find(|name| name.starts_with("PluginRow_") && name.contains(id));
    row.is_some_and(|row| probe.press(&row, 6))
}

pub(super) fn output(probe: &ShellProbe) -> String {
    let mut plain = String::new();
    for line in texts(probe, "DockPanel_Output") {
        let mut inside = false;
        for c in line.chars() {
            match c {
                '<' => inside = true,
                '>' if inside => inside = false,
                c if !inside => plain.push(c),
                _ => {}
            }
        }
        plain.push('\n');
    }
    plain
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

pub(super) fn wait_for(probe: &mut ShellProbe, mut test: impl FnMut(&ShellProbe) -> bool) -> bool {
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(3) {
        if test(probe) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(60));
        probe.step(2);
    }
    test(probe)
}

const PANEL: &str = "DockPanel_plugin:@test/hello/main";

#[test]
fn plugin_save_triggers_hot_reload() {
    let bench = Bench::new("reload");
    let dir = bench.plugin(
        "hello",
        HELLO,
        &[
            ("editor/init.astra", HELLO_MAIN),
            ("editor/Words.astra", HELLO_WORDS),
        ],
    );
    let _gpu = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(bench.project(), false);
    probe.step(6);
    let before = probe.rect(PANEL).expect("the panel");
    std::fs::write(
        dir.join("editor/Words.astra"),
        "return { greeting = \"Saved and reloaded at once\" }\n",
    )
    .unwrap();
    assert!(
        wait_for(&mut probe, |probe| texts(probe, PANEL)
            .iter()
            .any(|word| word == "Saved and reloaded at once")),
        "the panel shows the new module: {:?}",
        texts(&probe, PANEL)
    );
    assert_eq!(
        probe.rect(PANEL),
        Some(before),
        "the panel stays where it was"
    );
    assert!(probe.logs.is_empty(), "logged: {}", logged(&probe));
}

#[test]
fn plugin_shortcuts_and_ribbon_buttons_dispatch_commands() {
    let bench = Bench::new("commands");
    bench.plugin(
        "hello",
        HELLO,
        &[
            ("editor/init.astra", HELLO_MAIN),
            ("editor/Words.astra", HELLO_WORDS),
        ],
    );
    let _gpu = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(bench.project(), false);
    probe.step(4);
    probe.press_key("KeyH", true, false, true, None, 4);
    probe.press_key("KeyH", true, false, true, None, 4);
    assert!(
        wait_for(&mut probe, |probe| output(probe).contains("hello #2")),
        "the shortcut ran the command twice: {}",
        output(&probe)
    );
    assert!(probe.press("Tab_Plugins", 4), "the Plugins tab");
    assert!(
        probe.press("Ribbon_plugin-test-hello-wave", 4),
        "the plugin's ribbon button: {:?}",
        probe
            .elements
            .iter()
            .filter(|(name, _)| name.starts_with("Ribbon_"))
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>()
    );
    assert!(
        wait_for(&mut probe, |probe| output(probe).contains("waved")),
        "{}",
        output(&probe)
    );
    assert!(probe.logs.is_empty(), "logged: {}", logged(&probe));
}

const BUILDER: &str = r#"{
  "name": "@test/builder",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Builder",
    "permissions": {
      "document": "write"
    }
  }
}
"#;

const BUILDER_MAIN: &str = r#"
return function(plugin)
	plugin:command({
		id = "build",
		title = "Build a row",
		shortcut = "Ctrl+Alt+B",
		run = function()
			local row = plugin.document:edit("Build a row", function(edit)
				local folder = edit:create("Folder", { Name = "Row", Parent = plugin.document:service("World").value })
				local parts = {}
				for index = 1, 3 do
					parts[index] = edit:create("Object", { Recipe = "Block", Name = `Post{index}`, Parent = folder, Physics = "Static", Position = Vector3.new(index * 4, 2, 0), Geometry = { Size = Vector3.new(1, 4, 1) }, Renderable = { Color = Color.fromRGB(200, 80, 40) } })
				end
				edit:select(parts)
				return { folder = folder, parts = parts }
			end)
			assert(row.ok, tostring(row.error))
			local folder, parts = row.value.folder, row.value.parts
			print(`made {folder.Name} with {#folder:GetChildren()} posts`)
			print(`post 2 at {parts[2].Position.X}`)
			local selected = plugin.selection:get().value
			print(`selected {#selected}, first {selected[1].Name}`)
			local edited = plugin.document:edit("Raise", function(edit)
				edit:set(parts[3], { Position = parts[3].Position + Vector3.new(0, 10, 0) })
			end)
			-- References survive the rebuild an edit makes.
			assert(edited.ok, tostring(edited.error))
			print(`post 3 now at {parts[3].Position.Y}, color {math.floor(parts[3].Renderable.Color.R * 255 + 0.5)}`)
			print(`isa {tostring(parts[1]:IsA("Object"))} {tostring(folder:IsA("Object"))}`)
			local ok, why = pcall(function()
				parts[1].Name = "Nope"
			end)
			print(`direct set refused {tostring(not ok)}`)
			print(why)
		end,
	})
	plugin:command({
		id = "nudge",
		title = "Nudge",
		shortcut = "Ctrl+Alt+D",
		run = function()
			local post = plugin.document:find("World.Row.Post1").value
			for _ = 1, 3 do
				local edited = plugin.document:edit("Nudge", function(edit)
					edit:set(post, { Position = post.Position + Vector3.new(0, 1, 0) })
					edit:setAttribute(post, "Nudges", (post:GetAttribute("Nudges") or 0) + 1)
					edit:setAttribute(post, "Tint", Color.fromRGB(10, 20, 30))
				end, { merge = true })
				assert(edited.ok, tostring(edited.error))
			end
			local tint = post:GetAttribute("Tint")
			print(`nudged to {post.Position.Y}, {post:GetAttribute("Nudges")} nudges, tint {math.floor(tint.G * 255 + 0.5)}`)
		end,
	})
	plugin:command({
		id = "bad",
		title = "Bad edit",
		shortcut = "Ctrl+Alt+N",
		run = function()
			local refused = plugin.document:edit("Bad", function(edit)
				edit:create("Object", { Recipe = "Block", Name = "Kept?", Parent = plugin.document:service("World").value })
				edit:create("Object", { Recipe = "Block", NoSuchProperty = 4 })
			end)
			assert(not refused.ok and refused.error.kind == "refused")
			print(`bad edit failed true: {refused.error.message}`)
			print(`kept {#plugin.document:query({ name = "Kept?" }).value}`)
		end,
	})
end
"#;

pub(super) fn approve(bench: &Bench, id: &str, permissions: Permissions) {
    let key = store::state_key(Origin::Project, id, Some(&bench.root));
    let mut store = Store::load();
    store.update(&key, |state| state.approved = Some(permissions.digest()));
    store.save().unwrap();
}

pub(super) fn names(host: &StudioHost) -> Vec<String> {
    let project = host.project.borrow();
    project
        .document()
        .arena()
        .iter()
        .map(|node| node.name.clone())
        .collect()
}

#[test]
fn plugin_edits_scene_in_one_undo_step() {
    let bench = Bench::new("builder");
    bench.plugin("builder", BUILDER, &[("editor/init.astra", BUILDER_MAIN)]);
    let project = bench.project();
    approve(
        &bench,
        "@test/builder",
        Permissions {
            document: DocumentAccess::Write,
            ..Default::default()
        },
    );
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(project, false);
    probe.step(4);
    probe.press_key("KeyB", true, false, true, None, 6);
    assert!(
        wait_for(&mut probe, |probe| output(probe)
            .contains("direct set refused")),
        "{}",
        output(&probe)
    );
    let text = output(&probe);
    for line in [
        "made Row with 3 posts",
        "post 2 at 8",
        "selected 3, first Post1",
        "post 3 now at 12, color 200",
        "isa true false",
        "direct set refused true",
        "plugin.document:edit",
    ] {
        assert!(text.contains(line), "missing {line:?} in:\n{text}");
    }
    let made = names(&host);
    assert!(made.iter().any(|name| name == "Row") && made.iter().any(|name| name == "Post3"));
    let label = host
        .project
        .borrow()
        .document()
        .undo_label()
        .map(str::to_owned);
    assert_eq!(
        label.as_deref(),
        Some("Raise (Builder)"),
        "undo names the plugin"
    );
    probe.press_key("KeyD", true, false, true, None, 6);
    assert!(
        wait_for(&mut probe, |probe| output(probe).contains("nudged to")),
        "{}",
        output(&probe)
    );
    assert!(
        output(&probe).contains("nudged to 5, 3 nudges, tint 20"),
        "{}",
        output(&probe)
    );
    host.invoke(
        "document.command",
        &serde_json::json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
    let label = host
        .project
        .borrow()
        .document()
        .undo_label()
        .map(str::to_owned);
    assert_eq!(
        label.as_deref(),
        Some("Raise (Builder)"),
        "three merged nudges are one undo step"
    );
    for _ in 0..2 {
        host.invoke(
            "document.command",
            &serde_json::json!({ "command": { "command": "undo" } }),
        )
        .unwrap();
    }
    assert!(
        !names(&host).iter().any(|name| name == "Row"),
        "two undos take it all back"
    );

    probe.press_key("KeyN", true, false, true, None, 6);
    assert!(
        wait_for(&mut probe, |probe| output(probe).contains("kept ")),
        "{}",
        output(&probe)
    );
    let text = output(&probe);
    assert!(text.contains("bad edit failed true"), "{text}");
    assert!(
        text.contains("NoSuchProperty"),
        "the error names the property: {text}"
    );
    assert!(
        text.contains("kept 0"),
        "a failed edit changes nothing: {text}"
    );
    assert!(probe.logs.is_empty(), "logged: {}", logged(&probe));
}

const NOSY: &str = r#"{
  "name": "@test/nosy",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Nosy"
  }
}
"#;

const NOSY_MAIN: &str = r#"
return function(plugin)
	local function try(label, fn)
		local ok, why = pcall(fn)
		print(`{label}: {if ok then "allowed" else "refused"} | {tostring(why)}`)
	end
	try("game", function() return game.Name end)
	try("studiohost", function() return StudioHost.call("project.save") end)
	try("getfenv", function() return getfenv(1) end)
	try("loadstring", function() return loadstring("return 1") end)
	try("outside", function() return require("../../../outside") end)
	try("bare", function() return require("Util") end)
	local denied = plugin.document:service("World")
	assert(not denied.ok and denied.error.kind == "refused")
	print(`document: refused | {denied.error.message}`)
	try("monkeypatch", function() plugin.document = nil end)
	try("library", function() string.upper = nil end)
	try("debug", function() return debug.getinfo end)
	local UI = require("@studio/ui")
	try("tokens", function() UI.tokens.color.accent = Color.new(1, 0, 0) end)
	try("symbols", function() UI.Ref.token = "Children" end)
	try("forged", function()
		plugin:ribbon({ group = "Forged", items = { { __command = { run = function() end } } } })
	end)
	plugin:dock({
		id = "main",
		title = "Nosy",
		open = true,
		render = function()
			return UI.Column({
				UI.e("Frame", {
					[UI.Ref] = function(frame)
						if frame then
							try("parent", function() return frame.Parent end)
							try("signal", function() return frame.ChildAdded end)
							print(`view {frame.ClassName} {typeof(frame.AbsoluteSize)}`)
						end
					end,
				}),
				UI.e("Script", {}),
				{ type = function() print("forged element drawn") end, props = {}, children = {} },
			})
		end,
	})
	print(`typeof ok {typeof(Vector3.new())}`)
end
"#;

#[test]
fn plugin_sandbox_isolates_state() {
    let bench = Bench::new("nosy");
    bench.plugin("nosy", NOSY, &[("editor/init.astra", NOSY_MAIN)]);
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), false);
    assert!(
        wait_for(&mut probe, |probe| {
            let text = output(probe);
            text.contains("typeof ok") && text.contains("view Frame")
        }),
        "{}",
        output(&probe)
    );
    let text = output(&probe);
    for (label, why) in [
        ("game", "plugin.document"),
        ("studiohost", "StudioHost is private"),
        ("getfenv", "not available"),
        ("loadstring", "cannot compile code at runtime"),
        ("outside", "outside the plugin"),
        ("bare", "start the path"),
        ("document", "add \"document\": \"read\""),
        ("monkeypatch", "readonly"),
        ("library", "readonly"),
        ("tokens", "cannot be changed"),
        ("symbols", "readonly"),
        ("forged", "needs a label and a run function"),
        ("parent", "unavailable to plugins"),
        ("signal", "unavailable to plugins"),
    ] {
        let line = text
            .lines()
            .find(|line| line.starts_with(&format!("{label}:")))
            .unwrap_or_else(|| panic!("no line for {label} in:\n{text}"));
        assert!(line.contains("refused"), "{line}");
        assert!(
            line.to_lowercase().contains(&why.to_lowercase()),
            "{label}: {line}"
        );
    }
    assert!(
        text.contains("debug: allowed | nil"),
        "debug has only the safe parts: {text}"
    );
    assert!(
        text.contains("view Frame Vector2"),
        "a ref hands back a view that reads properties: {text}"
    );
    assert!(
        !text.contains("forged element drawn"),
        "a table shaped like an element is not drawn: {text}"
    );
    let panel = "DockPanel_plugin:@test/nosy/main";
    assert!(
        texts(&probe, panel)
            .iter()
            .any(|text| text.contains("UI.e cannot create Script")),
        "a class that runs code is refused in place: {:?}",
        texts(&probe, panel)
    );
    assert!(
        !host.project.borrow().document().is_dirty(),
        "nothing reached the place"
    );
    assert!(probe.logs.is_empty(), "logged: {}", logged(&probe));
}

const ASKS_READ: &str = r#"{
  "name": "@test/reader",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Reader",
    "permissions": {
      "document": "read"
    }
  }
}
"#;

const READER_MAIN: &str = r#"
local UI = require("@studio/ui")
return function(plugin)
	plugin:dock({
		id = "main",
		title = "Reader",
		open = true,
		render = function()
			return UI.Text({ text = `world has {#plugin.document:service("World").value:GetChildren()} children` })
		end,
	})
end
"#;

#[test]
fn plugin_start_requires_approval() {
    let bench = Bench::new("approval");
    bench.plugin("reader", ASKS_READ, &[("editor/init.astra", READER_MAIN)]);
    let _gpu = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(bench.project(), false);
    probe.step(4);
    let panel = "DockPanel_plugin:@test/reader/main";
    assert!(!probe.holds(panel), "nothing runs before approval");
    probe.press("Tab_Plugins", 4);
    assert!(
        probe.press("Ribbon_plugins-manager", 6),
        "the Plugins panel opens"
    );
    assert!(probe.holds("Approve_@test/reader"), "the approval card");
    let rows = texts(&probe, "Approve_@test/reader");
    assert!(
        rows.iter().any(|row| row == "Read scene"),
        "it says what it asks for: {rows:?}"
    );
    assert!(probe.press("PluginAllow_@test/reader", 8));
    assert!(
        wait_for(&mut probe, |probe| probe.holds(panel)),
        "the plugin runs once allowed"
    );
    assert!(!probe.holds("Approve_@test/reader"), "the card goes");
    assert!(
        texts(&probe, panel)
            .iter()
            .any(|text| text.starts_with("world has")),
        "{:?}",
        texts(&probe, panel)
    );
    assert!(probe.logs.is_empty(), "logged: {}", logged(&probe));
}

const FRAGILE: &str = r#"{
  "name": "@test/fragile",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Fragile"
  }
}
"#;

const FRAGILE_MAIN: &str = r#"
local UI = require("@studio/ui")
local function Broken()
	error("this widget is broken")
end
return function(plugin)
	plugin:dock({
		id = "main",
		title = "Fragile",
		open = true,
		render = function()
			return UI.Column({
				UI.Text({ text = "still here" }),
				UI.e(Broken, {}),
			})
		end,
	})
end
"#;

#[test]
fn component_failure_displays_inline_error() {
    let bench = Bench::new("fragile");
    bench.plugin("fragile", FRAGILE, &[("editor/init.astra", FRAGILE_MAIN)]);
    let _gpu = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(bench.project(), false);
    probe.step(6);
    let panel = "DockPanel_plugin:@test/fragile/main";
    let words = texts(&probe, panel);
    assert!(words.iter().any(|word| word == "still here"), "{words:?}");
    assert!(
        words
            .iter()
            .any(|word| word.contains("this widget is broken")),
        "the error shows where the component was: {words:?}"
    );
    assert!(
        output(&probe).contains("this widget is broken"),
        "and in Output"
    );
    assert!(
        probe.logs.is_empty(),
        "Studio itself logged nothing: {}",
        logged(&probe)
    );
}

const RUNAWAY: &str = r#"{
  "name": "@test/runaway",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Runaway"
  }
}
"#;

#[test]
fn plugin_timeout_interrupts_infinite_loop() {
    let bench = Bench::new("runaway");
    bench.plugin(
        "runaway",
        RUNAWAY,
        &[(
            "editor/init.astra",
            "return function() while true do end end",
        )],
    );
    bench.plugin(
        "hello",
        HELLO,
        &[
            ("editor/init.astra", HELLO_MAIN),
            ("editor/Words.astra", HELLO_WORDS),
        ],
    );
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), false);
    probe.step(4);
    assert!(probe.holds(PANEL), "the other plugin still runs");
    let list = host
        .invoke("plugins.list", &serde_json::Value::Null)
        .unwrap();
    let runaway = list["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "@test/runaway")
        .unwrap();
    let id = runaway["id"].as_str().unwrap();
    assert!(!host.plugin_is_running(id), "{runaway}");
    assert!(output(&probe).contains("timeout"), "{}", output(&probe));
}

const GIZMO: &str = r#"{
  "name": "@test/gizmo",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Gizmo"
  }
}
"#;

const GIZMO_MAIN: &str = r#"
return function(plugin)
	local height = 4
	plugin:gizmo({
		id = "lift",
		draw = function(draw)
			draw:line(Vector3.new(0, 0, 0), Vector3.new(0, height, 0))
			draw:handle("top", {
				position = Vector3.new(0, height, 0),
				axis = Vector3.new(0, 1, 0),
				onDrag = function(event)
					height = event.position.Y
				end,
				onRelease = function(event)
					print(`released {event.position.Y > event.start.Y}`)
				end,
			})
		end,
	})
end
"#;

#[test]
fn gizmo_handle_drags_along_axis() {
    let bench = Bench::new("gizmo");
    bench.plugin("gizmo", GIZMO, &[("editor/init.astra", GIZMO_MAIN)]);
    let _gpu = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(bench.project(), false);
    probe.step(6);
    let name = "PluginGizmoHandle_@test/gizmo/lift/top";
    let handle = probe.rect(name).unwrap_or_else(|| {
        panic!(
            "the handle is drawn: {:?}",
            probe
                .elements
                .iter()
                .filter(|(name, _)| name.starts_with("PluginGizmo"))
                .collect::<Vec<_>>()
        )
    });
    let line = probe.rect("PluginGizmoLine").expect("the line");
    let (x, y) = (handle[0] + handle[2] / 2.0, handle[1] + handle[3] / 2.0);
    probe.mouse_down((x, y), 2);
    for step in 1..=6 {
        probe.mouse_move((x, y - step as f32 * 10.0), 2);
    }
    probe.mouse_up(4);
    assert!(
        wait_for(&mut probe, |probe| output(probe).contains("released true")),
        "{}",
        output(&probe)
    );
    let moved = probe.rect(name).expect("the handle");
    assert!(
        moved[1] < handle[1] - 20.0,
        "the handle followed: {handle:?} → {moved:?}"
    );
    let grown = probe.rect("PluginGizmoLine").expect("the line");
    assert!(
        grown[3] > line[3] || grown[2] > line[2],
        "the line grew with it"
    );
    assert!(probe.logs.is_empty(), "logged: {}", logged(&probe));
}

const IMPORTER: &str = r#"{
  "name": "@test/csv",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "CSV Importer",
    "permissions": {
      "document": "write"
    }
  }
}
"#;

const IMPORTER_MAIN: &str = r#"
return function(plugin)
	plugin:importer({
		id = "csv",
		label = "Posts from CSV",
		extensions = { "csv" },
		import = function(file, context)
			local edited = plugin.document:edit(`Import {file.name}`, function(edit)
				for line in string.gmatch(file.contents, "[^\n]+") do
					local name, x = string.match(line, "^(%w+),(%-?%d+)$")
					if name then
						edit:create("Object", { Recipe = "Block", Name = name, Position = Vector3.new(tonumber(x), 2, 0) })
					end
				end
			end)
			assert(edited.ok, tostring(edited.error))
			print(`imported {file.name} ({file.size} bytes)`)
		end,
	})
end
"#;

#[test]
fn plugin_import_creates_instances_from_file() {
    let bench = Bench::new("importer");
    bench.plugin("csv", IMPORTER, &[("editor/init.astra", IMPORTER_MAIN)]);
    let project = bench.project();
    approve(
        &bench,
        "@test/csv",
        Permissions {
            document: DocumentAccess::Write,
            ..Default::default()
        },
    );
    let file = bench.root.join("posts.csv");
    std::fs::write(&file, "Alpha,4\nBeta,-8\n").unwrap();
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(project, false);
    probe.step(4);
    *host.model_import.next_choice.borrow_mut() = Some(vec![file]);
    assert!(probe.press("Ribbon_import", 4), "Import");
    assert!(
        wait_for(&mut probe, |probe| probe.holds("ImportPlainPanel")),
        "the plugin's file is a row of the Import dialog"
    );
    assert!(
        probe
            .text_under("ImportPlainPanel")
            .iter()
            .any(|text| text.contains("CSV")),
        "naming the importer that reads it: {:?}",
        probe.text_under("ImportPlainPanel")
    );
    assert!(probe.press("ImportConfirm", 6), "and Import hands it over");
    assert!(
        wait_for(&mut probe, |probe| output(probe)
            .contains("imported posts.csv (16 bytes)")),
        "{}",
        output(&probe)
    );
    let made = names(&host);
    assert!(made.iter().any(|name| name == "Alpha") && made.iter().any(|name| name == "Beta"));
    assert!(probe.logs.is_empty(), "logged: {}", logged(&probe));
}

const EDITOR: &str = r#"{
  "name": "@test/editor",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Name Badge",
    "permissions": {
      "document": "write"
    }
  }
}
"#;

const EDITOR_MAIN: &str = r#"
local UI = require("@studio/ui")
return function(plugin)
	plugin:propertyEditor({
		id = "name",
		match = { className = "Object", property = "Name" },
		render = function(props)
			return UI.Row({
				UI.Badge({ text = `name: {props.value}`, tone = "accent" }),
				UI.Button({ name = "ShoutName", label = "Shout", onClick = function()
					props.set(string.upper(props.value))
				end }),
			})
		end,
	})
end
"#;

#[test]
fn property_editor_draws_and_changes_matching_rows() {
    let bench = Bench::new("editor");
    bench.plugin("editor", EDITOR, &[("editor/init.astra", EDITOR_MAIN)]);
    let project = bench.project();
    approve(
        &bench,
        "@test/editor",
        Permissions {
            document: DocumentAccess::Write,
            ..Default::default()
        },
    );
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(project, false);
    probe.step(2);
    host.invoke(
        "document.command",
        &serde_json::json!({ "command": { "command": "insertObject",  } }),
    )
    .unwrap();
    probe.step(8);
    assert!(probe.press("Group_Instance", 6));
    let row = "Property_Name";
    assert!(
        wait_for(&mut probe, |probe| texts(probe, row)
            .iter()
            .any(|text| text == "name: Block")),
        "the plugin draws the Name row: {:?}",
        texts(&probe, row)
    );
    assert!(probe.press("ShoutName", 6));
    assert!(
        wait_for(&mut probe, |_| names(&host)
            .iter()
            .any(|name| name == "BLOCK")),
        "set changes the property: {:?}",
        names(&host)
    );
    assert!(
        wait_for(&mut probe, |probe| texts(probe, row)
            .iter()
            .any(|text| text == "name: BLOCK")),
        "and the row shows it: {:?}",
        texts(&probe, row)
    );
    assert!(probe.logs.is_empty(), "logged: {}", logged(&probe));
}

pub(super) fn example(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../engine/dev/plugins")
        .join(name)
        .canonicalize()
        .map(asterune_fs::path::simplified)
        .expect("the example plugin")
}

fn link_examples() {
    let mut store = Store::load();
    let write = Permissions {
        document: DocumentAccess::Write,
        ..Default::default()
    };
    for (folder, id) in [
        ("align-tools", "@asterune/align-tools"),
        ("csv-level", "@asterune/csv-level"),
        ("palette", "@asterune/palette"),
    ] {
        store.linked.push(example(folder));
        let key = store::state_key(Origin::Linked, id, None);
        store.update(&key, |state| state.approved = Some(write.digest()));
    }
    store.save().unwrap();
}

fn position_x(host: &StudioHost, name: &str) -> f32 {
    let project = host.project.borrow();
    let arena = project.document().arena();
    let node = arena
        .iter()
        .find(|node| node.name == name)
        .unwrap_or_else(|| panic!("no {name}"));
    match &node.component {
        InstanceComponent::Object(part) => part.frame.position.x,
        _ => panic!("{name} is not a part"),
    }
}

#[test]
fn example_plugins_complete_jobs() {
    let bench = Bench::new("examples");
    link_examples();
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), false);
    probe.step(4);
    let list = host
        .invoke("plugins.list", &serde_json::Value::Null)
        .unwrap();
    for entry in list["plugins"].as_array().unwrap() {
        let id = entry["id"].as_str().unwrap();
        assert!(host.plugin_is_running(id), "{entry}");
    }

    host.invoke(
        "document.command",
        &serde_json::json!({ "command": { "command": "insertObject",  } }),
    )
    .unwrap();
    let edits: Vec<serde_json::Value> = (1..=3)
        .map(|index| {
            serde_json::json!({
                "op": "create",
                "class": "Object",
                "recipe": "Block",
                "physics": "Static",
                "name": format!("Crate{index}"),
                "properties": { "Geometry.Size": [4, 4, 4], "Position": [index as f64 * 0.5, 2, 0] },
                "key": format!("c{index}"),
            })
        })
        .collect();
    let made = {
        let mut project = host.project.borrow_mut();
        super::mcp::edit(
            project.document_mut(),
            &serde_json::json!({ "label": "Crates", "operations": edits }),
        )
        .unwrap()
    };
    host.announce_document();
    let ids: Vec<u64> = made["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|operation| operation["id"].as_u64().unwrap())
        .collect();
    host.invoke("document.select", &serde_json::json!({ "ids": ids }))
        .unwrap();
    probe.step(6);
    assert!(
        probe.holds("PluginGizmoHandle_@asterune/align-tools/bounds/gap"),
        "the gizmo shows for a selection of parts"
    );
    probe.press_key("KeyS", true, false, true, None, 6);
    assert!(
        wait_for(&mut probe, |_| {
            let xs = [
                position_x(&host, "Crate1"),
                position_x(&host, "Crate2"),
                position_x(&host, "Crate3"),
            ];
            (xs[1] - xs[0] - 6.0).abs() < 0.01 && (xs[2] - xs[1] - 6.0).abs() < 0.01
        }),
        "spaced 2 m apart: {} {} {}\n{}",
        position_x(&host, "Crate1"),
        position_x(&host, "Crate2"),
        position_x(&host, "Crate3"),
        output(&probe)
    );

    let file = bench.root.join("arena.csv");
    std::fs::write(
        &file,
        "name,x,y,z,width,height,depth,colour\nFloor,0,0,0,32,1,32,#4a5a3a\nPillar,4,6,4,2,12,2,#c8b090\n",
    )
    .unwrap();
    *host.model_import.next_choice.borrow_mut() = Some(vec![file]);
    assert!(probe.press("Ribbon_import", 4));
    assert!(wait_for(&mut probe, |probe| probe.holds("ImportPlainPanel")));
    assert!(probe.press("ImportConfirm", 6));
    assert!(
        wait_for(&mut probe, |_| names(&host)
            .iter()
            .any(|name| name == "Pillar")),
        "{}",
        output(&probe)
    );
    assert!(
        names(&host).iter().any(|name| name == "arena"),
        "in a folder named for the file"
    );

    probe.step(6);
    assert!(
        wait_for(&mut probe, |probe| probe.holds("Swatch1")),
        "the palette draws beside a colour property"
    );
    assert!(probe.press("Swatch2", 6));
    assert!(
        wait_for(&mut probe, |_| {
            let project = host.project.borrow();
            project
                .document()
                .arena()
                .iter()
                .any(|node| match &node.component {
                    InstanceComponent::Object(part) => {
                        let srgb = part
                            .color()
                            .map(asterune_game_core::color::linear_channel_to_srgb_u8);
                        srgb[0].abs_diff(200) <= 2 && srgb[1].abs_diff(85) <= 2
                    }
                    _ => false,
                })
        }),
        "a swatch sets the colour"
    );
    assert!(
        !output(&probe).contains("ERROR"),
        "no plugin failed: {}",
        output(&probe)
    );
    assert!(probe.logs.is_empty(), "logged: {}", logged(&probe));
}

#[test]
#[ignore]
fn examples_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the example captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let bench = Bench::new("examples-capture");
    link_examples();
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), true);
    probe.step(4);
    let edits: Vec<serde_json::Value> = (1..=4)
        .map(|index| {
            serde_json::json!({
                "op": "create",
                "class": "Object",
                "recipe": "Block",
                "physics": "Static",
                "name": format!("Crate{index}"),
                "properties": {
                    "Geometry.Size": [4, 2.0 + index as f64 * 1.5, 4],
                    "Position": [index as f64 * 7.0 - 14.0, 1.0 + index as f64, index as f64 * 1.5],
                    "Renderable.Color": [90 + index * 30, 140, 200 - index * 25],
                },
            })
        })
        .collect();
    let made = {
        let mut project = host.project.borrow_mut();
        super::mcp::edit(
            project.document_mut(),
            &serde_json::json!({ "label": "Crates", "operations": edits }),
        )
        .unwrap()
    };
    host.announce_document();
    let ids: Vec<u64> = made["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|operation| operation["id"].as_u64().unwrap())
        .collect();
    host.invoke("document.select", &serde_json::json!({ "ids": ids }))
        .unwrap();
    probe.step(4);
    probe.press("Tab_Plugins", 4);
    probe.press("Ribbon_plugin-asterune-align-tools-align-3", 8);
    probe.step(10);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        let path = dir.join("examples-align.png");
        image::RgbaImage::from_raw(1600, 900, rgba)
            .expect("rgba")
            .save(&path)
            .unwrap();
        eprintln!("wrote {}", path.display());
    }
    eprintln!("logs: {:?}", probe.logs);
}

#[test]
fn plugin_creation_triggers_first_run() {
    let bench = Bench::new("scaffold");
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), false);
    probe.step(2);
    assert!(probe.press("Tab_Plugins", 4));
    assert!(
        probe.press("Ribbon_plugins-new", 6),
        "New plugin opens the form"
    );
    assert!(probe.set_text("NewPluginNameBox", "Crate Stacker", 2));
    assert!(probe.press("NewPluginCreate", 8));
    let panel = "DockPanel_plugin:@me/crate-stacker/main";
    assert!(
        wait_for(&mut probe, |probe| probe.holds(panel)),
        "the new plugin runs and opens its panel; output:\n{}",
        output(&probe)
    );
    assert!(
        texts(&probe, panel)
            .iter()
            .any(|text| text == "No selection"),
        "{:?}",
        texts(&probe, panel)
    );
    assert!(
        probe.holds("PluginNoticeAction"),
        "a notice offers the folder"
    );
    let made = bench.root.join("packages/me/crate-stacker");
    assert!(
        made.join(crate::plugins::scaffold::api_dir())
            .join("init.astra")
            .is_file()
    );
    host.invoke(
        "document.command",
        &serde_json::json!({ "command": { "command": "insertObject",  } }),
    )
    .unwrap();
    probe.step(4);
    let before = {
        let project = host.project.borrow();
        project
            .document()
            .arena()
            .iter()
            .find_map(|node| match &node.component {
                InstanceComponent::Object(part) => Some(part.frame.position.y),
                _ => None,
            })
            .unwrap()
    };
    probe.press_key("KeyR", true, false, true, None, 6);
    assert!(
        wait_for(&mut probe, |_| {
            let project = host.project.borrow();
            project
                .document()
                .arena()
                .iter()
                .any(|node| match &node.component {
                    InstanceComponent::Object(part) => {
                        (part.frame.position.y - before - 1.0).abs() < 0.01
                    }
                    _ => false,
                })
        }),
        "the template's command raised the part; output:\n{}",
        output(&probe)
    );
    assert!(probe.logs.is_empty(), "logged: {}", logged(&probe));
}

#[test]
fn new_plugins_approve_effective_script_permissions() {
    let bench = Bench::new("create-scripts");
    let host = StudioHost::new(bench.project());
    let made = host
        .invoke(
            "plugins.create",
            &json!({
                "name": "Script Tools", "document": {"kind": "read"}, "scripts": true,
            }),
        )
        .unwrap();
    let loaded = host
        .invoke("plugins.load", &json!({ "id": made["id"] }))
        .unwrap();
    assert_eq!(
        loaded["manifest"]["permissions"]["document"]["kind"],
        "write"
    );
    assert_eq!(loaded["manifest"]["permissions"]["scripts"], true);
}

#[test]
fn plugin_file_choosers_close_on_unload() {
    let bench = Bench::new("private-files");
    for id in ["@test/first", "@test/second"] {
        bench.plugin(
            id,
            &format!(
                r#"{{ "name": "{id}", "version": "1.0.0", "asterune": "*", "roles": ["editor"],
                    "editor": {{ "name": "Files", "permissions": {{ "files": true }} }} }}"#
            ),
            &[("editor/init.astra", "return function() end")],
        );
        approve(
            &bench,
            id,
            Permissions {
                files: true,
                ..Default::default()
            },
        );
    }
    let host = StudioHost::new(bench.project());
    for id in ["@test/first", "@test/second"] {
        host.invoke("plugins.load", &json!({ "id": id })).unwrap();
    }
    let file = bench.root.join("private.txt");
    std::fs::write(&file, "private contents").unwrap();
    host.queue_plugin_pick(file);
    let answer = host
        .invoke(
            "plugins.call",
            &json!({
                "plugin": "@test/first", "method": "files.pick",
            }),
        )
        .unwrap();
    let token = answer["token"].clone();
    assert!(
        host.invoke("plugins.pickPoll", &json!({ "token": token }))
            .unwrap_err()
            .message
            .contains("another caller")
    );
    assert!(
        host.invoke(
            "plugins.call",
            &json!({
                "plugin": "@test/second", "method": "files.poll", "payload": { "token": token },
            })
        )
        .unwrap_err()
        .message
        .contains("another caller")
    );
    let file = host
        .invoke(
            "plugins.call",
            &json!({
                "plugin": "@test/first", "method": "files.poll", "payload": { "token": token },
            }),
        )
        .unwrap();
    assert_eq!(file["text"], "private contents");

    let file = bench.root.join("pending.txt");
    std::fs::write(&file, "pending").unwrap();
    host.queue_plugin_pick(file);
    let answer = host
        .invoke(
            "plugins.call",
            &json!({
                "plugin": "@test/first", "method": "files.pick",
            }),
        )
        .unwrap();
    host.invoke("plugins.unload", &json!({ "id": "@test/first" }))
        .unwrap();
    host.invoke("plugins.load", &json!({ "id": "@test/first" }))
        .unwrap();
    assert!(host.invoke("plugins.call", &json!({
        "plugin": "@test/first", "method": "files.poll", "payload": { "token": answer["token"] },
    })).unwrap_err().message.contains("closed"));
}

#[test]
fn edit_selection_resolves_live_ids_before_document_is_rebuilt() {
    let bench = Bench::new("select-remapped");
    bench.plugin("builder", BUILDER, &[("editor/init.astra", BUILDER_MAIN)]);
    approve(
        &bench,
        "@test/builder",
        Permissions {
            document: DocumentAccess::Write,
            ..Default::default()
        },
    );
    let host = StudioHost::new(bench.project());
    host.invoke("plugins.load", &json!({ "id": "@test/builder" }))
        .unwrap();
    let mut project = host.project.borrow_mut();
    let document = project.document_mut();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class.name() == "World")
        .unwrap()
        .id;
    let parts: Vec<_> = (0..3)
        .map(|_| {
            document
                .insert_instance(ClassId::Object, Some(world_root))
                .unwrap()
        })
        .collect();
    drop(project);
    host.project
        .borrow_mut()
        .document_mut()
        .rename(parts[2], "Chosen")
        .unwrap();
    host.project
        .borrow_mut()
        .document_mut()
        .delete([parts[0]])
        .unwrap();
    host.invoke(
        "plugins.call",
        &json!({
            "plugin": "@test/builder", "method": "document.edit", "payload": {
                "label": "Select retained part", "operations": [],
                "select": [{ "kind": "id", "id": parts[2] }],
            },
        }),
    )
    .unwrap();
    let project = host.project.borrow();
    let selected = project.document().selection().next().unwrap();
    assert!(project.document().arena().get(selected).is_some());
    assert_eq!(
        project.document().arena().get(selected).unwrap().name,
        "Chosen"
    );
}

#[test]
fn failed_module_loads_can_be_retried_and_gizmo_styles_redraw() {
    let bench = Bench::new("retry-style");
    bench.plugin("hello", HELLO, &[
        ("editor/Broken.astra", "error(\"original module error\")"),
        ("editor/init.astra", r#"
return function(plugin)
    for _ = 1, 2 do
        local ok, why = pcall(require, "@self/Broken")
        assert(not ok and string.find(why, "original module error", 1, true), tostring(why))
    end
    print("module retry passed")
    local size = 8
    plugin:command({ id = "style", title = "Change style", shortcut = "Ctrl+Alt+J", run = function() size = 24 end })
    plugin:gizmo({ id = "point", draw = function(draw)
        draw:point(Vector3.new(0, 4, 0), { size = size })
    end })
end
"#),
    ]);
    let _gpu = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(bench.project(), false);
    let before = probe.rect("PluginGizmoPoint").expect("point drawn");
    assert!(
        output(&probe).contains("module retry passed"),
        "{}",
        output(&probe)
    );
    probe.press_key("KeyJ", true, false, true, None, 6);
    let after = probe.rect("PluginGizmoPoint").expect("point still drawn");
    assert!(
        after[2] > before[2] + 10.0,
        "style alone redraws: {before:?} -> {after:?}"
    );
    assert!(probe.logs.is_empty(), "{}", logged(&probe));
}

#[test]
fn git_plugin_update_restarts_with_new_source() {
    let bench = Bench::new("package-update");
    let repository = bench.settings.parent().unwrap().join("repository");
    std::fs::create_dir_all(repository.join("editor")).unwrap();
    std::fs::write(repository.join("package.json"), HELLO).unwrap();
    std::fs::write(repository.join("editor/init.astra"), HELLO_MAIN).unwrap();
    std::fs::write(repository.join("editor/Words.astra"), HELLO_WORDS).unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(&repository)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "initial"]);
    let mut job = git::install(1, repository.to_str().unwrap(), None, None, None, None).unwrap();
    let events = git::finish(&mut job);
    assert_eq!(events.last().unwrap()["stage"], "done", "{events:?}");
    let mut store = Store::load();
    store.packages.push(job.installed().unwrap().clone());
    store.save().unwrap();
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), false);
    assert!(
        texts(&probe, PANEL)
            .iter()
            .any(|text| text == "Hello from a plugin")
    );
    std::fs::write(
        repository.join("editor/Words.astra"),
        "return { greeting = \"Updated package sources\" }",
    )
    .unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "update"]);
    host.invoke("plugins.update", &json!({ "id": "@test/hello" }))
        .unwrap();
    assert!(
        wait_for(&mut probe, |probe| texts(probe, PANEL)
            .iter()
            .any(|text| text == "Updated package sources")),
        "{}",
        output(&probe)
    );
    assert!(probe.logs.is_empty(), "{}", logged(&probe));
}

#[test]
fn unloading_plugin_cancels_background_tasks() {
    let bench = Bench::new("task-cleanup");
    bench.plugin(
        "hello",
        HELLO,
        &[(
            "editor/init.astra",
            r#"
return function(plugin)
    task.spawn(function()
        while true do
            plugin.settings:set("ticks", plugin.settings:get("ticks", 0) + 1)
            task.wait(0.01)
        end
    end)
end
"#,
        )],
    );
    let _gpu = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(bench.project(), false);
    assert!(probe.press("Tab_Plugins", 4));
    assert!(probe.press("Ribbon_plugins-manager", 4));
    assert!(open_plugin(&mut probe, "@test/hello"));
    assert!(probe.press("PluginSwitch_@test/hello", 4));
    let data = store::read_data("@test/hello");
    assert!(data["ticks"].as_u64().unwrap() > 0);
    std::thread::sleep(std::time::Duration::from_millis(80));
    probe.step(6);
    assert_eq!(store::read_data("@test/hello"), data);
    assert!(probe.logs.is_empty(), "{}", logged(&probe));
    assert!(
        !output(&probe).contains("has been unloaded"),
        "{}",
        output(&probe)
    );
}
