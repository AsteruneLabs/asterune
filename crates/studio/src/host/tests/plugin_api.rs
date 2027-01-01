use asterune_engine::shell::ShellProbe;
use serde_json::json;

use super::plugin::{Bench, approve, mount, output, wait_for};
use super::*;
use crate::plugins::{DocumentAccess, Permissions};

fn writer(bench: &Bench, id: &str) {
    approve(
        bench,
        id,
        Permissions {
            document: DocumentAccess::Write,
            ..Default::default()
        },
    );
}

fn command(host: &StudioHost, name: &str, payload: serde_json::Value) {
    host.invoke("document.command", &super::edit(name, payload))
        .unwrap();
}

fn until(probe: &mut ShellProbe, text: &str) {
    assert!(
        wait_for(probe, |probe| output(probe).contains(text)),
        "waited for {text:?} in:\n{}",
        output(probe)
    );
}

const FOLLOWER: &str = r#"{
  "name": "@test/follower",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Follower",
    "permissions": {
      "document": "write"
    }
  }
}
"#;

const FOLLOWER_MAIN: &str = r#"
return function(plugin)
	local subscriptions = plugin:scope("observations")
	local doc = plugin.document
	assert(doc.changed:subscribe(subscriptions, function(change)
		local names = {}
		for _, entry in change.changed do
			names[#names + 1] = `{entry.instance.Name}:{table.concat(entry.properties, ",")}{if #entry.attributes > 0 then "@" .. table.concat(entry.attributes, ",") else ""}`
		end
		local gone = {}
		for _, ref in change.removed do
			gone[#gone + 1] = ref.Name
		end
		print(`changed {change.kind} [{change.label}] +{#change.added} -{#change.removed}({table.concat(gone, ",")}) {table.concat(names, ";")}`)
	end).ok)
	assert(doc:observe(subscriptions, { class = "Object", properties = { "Geometry.Size" } }, function(change)
		for _, entry in change.changed do
			print(`sized {entry.instance.Name}`)
		end
	end).ok)
	local box
	assert(doc:observe(subscriptions, { kinds = { "added" } }, function(change)
		if box and box:IsCurrent() then
			for _, ref in change.added do
				print(`added {ref.Name}`)
			end
		end
	end).ok)
	local held
	plugin:command({ id = "make", title = "Make", shortcut = "Ctrl+Alt+M", run = function()
		local edited = doc:edit("Make", function(edit)
			box = edit:create("Folder", { Name = "Box", Parent = doc:service("World").value })
			return edit:create("Object", { Recipe = "Block", Name = "Crate", Parent = box })
		end)
		assert(edited.ok, tostring(edited.error))
		held = edited.value
		print(`made {held.Name} in {held.Parent.Name}`)
	end })
	plugin:command({ id = "move", title = "Move", shortcut = "Ctrl+Alt+J", run = function()
		local before = held.Id
		local edited = doc:edit("Move", function(edit)
			edit:set(held, { Name = "Moved", Parent = doc:service("World").value, Geometry = { Size = Vector3.new(4, 4, 4) } })
		end)
		assert(edited.ok, tostring(edited.error))
		local found = doc:find("World.Moved").value
		local keyed = { [held] = "yes" }
		print(`same {found == held} {rawequal(found, held)} {held.Id == before} {held.Name} {held:GetFullName()} keyed {keyed[found]}`)
	end })
	plugin:command({ id = "check", title = "Check", shortcut = "Ctrl+Alt+Y", run = function()
		print(`check {held:IsCurrent()} {held.Name} {if held:IsCurrent() then held:GetFullName() else "-"}`)
	end })
end
"#;

const PROMPTER_MAIN: &str = r#"
return function(plugin)
	local doc = plugin.document
	plugin:command({ id = "make", title = "Make", shortcut = "Ctrl+Alt+M", run = function()
		local edited = doc:edit("Make", function(edit)
			return edit:create("Object", {
				Recipe = "Block",
				Name = "Door",
				Components = { "ProximityPrompt" },
				ProximityPrompt = { ActionText = "Open" },
			})
		end)
		assert(edited.ok, tostring(edited.error))
		print(`prompt says {edited.value.ProximityPrompt.ActionText}`)
	end })
end
"#;

#[test]
fn component_table_reads_and_writes_prompt() {
    let bench = Bench::new("follower");
    bench.plugin(
        "follower",
        FOLLOWER,
        &[("editor/init.astra", PROMPTER_MAIN)],
    );
    writer(&bench, "@test/follower");
    let _gpu = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(bench.project(), false);
    probe.step(4);
    probe.press_key("KeyM", true, false, true, None, 6);
    until(&mut probe, "prompt says Open");
}

#[test]
fn change_events_identify_modified_references() {
    let bench = Bench::new("follower");
    bench.plugin(
        "follower",
        FOLLOWER,
        &[("editor/init.astra", FOLLOWER_MAIN)],
    );
    writer(&bench, "@test/follower");
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), false);
    probe.step(4);

    probe.press_key("KeyM", true, false, true, None, 6);
    until(&mut probe, "made Crate in Box");
    until(&mut probe, "changed edit [Make (Follower)] +2 -0()");

    probe.press_key("KeyJ", true, false, true, None, 6);
    until(
        &mut probe,
        "same true true true Moved World.Moved keyed yes",
    );
    until(&mut probe, "sized Moved");
    let text = output(&probe);
    assert!(
        text.lines()
            .any(|line| line.contains("changed edit [Move (Follower)]")
                && line.contains("Moved:")
                && line.contains("Name")
                && line.contains("Parent")
                && line.contains("Size")),
        "the move lists what it changed:\n{text}"
    );

    let id = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        arena.iter().find(|node| node.name == "Moved").unwrap().id
    };
    command(&host, "rename", json!({ "id": id, "name": "Renamed" }));
    probe.step(4);
    until(&mut probe, "Renamed:Name");
    probe.press_key("KeyY", true, false, true, None, 6);
    until(&mut probe, "check true Renamed World.Renamed");

    command(&host, "undo", json!(null));
    command(&host, "undo", json!(null));
    command(&host, "undo", json!(null));
    probe.step(4);
    until(&mut probe, "changed undo [Make (Follower)] +0 -2");
    probe.press_key("KeyY", true, false, true, None, 6);
    until(&mut probe, "check false Crate -");
    command(&host, "redo", json!(null));
    probe.step(4);
    until(&mut probe, "changed redo [Make (Follower)] +2 -0()");
    probe.press_key("KeyY", true, false, true, None, 6);
    until(&mut probe, "check true Crate World.Box.Crate");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

const SESSIONS: &str = r#"{
  "name": "@test/sessions",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Sessions",
    "permissions": {
      "document": "write"
    }
  }
}
"#;

const SESSIONS_MAIN: &str = r#"
return function(plugin)
	local doc = plugin.document
	local open
	local function count()
		return #doc:query({ name = "Rock" }).value
	end
	plugin:command({ id = "scatter", title = "Scatter", shortcut = "Ctrl+Alt+M", run = function()
		local session = doc:begin("Scatter rocks").value
		local completion = plugin:scope("completion")
		assert(session.ended:subscribe(completion, function(reason)
			completion:close()
			print(`ended {reason}`)
		end).ok)
		for amount = 1, 3 do
			session:preview(function(edit)
				for index = 1, amount do
					edit:create("Object", { Recipe = "Block", Name = "Rock", Position = Vector3.new(index * 4, 2, 0) })
				end
			end)
			print(`previewing {count()}`)
		end
		print(`committed {session:commit().value} {count()}`)
		print(`open {session:isOpen()}`)
	end })
	plugin:command({ id = "start", title = "Start", shortcut = "Ctrl+Alt+J", run = function()
		open = doc:begin("Hold rocks").value
		local completion = plugin:scope("completion")
		assert(open.ended:subscribe(completion, function(reason)
			completion:close()
			print(`held ended {reason} {count()}`)
		end).ok)
		open:apply(function(edit)
			edit:create("Object", { Recipe = "Block", Name = "Rock" })
		end)
		open:apply(function(edit)
			edit:create("Object", { Recipe = "Block", Name = "Rock" })
		end)
		print(`holding {count()}`)
	end })
	plugin:command({ id = "late", title = "Late", shortcut = "Ctrl+Alt+Y", run = function()
		local late = open:apply(function(edit)
			edit:create("Object", { Recipe = "Block", Name = "Rock" })
		end)
		assert(not late.ok and late.error.kind == "sessionEnded")
		print(`late {late.ok} {late.error.reason}`)
	end })
end
"#;

#[test]
fn edit_sessions_preview_commit_and_escape() {
    let bench = Bench::new("sessions");
    bench.plugin(
        "sessions",
        SESSIONS,
        &[("editor/init.astra", SESSIONS_MAIN)],
    );
    writer(&bench, "@test/sessions");
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), false);
    probe.step(4);
    let steps = || host.project.borrow().document().history().len();
    let before = steps();

    probe.press_key("KeyM", true, false, true, None, 6);
    until(&mut probe, "open false");
    let text = output(&probe);
    for line in [
        "previewing 1",
        "previewing 2",
        "previewing 3",
        "ended committed",
        "committed true 3",
    ] {
        assert!(text.contains(line), "missing {line:?}:\n{text}");
    }
    assert_eq!(steps(), before + 1, "the whole session is one step");
    assert_eq!(
        host.project.borrow().document().undo_label(),
        Some("Scatter rocks (Sessions)")
    );

    probe.press_key("KeyJ", true, false, true, None, 6);
    until(&mut probe, "holding 5");
    probe.press_key("Escape", false, false, false, None, 6);
    until(&mut probe, "held ended cancelled 3");
    assert_eq!(steps(), before + 1, "a cancelled session leaves no step");
    probe.press_key("KeyY", true, false, true, None, 6);
    until(&mut probe, "late false");
    assert!(output(&probe).contains("late false cancelled"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

const TOOLS: &str = r#"{
  "name": "@test/tools",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Tools",
    "permissions": {
      "document": "write"
    }
  }
}
"#;

const TOOLS_MAIN: &str = r#"
local UI = require("@studio/ui")
return function(plugin)
	local doc = plugin.document
	local hover
	local session
	local function pin(edit, at)
		return edit:create("Object", { Recipe = "Block", Name = "Pin", Position = at + Vector3.new(0, 1, 0), Physics = "Static" })
	end
	local tool = plugin:tool({
		id = "pin",
		title = "Pin Drop",
		icon = "class/part",
		hint = "Click to drop a pin",
		shortcut = "Ctrl+Alt+B",
		cursor = "crosshair",
		onActivate = function() print("tool on") end,
		onDeactivate = function() print("tool off") end,
		onHover = function(event) hover = event.position end,
		onPress = function(event)
			local name = if event.hit and event.hit.instance then event.hit.instance.Name else "-"
			print(`press hit {event.hit ~= nil} {name}`)
			session = doc:begin("Drop pin").value
			session:preview(function(edit) pin(edit, plugin.viewport:snap(event.position, 1)) end)
		end,
		onDrag = function(event)
			session:preview(function(edit) pin(edit, event.position) end)
		end,
		onRelease = function(event)
			print(`release moved {event.delta.Magnitude > 5}`)
			assert(session:commit().ok)
			local pins = 0
			for _, found in doc:query({ name = "Pin" }).value do
				if found.Name == "Pin" then
					pins += 1
				end
			end
			print(`pins {pins}`)
		end,
		onCancel = function()
			print(`press cancelled, session open {session:isOpen()}`)
		end,
		onKey = function(event)
			if event.key == "KeyQ" then
				print("q pressed")
				return true
			end
			return false
		end,
		draw = function(draw)
			if hover then
				draw:circle(hover, Vector3.new(0, 1, 0), 2)
			end
		end,
		options = function()
			return UI.Text({ text = "Pin size" })
		end,
	})
	plugin:ribbon({ group = "Pins", items = { tool } })
	plugin:command({ id = "cam", title = "Camera", shortcut = "Ctrl+Alt+Y", run = function()
		local edited = doc:edit("Ground", function(edit)
			edit:create("Object", { Recipe = "Block", Name = "Ground", Position = Vector3.new(0, -1, 0), Physics = "Static", Geometry = { Size = Vector3.new(400, 2, 400) } })
		end)
		assert(edited.ok, tostring(edited.error))
		plugin.viewport:lookAt(Vector3.new(0, 50, 50), Vector3.zero, { instant = true })
		local camera = plugin.viewport:camera()
		print(`camera {camera.FieldOfView > 0} {typeof(camera.Transform)} looked {math.floor(camera.Position.Y + 0.5)}`)
		print(`snapped {plugin.viewport:snap(Vector3.new(1.2, 0, 0), 1).X} active {tool:isActive()}`)
		task.wait(0.2)
		local hit = plugin.viewport:raycast(camera.Position, camera.LookVector * 5000)
		print(`ray {if hit and hit.instance then hit.instance.Name else "none"}`)
	end })
end
"#;

#[test]
fn escape_releases_viewport_tool_pointer_capture() {
    let bench = Bench::new("tools");
    bench.plugin("tools", TOOLS, &[("editor/init.astra", TOOLS_MAIN)]);
    writer(&bench, "@test/tools");
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), true);
    probe.step(8);

    probe.press_key("KeyY", true, false, true, None, 6);
    until(&mut probe, "ray Ground");
    let text = output(&probe);
    assert!(text.contains("camera true Transform looked 50"), "{text}");
    assert!(text.contains("snapped 1 active false"), "{text}");

    probe.press_key("KeyB", true, false, true, None, 6);
    until(&mut probe, "tool on");
    assert!(probe.holds("ActivePluginTool"), "the tool's card shows");
    assert!(
        probe
            .text_under("ActivePluginTool")
            .iter()
            .any(|text| text == "Pin size"),
        "with the plugin's options: {:?}",
        probe.text_under("ActivePluginTool")
    );

    let hole = probe.rect("EngineViewport").expect("the 3D view");
    let at = (hole[0] + hole[2] * 0.5, hole[1] + hole[3] * 0.5);
    probe.mouse_move(at, 3);
    probe.mouse_down(at, 3);
    probe.mouse_move((at.0 + 40.0, at.1), 3);
    probe.mouse_up(4);
    until(&mut probe, "pins 1");
    let text = output(&probe);
    assert!(text.contains("press hit true Ground"), "{text}");
    assert!(text.contains("release moved true"), "{text}");
    assert_eq!(
        host.project.borrow().document().undo_label(),
        Some("Drop pin (Tools)")
    );

    probe.mouse_down(at, 3);
    probe.press_key("Escape", false, false, false, None, 6);
    until(&mut probe, "press cancelled, session open false");
    probe.mouse_up(3);
    assert_eq!(
        host.project
            .borrow()
            .document()
            .arena()
            .iter()
            .filter(|node| node.name == "Pin")
            .count(),
        1,
        "the cancelled press left no pin"
    );

    probe.press_key("KeyQ", false, false, false, None, 4);
    until(&mut probe, "q pressed");
    probe.press_key("Escape", false, false, false, None, 6);
    until(&mut probe, "tool off");
    assert!(!probe.holds("ActivePluginTool"));

    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

const MENUS: &str = r#"{
  "name": "@test/menus",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Menus",
    "permissions": {
      "document": "write"
    }
  }
}
"#;

const MENUS_MAIN: &str = r#"
return function(plugin)
	local doc = plugin.document
	local spin = plugin:command({
		id = "spin",
		title = "Spin parts",
		shortcut = "Ctrl+Alt+M",
		when = { class = "Object" },
		run = function(context)
			print(`spun {#context.instances} {context.source} {context.mode}`)
		end,
	})
	plugin:command({
		id = "pair",
		title = "Pair up",
		shortcut = "Ctrl+Alt+J",
		when = function(context)
			return #context.instances == 2, "Pick two"
		end,
		run = function(context)
			print("paired")
		end,
	})
	plugin:command({
		id = "setup",
		title = "Setup",
		shortcut = "Ctrl+Alt+Y",
		run = function()
			local edited = doc:edit("Setup", function(edit)
				edit:create("Object", { Recipe = "Block", Name = "Ground", Position = Vector3.new(0, -1, 0), Physics = "Static", Geometry = { Size = Vector3.new(400, 2, 400) } })
				return edit:create("Folder", { Name = "Box" })
			end)
			assert(edited.ok, tostring(edited.error))
			local made = edited.value
			assert(plugin.selection:set({ made }).ok)
			plugin.viewport:lookAt(Vector3.new(0, 50, 50), Vector3.zero, { instant = true })
			print("set up")
		end,
	})
	plugin:contextMenu({
		id = "here",
		targets = { "viewport" },
		items = {
			spin,
			{
				id = "mark",
				label = "Mark here",
				icon = "pin",
				run = function(context)
					local where = if context.hit then context.hit.instance and context.hit.instance.Name else "nowhere"
					print(`marked {context.source} {where}`)
				end,
			},
		},
	})
	plugin:contextMenu({ id = "more", label = "More", targets = { "explorer" }, items = { spin } })
end
"#;

#[test]
fn plugin_commands_receive_context_and_menu_entries() {
    let bench = Bench::new("menus");
    bench.plugin("menus", MENUS, &[("editor/init.astra", MENUS_MAIN)]);
    writer(&bench, "@test/menus");
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), true);
    probe.step(8);

    probe.press_key("KeyY", true, false, true, None, 6);
    until(&mut probe, "set up");
    probe.press_key("KeyM", true, false, true, None, 6);
    until(&mut probe, "Spin parts: Select only Object objects");
    probe.press_key("KeyJ", true, false, true, None, 6);
    until(&mut probe, "Pair up: Pick two");

    let ground = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        arena.iter().find(|node| node.name == "Ground").unwrap().id
    };
    host.invoke("document.select", &json!({ "ids": [ground] }))
        .unwrap();
    probe.step(4);
    probe.press_key("KeyM", true, false, true, None, 6);
    until(&mut probe, "spun 1 shortcut edit");

    let hole = probe.rect("EngineViewport").expect("the 3D view");
    let at = (hole[0] + hole[2] * 0.5, hole[1] + hole[3] * 0.5);
    probe.right_click_scene(at.0, at.1, 8);
    assert!(
        probe.holds("MenuEntry_plugin-@test/menus-here-mark"),
        "the viewport menu carries the plugin's items: {:?}",
        probe
            .elements
            .iter()
            .filter(|(name, _)| name.starts_with("MenuEntry_"))
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>()
    );
    assert!(probe.press("MenuEntry_plugin-@test/menus-here-mark", 6));
    until(&mut probe, "marked viewport Ground");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

const JOBS: &str = r#"{
  "name": "@test/jobs",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Jobs"
  }
}
"#;

const JOBS_MAIN: &str = r#"
return function(plugin)
	plugin:command({ id = "count", title = "Count", shortcut = "Ctrl+Alt+M", run = function()
		local job = plugin:job({ title = "Counting" }, function(job)
			for index = 1, 40 do
				job:progress(index / 40, `item {index}`)
				local started = os.clock()
				while os.clock() - started < 0.001 do
				end
				job:yield()
			end
			return 40
		end)
		local completion = plugin:scope("completion")
		assert(job.done:subscribe(completion, function(status, count)
			completion:close()
			print(`job {status} {count}`)
		end).ok)
		task.spawn(function()
			print(`awaited {job:await()}`)
		end)
	end })
	plugin:command({ id = "forever", title = "Forever", shortcut = "Ctrl+Alt+J", run = function()
		local job = plugin:job({ title = "Spinning" }, function(job)
			while true do
				job:progress(nil, "spinning")
				job:yield()
			end
		end)
		local completion = plugin:scope("completion")
		assert(job.done:subscribe(completion, function(status)
			completion:close()
			print(`forever {status}`)
		end).ok)
	end })
	plugin:command({ id = "boom", title = "Boom", shortcut = "Ctrl+Alt+Y", run = function()
		error("kaboom")
	end })
end
"#;

#[test]
fn jobs_run_over_frames_and_diagnostics_group_errors() {
    let bench = Bench::new("jobs");
    bench.plugin("jobs", JOBS, &[("editor/init.astra", JOBS_MAIN)]);
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), false);
    probe.step(4);

    probe.press_key("KeyM", true, false, true, None, 3);
    let list = host.invoke("tasks.list", &json!({})).unwrap();
    assert_eq!(
        list["live"][0]["owner"]["name"], "Jobs",
        "the job is one of Studio's tasks while it runs: {list}"
    );
    until(&mut probe, "job done 40");
    until(&mut probe, "awaited 40");

    probe.press_key("KeyJ", true, false, true, None, 30);
    let list = host.invoke("tasks.list", &json!({})).unwrap();
    let running = &list["live"][0];
    assert_eq!(running["title"], "Spinning", "{list}");
    assert_eq!(running["owner"]["kind"], "plugin");
    let cancel = format!("InboxCancel_task-{}", running["id"]);
    std::thread::sleep(std::time::Duration::from_millis(400));
    probe.step(6);
    assert!(probe.press("InboxChip", 4), "the inbox's button opens it");
    assert!(probe.hover(
        &format!("InboxLive_task-{}", running["id"]),
        (1200.0, 140.0),
        4
    ));
    assert!(probe.holds(&cancel), "a running job can be cancelled");
    assert!(probe.press(&cancel, 6));
    until(&mut probe, "forever cancelled");

    for _ in 0..3 {
        probe.press_key("KeyY", true, false, true, None, 3);
    }
    until(&mut probe, "kaboom");
    probe.press("Tab_Plugins", 6);
    probe.press("Ribbon_plugins-manager", 10);
    assert!(super::plugin::open_plugin(&mut probe, "@test/jobs"));
    let details = probe.text_under("PluginDetails_@test/jobs");
    assert!(
        details
            .iter()
            .any(|line| line.contains("kaboom") && line.contains("×3")),
        "errors are grouped with their count: {details:?}"
    );
    assert!(
        details.iter().any(|line| line.starts_with("Frame time:")),
        "the plugin's time is shown: {details:?}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

const RELOADER: &str = r#"{
  "name": "@test/reloader",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Reloader"
  }
}
"#;

fn reloader(version: u32, extra: &str) -> String {
    format!(
        r#"
return function(plugin)
	local kept = plugin:reloaded()
	local count = if kept then kept.count else 0
	print(`run {version} from {{if kept then kept.count else "nothing"}}`)
	plugin:onReload(function()
		return {{ count = count, shape = Vector3.new(1, 2, 3) }}
	end)
	plugin:command({{ id = "bump", title = "Bump", shortcut = "Ctrl+Alt+M", run = function()
		count += 1
		print(`count {{count}} in {version}`)
	end }})
	{extra}
end
"#
    )
}

#[test]
fn hot_reload_keeps_state_and_last_working_version() {
    let bench = Bench::new("reloader");
    let dir = bench.plugin(
        "reloader",
        RELOADER,
        &[("editor/init.astra", &reloader(1, ""))],
    );
    let _gpu = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(bench.project(), false);
    probe.step(4);
    until(&mut probe, "run 1 from nothing");
    probe.press_key("KeyM", true, false, true, None, 3);
    probe.press_key("KeyM", true, false, true, None, 3);
    until(&mut probe, "count 2 in 1");

    let save = |source: &str| std::fs::write(dir.join("editor/init.astra"), source).unwrap();
    save(&reloader(2, ""));
    until(&mut probe, "run 2 from 2");
    probe.press_key("KeyM", true, false, true, None, 3);
    until(&mut probe, "count 3 in 2");

    save(&reloader(3, "local broken = = 1"));
    until(&mut probe, "Expected identifier");
    assert!(
        probe.holds("PluginNotice"),
        "a notice says the last version is kept"
    );
    probe.press_key("KeyM", true, false, true, None, 3);
    until(&mut probe, "count 4 in 2");

    save(&reloader(4, "error(\"broken start\")"));
    until(&mut probe, "broken start");
    until(&mut probe, "run 2 from 4");
    probe.press_key("KeyM", true, false, true, None, 3);
    until(&mut probe, "count 5 in 2");

    save(&reloader(5, ""));
    until(&mut probe, "run 5 from 5");
}

const SETTINGS: &str = r#"{
  "name": "@test/settings",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Settings"
  }
}
"#;

const SETTINGS_V1: &str = r#"
return function(plugin)
	local subscriptions = plugin:scope("observations")
	plugin:settingsSchema({
		version = 1,
		fields = {
			{ key = "spacing", label = "Spacing", type = "number", default = 4, min = 0, max = 64, scope = "project" },
			{ key = "snap", label = "Snap", default = true },
			{ key = "mode", label = "Mode", type = "choice", options = { "Grid", "Free" }, default = "Grid" },
		},
	})
	local settings = plugin.settings
	assert(settings.changed:subscribe(subscriptions, function(key, value)
		print(`changed {key} {tostring(value)}`)
	end).ok)
	plugin:command({ id = "go", title = "Go", shortcut = "Ctrl+Alt+M", run = function()
		print(`defaults {settings:get("spacing")} {settings:get("snap")} {settings:get("mode")}`)
		settings:set("spacing", 8)
		settings:set("snap", false)
		local ok, problem = pcall(function()
			settings:set("mode", "Bogus")
		end)
		print(`bogus {ok} {problem}`)
		settings:savePreset("Wide", { scope = "project" })
		settings:set("spacing", 2)
		settings:applyPreset("Wide")
		print(`after preset {settings:get("spacing")} presets {#settings:presets()}`)
		plugin.projectSettings:set("team", "blue")
	end })
end
"#;

const SETTINGS_V2: &str = r#"
return function(plugin)
	plugin:settingsSchema({
		version = 2,
		migrate = function(data, from, scope)
			print(`migrating {scope} from {from}`)
			if data.spacing ~= nil then
				data.gap = data.spacing
				data.spacing = nil
			end
			return data
		end,
		fields = {
			{ key = "gap", label = "Gap", type = "number", default = 4, min = 0, max = 64, scope = "project" },
			{ key = "snap", label = "Snap", default = true },
		},
	})
	print(`v2 gap {plugin.settings:get("gap")} snap {plugin.settings:get("snap")} team {plugin.projectSettings:get("team")}`)
end
"#;

#[test]
fn plugin_settings_support_typed_migration_and_forms() {
    let bench = Bench::new("settings");
    let dir = bench.plugin("settings", SETTINGS, &[("editor/init.astra", SETTINGS_V1)]);
    let _gpu = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(bench.project(), false);
    probe.step(4);
    probe.press_key("KeyM", true, false, true, None, 6);
    until(&mut probe, "after preset 8 presets 1");
    let text = output(&probe);
    assert!(text.contains("defaults 4 true Grid"), "{text}");
    assert!(text.contains("bogus false"), "{text}");
    assert!(text.contains("mode must be one of Grid, Free"), "{text}");
    assert!(text.contains("changed spacing 8"), "{text}");

    let project_file = bench
        .root
        .join(crate::plugins::PROJECT_SETTINGS_FOLDER)
        .join("@test/settings.json");
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&project_file).expect("project settings")).unwrap();
    assert_eq!(saved["spacing"], json!(8), "{saved}");
    assert_eq!(saved["__version"], json!(1), "{saved}");
    assert_eq!(saved["team"], json!("blue"), "{saved}");
    assert!(saved["__presets"]["Wide"].is_object(), "{saved}");
    assert!(
        saved.get("snap").is_none(),
        "snap is the person's own: {saved}"
    );

    probe.press("Tab_Plugins", 6);
    probe.press("Ribbon_plugins-manager", 10);
    assert!(super::plugin::open_plugin(&mut probe, "@test/settings"));
    assert!(probe.holds("PluginSettingsForm"), "the schema draws a form");
    let form = probe.text_under("PluginSettingsForm");
    assert!(
        form.iter().any(|line| line == "Spacing · project"),
        "fields say their scope: {form:?}"
    );

    std::fs::write(dir.join("editor/init.astra"), SETTINGS_V2).unwrap();
    until(&mut probe, "v2 gap 8 snap false team blue");
    let text = output(&probe);
    assert!(text.contains("migrating project from 1"), "{text}");
    assert!(text.contains("migrating user from 1"), "{text}");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

const FILES: &str = r#"{
  "name": "@test/files",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Files",
    "permissions": {
      "document": "read",
      "files": true,
      "assets": "write"
    }
  }
}
"#;

const FILES_MAIN: &str = r#"
return function(plugin)
	plugin:exporter({
		id = "names",
		label = "Name list",
		extensions = { "txt" },
		name = "names",
		export = function(context)
			local names = {}
			for _, child in plugin.document:service("World").value:GetChildren() do
				names[#names + 1] = child.Name
			end
			table.sort(names)
			return table.concat(names, "\n") .. "\n", "names.txt"
		end,
	})
	plugin:command({ id = "save", title = "Save", shortcut = "Ctrl+Alt+M", run = function()
		print(`saved as {plugin.files:save({ name = "hello.txt", contents = "hi there", extensions = { "txt" } })}`)
	end })
	plugin:command({ id = "asset", title = "Asset", shortcut = "Ctrl+Alt+J", run = function()
		local picked = plugin.files:pick({ extensions = { "png" } })
		local made = plugin.assets:import({ name = "Dot.png", contents = picked.contents, folder = "Dots" })
		local images = plugin.assets:list({ kind = "image" })
		local read = plugin.assets:read(made.path)
		print(`imported {made.path} images {#images} read {read.size > 0} {read.extension}`)
	end })
end
"#;

#[test]
fn plugin_exporters_access_assets_and_save_files() {
    let bench = Bench::new("files");
    bench.plugin("files", FILES, &[("editor/init.astra", FILES_MAIN)]);
    approve(
        &bench,
        "@test/files",
        Permissions {
            document: DocumentAccess::Read,
            files: true,
            assets: DocumentAccess::Write,
            ..Default::default()
        },
    );
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), false);
    probe.step(4);
    let out = bench.settings.parent().unwrap().join("out");
    std::fs::create_dir_all(&out).unwrap();

    host.queue_plugin_pick(out.join("chosen.txt"));
    probe.press_key("KeyM", true, false, true, None, 6);
    until(&mut probe, "saved as chosen.txt");
    assert_eq!(
        std::fs::read_to_string(out.join("chosen.txt")).unwrap(),
        "hi there"
    );

    host.queue_plugin_pick(out.join("names.txt"));
    probe.press("Tab_Plugins", 6);
    assert!(probe.press("Ribbon_plugins-export", 6), "the Export menu");
    assert!(
        probe.press("MenuEntry_plugin-export-@test/files-names", 8),
        "the exporter's entry: {:?}",
        probe
            .elements
            .iter()
            .filter(|(name, _)| name.starts_with("MenuEntry_"))
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>()
    );
    until(&mut probe, "Exported Name list as names.txt");
    let names = std::fs::read_to_string(out.join("names.txt")).unwrap();
    assert!(
        names.contains("Camera") || names.contains("Terrain"),
        "{names}"
    );

    let png = out.join("dot.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
        .save(&png)
        .unwrap();
    host.queue_plugin_pick(png);
    probe.press_key("KeyJ", true, false, true, None, 6);
    until(&mut probe, "read true png");
    let text = output(&probe);
    assert!(text.contains("imported "), "{text}");
    assert!(text.contains("Dot.png"), "{text}");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

const OPENER: &str = r#"{
  "name": "@test/opener",
  "version": "1.0.0",
  "asterune": "*",
  "roles": ["editor"],
  "editor": {
    "name": "Opener",
    "permissions": {
      "document": "write"
    }
  }
}
"#;

const OPENER_MAIN: &str = r#"
return function(plugin)
	plugin:opener({ id = "peek", label = "Peek Inside", kinds = { "instance" }, open = function(subject)
		print(`peeked {subject}`)
	end })
	plugin:command({ id = "setup", title = "Set up", shortcut = "Ctrl+Alt+Y", run = function()
		local edited = plugin.document:edit("Setup", function(edit)
			return edit:create("Object", { Recipe = "Block", Name = "Ground", Position = Vector3.new(0, -1, 0), Physics = "Static", Geometry = { Size = Vector3.new(400, 2, 400) } })
		end)
		assert(edited.ok, tostring(edited.error))
		assert(plugin.selection:set({ edited.value }).ok)
		plugin.viewport:lookAt(Vector3.new(0, 50, 50), Vector3.zero, { instant = true })
		print("set up")
	end })
	print("opener ready")
end
"#;

#[test]
fn plugin_opener_receives_selected_subject() {
    let bench = Bench::new("opener");
    bench.plugin("opener", OPENER, &[("editor/init.astra", OPENER_MAIN)]);
    writer(&bench, "@test/opener");
    let _gpu = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(bench.project(), true);
    probe.step(8);
    until(&mut probe, "opener ready");
    probe.press_key("KeyY", true, false, true, None, 6);
    until(&mut probe, "set up");
    let ground = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        arena.iter().find(|node| node.name == "Ground").unwrap().id
    };
    let hole = probe.rect("EngineViewport").expect("the 3D view");
    probe.right_click_scene(hole[0] + hole[2] * 0.5, hole[1] + hole[3] * 0.5, 8);
    assert!(
        !probe.holds("MenuEntry_subject-open-with"),
        "a lone other opener is a row of its own, not Open With"
    );
    let choice = probe
        .names_with_prefix("MenuEntry_open-with-plugin")
        .into_iter()
        .next()
        .expect("the plugin's choice is offered");
    assert!(probe.press(&choice, 8));
    until(&mut probe, &format!("peeked instance:{ground}"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}
