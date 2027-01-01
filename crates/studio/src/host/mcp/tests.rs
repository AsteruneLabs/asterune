use std::rc::Rc;

use asterune_game_core::instance::ClassId;

use super::*;
struct Fixture {
    host: Rc<StudioHost>,
    root: std::path::PathBuf,
    lease: Option<asterune_engine::GpuLease>,
}
impl Fixture {
    fn new() -> Self {
        let root = asterune_testkit::scratch_path("mcp");
        let lease = Some(asterune_engine::GpuLease::acquire());
        let host = StudioHost::new(crate::StudioProject::create(&root, "MCP test").unwrap());
        Self { host, root, lease }
    }
    fn call(&self, name: &str, args: Value) -> Value {
        let result = self.host.mcp_call(name, &args).unwrap();
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    fn render(&self, args: Value) -> image::RgbaImage {
        let result = self.host.mcp_call("render_scene", &args).unwrap();
        Self::png(result)
    }
    fn png(result: Value) -> image::RgbaImage {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(result["content"][0]["data"].as_str().unwrap())
            .unwrap();
        image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .unwrap()
            .to_rgba8()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn mcp_builds_with_undo_and_save() {
    let f = Fixture::new();
    f.host.poll();
    f.host.document_scene();
    let before = f.host.project.borrow().document().history().len();
    let result=f.call("edit_scene",json!({"label":"Build gate","operations":[
            {"op":"create","class":"Object","name":"Gate","key":"gate"},
            {"op":"create","class":"Object","recipe":"Block","physics":"Static","parent":"gate","name":"Post","key":"post","properties":{"Position":[-5,4,0],"Geometry.Size":[1,8,1],"Renderable.Material":"Wood","Renderable.Color":[150,100,50]}},
            {"op":"duplicate","id":"post","key":"other"},
            {"op":"set","id":"other","properties":{"Position":[5,4,0]}},
            {"op":"create","class":"Script","name":"Gameplay","key":"script","properties":{"Source":"print('hello from game')"}}
        ]}));
    let gate = result["keys"]["gate"].as_u64().unwrap();
    let post = result["keys"]["post"].as_u64().unwrap();
    assert_eq!(
        f.host.project.borrow().document().history().len(),
        before + 1
    );
    let instance = f.call("get_instance", json!({"id":post}));
    assert_eq!(instance["parent"], gate);
    assert_eq!(instance["name"], "Post");
    assert!(
        f.host.document_scene().is_some(),
        "live renderer sees changes"
    );
    assert!(f.host.poll().iter().any(|e| e["kind"] == "document"));
    f.call("select_instances", json!({"ids":[gate]}));
    assert_eq!(f.host.document_selection(), vec![gate]);
    assert_eq!(f.call("undo", json!({})), true);
    assert!(
        f.host
            .project
            .borrow()
            .document()
            .arena()
            .get(gate)
            .is_none()
    );
    assert_eq!(f.call("redo", json!({})), true);
    f.call("save_project", json!({}));
    assert!(!f.host.project.borrow().document().is_dirty());
    let reopened = crate::StudioProject::open(&f.root).unwrap();
    assert!(
        reopened
            .document()
            .arena()
            .iter()
            .any(|node| node.name == "Post" && node.class == ClassId::Object),
        "the post did not survive a save and reopen"
    );
    let _ = post;
    let script = result["keys"]["script"].as_u64().unwrap();
    assert_eq!(
        f.call("get_instance", json!({"id":script}))["script"]["source"],
        "print('hello from game')"
    );
    assert!(
        !f.call("analyze_script", json!({"source":"local ="}))
            .as_array()
            .unwrap()
            .is_empty()
    );
}
#[test]
fn failed_batch_preserves_state() {
    let f = Fixture::new();
    f.call(
        "edit_scene",
        json!({"label":"First","operations":[{"op":"create","class":"Object","recipe":"Block"}]}),
    );
    f.call("undo", json!({}));
    let before = f.host.project.borrow().document().to_astx().unwrap();
    for properties in [
        json!({"Collider.Sensor":"true"}),
        json!({"Geometry.Size":[1,-2,3]}),
        json!({"Renderable.Color":[256,0,0]}),
        json!({"Position":[1e100,0,0]}),
        json!({"Unknown":1}),
    ] {
        let result=f.host.mcp_call("edit_scene",&json!({"label":"Must roll back","operations":[{"op":"create","class":"Object","recipe":"Block","key":"part"},{"op":"set","id":"part","properties":properties}]}));
        assert!(result.is_err(), "{properties}");
        let project = f.host.project.borrow();
        assert_eq!(project.document().to_astx().unwrap(), before);
        assert!(!project.document().is_dirty());
        assert!(project.document().can_redo());
    }
    assert!(
        f.host
            .mcp_call(
                "edit_scene",
                &json!({"label":"Missing","operations":[{"op":"delete","id":999999}]})
            )
            .is_err()
    );
}
#[test]
fn procedural_astra_rolls_back_errors() {
    let f = Fixture::new();
    let code = r#"local model=Instance.new('Object'); model.Name='Stairs'; model.Parent=world
            for i=1,12 do local p=Object.block();p.Name='McpStep'..i;p:RemoveComponent(RigidBody);p:GetComponent(Geometry).Size = Vector3.new(8,1,2);p.Position=Vector3.new(0,i-.5,i*2);p.Parent=model end
            print('built stairs')"#;
    let result = f.call("execute_astra", json!({"label":"Stairs","code":code}));
    assert!(
        result["output"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["text"] == "built stairs")
    );
    let scene = f.call("get_scene", json!({"query":"McpStep"}));
    assert_eq!(scene["total"], 12);
    let before = f.host.project.borrow().document().to_astx().unwrap();
    for code in [
        "Object.block({ Parent = world }); error('fail')",
        "Object.block({ Parent = world }); task.wait()",
        "task.defer(function() Object.block({ Parent = world }) end)",
        "while true do end",
        "local p=Object.block({ Parent = world }); p.Position=Vector3.new(0/0,0,0)",
        "local p=Object.block({ Parent = world }); task.spawn(function() error('child failed') end)",
    ] {
        assert!(
            f.host
                .mcp_call(
                    "execute_astra",
                    &json!({"label":"Fail","code":code,"budget":1})
                )
                .is_err(),
            "{code}"
        );
        assert_eq!(
            f.host.project.borrow().document().to_astx().unwrap(),
            before
        );
    }
    f.call("undo", json!({}));
    assert_eq!(f.call("get_scene", json!({"query":"McpStep"}))["total"], 0);
}
#[test]
fn large_procedural_build_preserves_lighting() {
    let f = Fixture::new();
    let code = r#"local Lighting = world.Environment or Instance.new("Environment", world)
            Lighting.ClockTime = 18.25
            Lighting.Style = Enum.LightingStyle.Realistic
            local folder = Instance.new("Folder")
            folder.Name = "Lots"
            for i = 1, 3000 do
                local p = Object.block()
                p:RemoveComponent(RigidBody)
                p.Position = Vector3.new(i, 0, 0)
                p.Parent = folder
            end
            folder.Parent = world"#;
    f.call("execute_astra", json!({"label":"Evening","code":code}));
    let project = f.host.project.borrow();
    let arena = project.document().arena();
    let record = arena
        .iter()
        .find_map(|node| match &node.component {
            InstanceComponent::Environment(service) => Some(service.record),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        record.clock_time, 18.25,
        "a script's Lighting reaches the document"
    );
    assert_eq!(record.style, 1);
    let lots = arena
        .iter()
        .find(|node| node.name == "Lots")
        .map(|node| node.children.len());
    assert_eq!(lots, Some(3000));
}

#[test]
fn authoring_code_history_read_only() {
    let f = Fixture::new();
    f.call(
        "execute_astra",
        json!({"label":"Stairs","code":"Object.block({ Parent = world })"}),
    );
    let code = r#"local History = game:GetService("History")
            assert(History.CanUndo and History.UndoLabel == "Stairs", tostring(History.UndoLabel))
            assert(not History.CanRedo and History.RedoLabel == nil)
            local ok, err = pcall(function() return History:Undo() end)
            assert(not ok and tostring(err):find("during an authoring command"), tostring(err))
            print("seen")"#;
    let result = f.call("execute_astra", json!({"label":"Look","code":code}));
    assert!(
        result["output"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["text"] == "seen"),
        "{result}"
    );
    assert_eq!(
        f.host.project.borrow().document().undo_label(),
        Some("Stairs")
    );
    f.call("undo", json!({}));
    assert_eq!(
        f.host.project.borrow().document().redo_label(),
        Some("Stairs")
    );
}
#[test]
fn api_class_is_short_and_complete() {
    let f = Fixture::new();
    let class = |name: &str| f.call("get_api", json!({ "name": name }));
    let has = |of: &Value, line: &str| of.as_array().unwrap().iter().any(|held| held == line);
    let light = class("PointLight");
    assert!(
        has(&light["properties"], "Brightness: number = 1"),
        "{light}"
    );
    assert_eq!(light["parents"]["rule"], "Under", "{light}");
    assert!(
        has(
            &class("Instance")["methods"],
            "AddComponent(component: Component | string, values: { [string]: any }?) -> ComponentHandle"
        ),
        "{}",
        class("Instance")
    );
    let named = |of: &Value, name: &str| of.to_string().contains(&format!("\"{name}("));
    assert!(!named(&light, "GetAttribute") && named(&class("Instance"), "GetAttribute"));
    for kind in ["classes", "dataTypes", "enums", "globals", "types"] {
        let list = f.call("get_api", json!({ "kind": kind }));
        assert!(
            list.to_string().len() < 6_000,
            "{kind}: {}",
            list.to_string().len()
        );
        for name in list["names"].as_array().unwrap() {
            let entry = f.call("get_api", json!({ "kind": kind, "name": name }));
            let size = entry.to_string().len();
            assert!(size < 8_000, "{name}: {size}");
        }
    }
}

#[test]
fn api_query_finds_shared_member_once() {
    let f = Fixture::new();
    let found = |args: Value| -> Vec<String> {
        f.call("get_api", args)["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| hit["found"].as_str().unwrap().to_owned())
            .collect()
    };
    let light = f.call("get_api", json!({"query": "PointLight.Brightness"}));
    assert_eq!(light["matches"][0]["found"], "Brightness: number = 1");
    assert_eq!(light["matches"][0]["in"], json!(["PointLight"]));
    let brightness = f.call("get_api", json!({"query": "brightness", "kind": "classes"}));
    let same: Vec<&Value> = brightness["matches"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|hit| hit["found"] == "Brightness: number = 1")
        .collect();
    let [same] = same[..] else {
        panic!("said once: {brightness}");
    };
    for class in ["PointLight", "SpotLight", "AreaLight"] {
        assert!(
            same["in"]
                .as_array()
                .unwrap()
                .iter()
                .any(|held| held == class)
        );
    }
    let attribute = f.call(
        "get_api",
        json!({"query": "GetAttribute", "kind": "classes"}),
    );
    assert_eq!(attribute["matches"][0]["in"], json!(["Instance"]));
    let grass = f.call("get_api", json!({"query": "grass", "kind": "enums"}));
    assert!(
        grass["matches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|hit| hit["found"] == "Grass"),
        "{grass}"
    );
    assert!(found(json!({"query": "no such thing"})).is_empty());

    let first = f.call("get_api", json!({"query": "position", "limit": 5}));
    let total = first["total"].as_u64().unwrap() as usize;
    assert!(total > 10);
    let mut all = Vec::new();
    let mut offset = Some(0);
    while let Some(at) = offset {
        let page = f.call(
            "get_api",
            json!({"query": "position", "limit": 5, "offset": at}),
        );
        all.extend(page["matches"].as_array().unwrap().iter().cloned());
        offset = page["nextOffset"].as_u64();
    }
    assert_eq!(all.len(), total);
}

#[test]
fn api_finds_hand_declared_types_and_arguments() {
    let f = Fixture::new();
    let first = |query: &str| f.call("get_api", json!({ "query": query }))["matches"][0].clone();
    let setting = first("ReduceMotion");
    assert_eq!(setting["in"], json!(["SettingsAccessibility"]), "{setting}");
    let found = setting["found"].as_str().unwrap();
    assert!(found.starts_with("ReduceMotion: boolean"), "{found}");
    assert!(
        found.contains("Settings.Accessibility.ReduceMotion"),
        "{found}"
    );
    assert_eq!(first("CameraShot")["found"], "CameraShot");
    assert_eq!(
        first("CameraBehaviours.Define")["found"],
        "Define(definition: Component, behaviour: CameraBehaviourLogic) -> ()"
    );

    let shot = f.call("get_api", json!({"kind": "types", "name": "CameraShot"}));
    assert_eq!(
        shot["properties"],
        json!(["Transform: Transform", "FieldOfView: number"])
    );
    let logic = f.call(
        "get_api",
        json!({"kind": "types", "name": "CameraBehaviourLogic"}),
    );
    assert_eq!(
        logic["methods"],
        json!(["Update(rig: Object, shot: CameraShot, dt: number) -> ()"])
    );
    let behaviours = f.call(
        "get_api",
        json!({"kind": "globals", "name": "CameraBehaviours"}),
    );
    assert_eq!(behaviours["methods"].as_array().unwrap().len(), 1);
}

#[test]
fn api_preserves_generic_signatures_and_map_types() {
    let f = Fixture::new();
    let named = |kind: &str, name: &str| f.call("get_api", json!({ "kind": kind, "name": name }));
    let json = named("globals", "json");
    let object = json["methods"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .find(|line| line.starts_with("object"));
    assert!(
        object.is_some_and(|line| line.starts_with("object<K, V>(t: { [K]: V }?) -> { [K]: V }")),
        "{json}"
    );
    assert_eq!(
        named("types", "ConnectionQuality")["properties"],
        json!(["[string]: unknown"])
    );
    let chunk = named("types", "EntityChunk");
    let columns = json!("[EntityComponentKey]: { [string]: { unknown } }");
    assert!(
        chunk["properties"].as_array().unwrap().contains(&columns),
        "{chunk}"
    );
    for kind in ["globals", "types"] {
        for name in f.call("get_api", json!({ "kind": kind }))["names"]
            .as_array()
            .unwrap()
        {
            let entry = named(kind, name.as_str().unwrap());
            for group in ["properties", "methods"] {
                for line in entry[group].as_array().into_iter().flatten() {
                    let shape = line.as_str().unwrap().split(" — ").next().unwrap();
                    for (open, close) in [('{', '}'), ('(', ')'), ('[', ']')] {
                        let count = |bracket| shape.matches(bracket).count();
                        assert_eq!(count(open), count(close), "{name}: {shape}");
                    }
                }
            }
        }
    }
}

#[test]
fn api_member_returns_full_details() {
    let f = Fixture::new();
    let full = f.call("get_api", json!({"name": "PointLight", "member": "Range"}));
    assert_eq!(full["member"][0]["valueType"], "number", "{full}");
    assert!(full["member"][0]["threadSafety"].is_string());
    let refused = |args: Value| f.host.mcp_call("get_api", &args).unwrap_err().to_string();
    assert!(refused(json!({"name": "PointLight", "member": "Rang"})).contains("Range"));
    assert!(refused(json!({"name": "Vector3"})).contains("dataTypes"));
}

#[test]
fn api_console_and_pagination_discoverable() {
    let f = Fixture::new();
    let list = f.call("get_api", json!({}));
    let has = |list: &Value, name: &str| list.as_array().unwrap().iter().any(|held| held == name);
    assert!(has(&list["creatable"], "Object") && !has(&list["creatable"], "Instance"));
    assert!(has(&list["names"], "Instance"));
    assert!(has(
        &f.call("get_api", json!({"kind":"globals"}))["names"],
        "task"
    ));
    let shape = f.call("get_api", json!({"kind":"enums","name":"Shape"}));
    assert!(shape["items"]["Block"].is_number(), "{shape}");
    assert!(
        f.call("get_api", json!({"kind":"dataTypes","name":"Transform"}))["properties"].is_array()
    );
    let page = f.call("get_scene", json!({"limit":2}));
    assert_eq!(page["instances"].as_array().unwrap().len(), 2);
    assert_eq!(page["nextOffset"], 2);
    for i in 0..300 {
        f.host.push_output(&format!("line {i}"));
    }
    let log = f.call("get_console", json!({}));
    assert_eq!(log["entries"].as_array().unwrap().len(), 256);
    assert_eq!(log["truncated"], true);
    assert!(
        f.call("get_console", json!({"after":log["cursor"]}))["entries"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        f.host
            .poll()
            .iter()
            .filter(|e| e["kind"] == "output")
            .count(),
        300,
        "MCP must not consume UI logs"
    );
}
#[test]
fn inspection_code_is_noop() {
    let f = Fixture::new();
    f.call("edit_scene", json!({"label":"Script","operations":[{"op":"create","class":"Script","properties":{"Source":"error('must not run while authoring')"}}]}));
    f.call("save_project", json!({}));
    let before = f.host.project.borrow().document().to_astx().unwrap();
    let history = f.host.project.borrow().document().history().len();
    f.call(
        "execute_astra",
        json!({"label":"Inspect","code":"print(world.Name)"}),
    );
    assert_eq!(
        f.host.project.borrow().document().to_astx().unwrap(),
        before
    );
    assert_eq!(f.host.project.borrow().document().history().len(), history);
    assert!(!f.host.project.borrow().document().is_dirty());
}

#[test]
fn reparent_delete_cycle_atomic() {
    let f = Fixture::new();
    let result = f.call(
        "edit_scene",
        json!({"label":"Structure","operations":[
            {"op":"create","class":"Object","key":"model"},
            {"op":"create","class":"Object","recipe":"Block","key":"part"},
            {"op":"reparent","id":"part","parent":"model"}
        ]}),
    );
    let model = result["keys"]["model"].as_u64().unwrap();
    let part = result["keys"]["part"].as_u64().unwrap();
    assert_eq!(f.call("get_instance", json!({"id":part}))["parent"], model);
    let before = f.host.project.borrow().document().to_astx().unwrap();
    assert!(
        f.host
            .mcp_call(
                "edit_scene",
                &json!({"label":"Cycle","operations":[
                    {"op":"set","id":part,"properties":{"Name":"Wrong"}},
                    {"op":"reparent","id":model,"parent":part}
                ]})
            )
            .is_err()
    );
    assert_eq!(
        f.host.project.borrow().document().to_astx().unwrap(),
        before
    );
    f.call(
        "edit_scene",
        json!({"label":"Delete","operations":[{"op":"delete","id":model}]}),
    );
    assert!(
        f.host
            .project
            .borrow()
            .document()
            .arena()
            .get(part)
            .is_none()
    );
    f.call("undo", json!({}));
    assert_eq!(f.call("get_instance", json!({"id":part}))["parent"], model);
}

fn deferred(host: &StudioHost, tool: &str, args: &Value, between: impl FnOnce()) -> Value {
    let poll = |state| host.poll_tool(tool, args, Some("tester"), state);
    let Reply::Pending(mut pending) = poll(None) else {
        panic!("{tool} blocked the first poll");
    };
    between();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        assert!(std::time::Instant::now() < deadline);
        match poll(Some(pending)) {
            Reply::Ready(answer) => return answer.unwrap(),
            Reply::Pending(next) => pending = next,
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn import_yields_and_reports_each_file_once() {
    let f = Fixture::new();
    let path = f.root.join("Brick.png");
    image::RgbaImage::new(8, 8).save(&path).unwrap();
    let missing = f.root.join("Missing.png");
    let args = json!({"paths": [path, missing, path], "folder":"ui"});
    let answer = deferred(&f.host, "import_assets", &args, || {
        assert!(f.host.agent_steps().is_empty());
    });
    let result: Value =
        serde_json::from_str(answer["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(result["imported"].as_array().unwrap().len(), 2);
    assert_eq!(
        result["imported"][0]["contentId"],
        "asset://Images/ui/Brick.png"
    );
    assert_eq!(
        result["imported"][1]["contentId"],
        "asset://Images/ui/Brick (2).png"
    );
    assert_eq!(result["failed"].as_array().unwrap().len(), 1);
    assert_eq!(result["failed"][0]["path"], json!(missing));
    assert_eq!(f.host.agent_steps().len(), 1);
}

#[test]
fn preview_returns_png() {
    let mut f = Fixture::new();
    f.call("edit_scene",json!({"label":"Preview","operations":[{"op":"create","class":"Object","recipe":"Block","physics":"Static","properties":{"Geometry.Size":[8,8,8],"Renderable.Color":[255,0,0]}}]}));
    drop(f.lease.take());
    let args = json!({"width":128,"height":96,"view":"Front"});
    let image = Fixture::png(deferred(&f.host, "render_scene", &args, || {
        f.call("undo", json!({}));
    }));
    assert_eq!(image.dimensions(), (128, 96));
    assert!(
        image
            .pixels()
            .any(|p| u16::from(p[0]) > u16::from(p[1]) + 30),
        "red authored part must appear in engine pixels"
    );
}

#[test]
fn preview_ids_and_presets() {
    let f = Fixture::new();
    let built = f.call(
            "edit_scene",
            json!({"label":"Preview subjects","operations":[
                {"op":"create","class":"Object","recipe":"Block","physics":"Static","key":"hole","properties":{"Position":[0,8,80],"Geometry.Size":[4,4,4]}},
                {"op":"create","class":"Object","key":"house"},
                {"op":"create","class":"Object","recipe":"Block","physics":"Static","parent":"house","properties":{"Position":[-80,8,0],"Geometry.Size":[24,6,10],"Renderable.Color":[255,0,0]}},
                {"op":"create","class":"Object","recipe":"Block","physics":"Static","key":"blue","properties":{"Position":[80,8,0],"Geometry.Size":[8,16,4],"Renderable.Color":[0,0,255]}}
            ]}),
        );
    let hole = built["keys"]["hole"].as_u64().unwrap();
    let house = built["keys"]["house"].as_u64().unwrap();
    let blue = built["keys"]["blue"].as_u64().unwrap();
    f.call(
        "edit_scene",
        json!({"label":"Leave an ID gap","operations":[{"op":"delete","id":hole}]}),
    );

    let views = ["Right", "Front", "Top", "Perspective"]
        .map(|view| f.render(json!({"ids":[house],"view":view,"width":160,"height":120})));
    for image in &views {
        assert!(
            image
                .pixels()
                .any(|pixel| u16::from(pixel[0]) > u16::from(pixel[2]) + 30),
            "the requested live model ID was not framed around its red part"
        );
    }
    for left in 0..views.len() {
        for right in left + 1..views.len() {
            assert_ne!(
                views[left].as_raw(),
                views[right].as_raw(),
                "{} and {} returned the same camera pose",
                ["Right", "Front", "Top", "Perspective"][left],
                ["Right", "Front", "Top", "Perspective"][right]
            );
        }
    }

    let blue_image = f.render(json!({"ids":[blue],"view":"Front","width":160,"height":120}));
    assert!(
        blue_image
            .pixels()
            .any(|pixel| u16::from(pixel[2]) > u16::from(pixel[0]) + 30),
        "the requested blue live ID was not framed"
    );
}

#[test]
fn preview_settles_long_glide() {
    let f = Fixture::new();
    let built = f.call(
        "edit_scene",
        json!({"label":"Large scene","operations":[
            {"op":"create","class":"Object","recipe":"Block","physics":"Static","properties":{
                "Position":[0,-2,0],"Geometry.Size":[5000,4,5000],
                "Renderable.Color":[120,120,120]}},
            {"op":"create","class":"Object","recipe":"Block","physics":"Static","key":"subject","properties":{
                "Position":[1500,8,1500],"Geometry.Size":[12,12,12],
                "Renderable.Color":[255,0,0]}}
        ]}),
    );
    let subject = built["keys"]["subject"].as_u64().unwrap();

    let image = f.render(json!({"ids":[subject],"width":160,"height":120}));
    let red = image
        .pixels()
        .filter(|p| {
            u16::from(p[0]) > u16::from(p[1]) + 30 && u16::from(p[0]) > u16::from(p[2]) + 30
        })
        .count();
    assert!(
        red * 50 > image.pixels().len(),
        "the subject covered {red}/{} pixels; the camera never finished its glide",
        image.pixels().len()
    );
}

#[test]
fn ids_stable_after_delete() {
    let f = Fixture::new();
    let built = f.call(
        "edit_scene",
        json!({"label":"Three","operations":[
            {"op":"create","class":"Object","recipe":"Block","name":"First","key":"a"},
            {"op":"create","class":"Object","recipe":"Block","name":"Second","key":"b"},
            {"op":"create","class":"Object","recipe":"Block","name":"Third","key":"c"}
        ]}),
    );
    let first = built["keys"]["a"].as_u64().unwrap();
    f.host
        .invoke("document.select", &json!({ "ids": [first] }))
        .unwrap();
    f.host.command("delete", &json!({})).unwrap();
    let third = f.call("get_scene", json!({ "query": "Third" }))["instances"][0]["id"]
        .as_u64()
        .unwrap();
    f.call(
            "edit_scene",
            json!({"label":"Rename","operations":[{"op":"set","id":third,"properties":{"Name":"Renamed"}}]}),
        );
    let names: Vec<String> = f.call("get_scene", json!({ "query": "" }))["instances"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["class"] == "Object")
        .map(|node| node["name"].as_str().unwrap().to_owned())
        .collect();
    assert!(
        names.contains(&"Second".to_owned()),
        "the wrong part was renamed: {names:?}"
    );
    assert!(names.contains(&"Renamed".to_owned()), "{names:?}");
}

#[test]
fn preview_looks_from_chosen_camera() {
    let f = Fixture::new();
    f.call(
        "edit_scene",
        json!({"label":"Two blocks","operations":[
            {"op":"create","class":"Object","recipe":"Block","physics":"Static","properties":{"Position":[-200,8,0],"Geometry.Size":[16,16,16],"Renderable.Color":[255,0,0]}},
            {"op":"create","class":"Object","recipe":"Block","physics":"Static","properties":{"Position":[200,8,0],"Geometry.Size":[16,16,16],"Renderable.Color":[0,0,255]}}
        ]}),
    );
    let share = |image: &image::RgbaImage, red: bool| {
        let hits = image
            .pixels()
            .filter(|p| {
                let (r, g, b) = (p[0], p[1], p[2]);
                let (main, other) = if red { (r, b) } else { (b, r) };
                main > 120 && other < 60 && g < 60
            })
            .count();
        hits as f32 / (image.width() * image.height()) as f32
    };
    let at_red =
        f.render(json!({"width":96,"height":64,"camera":{"eye":[-200,10,30],"focus":[-200,8,0]}}));
    let at_blue =
        f.render(json!({"width":96,"height":64,"camera":{"eye":[200,10,30],"focus":[200,8,0]}}));
    assert!(share(&at_red, true) > 0.2 && share(&at_red, false) < 0.01);
    assert!(share(&at_blue, false) > 0.2 && share(&at_blue, true) < 0.01);
    assert!(
        f.host
            .mcp_call("render_scene", &json!({"camera":{"eye":[0,0]}}))
            .is_err()
    );
}

#[test]
fn agent_edits_rust_game_source() {
    let f = Fixture::new();
    crate::home::projects::make_rust(&f.root).unwrap();
    let language = f.host.mcp_call("project_language", &json!({})).unwrap();
    assert!(language.to_string().contains("rust"), "{language}");
    assert_eq!(f.call("get_scene", json!({"limit": 1}))["language"], "rust");
    let listed = f.call("list_code", json!({}));
    let paths: Vec<&str> = listed["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|file| file["path"].as_str())
        .collect();
    assert!(paths.contains(&"game/src/server.rs"), "{paths:?}");
    let server = f.call("read_code", json!({"path": "game/src/server.rs"}));
    assert!(server["text"].as_str().unwrap().contains("pub fn install"));
    let made = f.call(
        "create_code",
        json!({"parent": "game/src/server.rs", "name": "Doors"}),
    );
    assert_eq!(made["created"], "game/src/server/doors.rs");
    let parent = std::fs::read_to_string(f.root.join("game/src/server.rs")).unwrap();
    assert!(parent.contains("mod doors;") && parent.contains("doors::install(app)?;"));
    f.call(
        "write_code",
        json!({"path": "game/src/server/doors.rs", "text": "// doors\n"}),
    );
    assert_eq!(
        std::fs::read_to_string(f.root.join("game/src/server/doors.rs")).unwrap(),
        "// doors\n"
    );
    let at_root = f.call("create_code", json!({"parent": "game/src", "name": "loot"}));
    assert_eq!(at_root["created"], "game/src/loot.rs");
    assert!(f.call("code_problems", json!({}))["files"].is_array());
    let light = f.call("get_api", json!({"kind": "classes", "name": "PointLight"}));
    assert_eq!(
        light["rust"]["members"]["Brightness"], "LightMut::set_brightness",
        "{light}"
    );
    assert!(
        light["rust"]["views"]
            .to_string()
            .contains("scene.light_mut(handle)?"),
        "{light}"
    );
    assert!(
        f.host
            .mcp_call("read_code", &json!({"path": "game/src/nowhere.rs"}))
            .is_err()
    );
}

#[test]
fn answer_agent_records_steps_per_agent() {
    let f = Fixture::new();
    let edit = json!({"label": "Place the pins", "operations": [{"op": "create", "class": "Object", "recipe": "Block"}]});
    f.host
        .answer_agent("get_scene", &json!({"limit": 1}), Some("claude-code"))
        .unwrap();
    f.host
        .answer_agent("edit_scene", &edit, Some("claude-code"))
        .unwrap();
    assert!(
        f.host
            .answer_agent(
                "read_code",
                &json!({"path": "game/src/nowhere.rs"}),
                Some("codex-mcp-client")
            )
            .is_err()
    );
    f.host
        .answer_agent("project_language", &json!({}), None)
        .unwrap();
    f.host
        .answer_agent("get_scene", &json!({"limit": 1}), None)
        .unwrap();

    let steps: Vec<_> = f
        .host
        .agent_steps()
        .into_iter()
        .map(|step| (step.index, step.agent, step.tool, step.subject, step.failed))
        .collect();
    let text = |text: &str| text.to_owned();
    assert_eq!(
        steps,
        [
            (1, text("Claude Code"), text("get_scene"), None, false),
            (
                2,
                text("Claude Code"),
                text("edit_scene"),
                Some(text("Place the pins")),
                false
            ),
            (
                3,
                text("Codex"),
                text("read_code"),
                Some(text("nowhere.rs")),
                true
            ),
            (4, text("Agent"), text("get_scene"), None, false),
        ]
    );
    let activity = f.host.agents_activity();
    assert_eq!(activity.served, 4);
    let names: Vec<_> = activity
        .agents
        .iter()
        .map(|agent| agent.name.as_str())
        .collect();
    assert_eq!(names, ["Claude Code", "Codex", "Agent"]);
    assert!(
        activity
            .agents
            .iter()
            .all(|agent| agent.since_millis.is_some() && agent.tasks == 0)
    );
}

#[test]
fn agent_presence_counts_owned_tasks() {
    use crate::tasks::{Commit, Owner, Spec, TaskContext, TaskError};
    let f = Fixture::new();
    f.host
        .answer_agent("get_scene", &json!({"limit": 1}), Some("claude-code"))
        .unwrap();
    for owner in [
        Owner::Agent("Claude Code".into()),
        Owner::Agent("Builder".into()),
        Owner::Studio,
    ] {
        f.host.tasks.borrow_mut().run(
            Spec::new("test", "Shaping terrain").owner(owner),
            |_: &StudioHost| -> Result<fn(&TaskContext) -> Result<(), TaskError>, TaskError> {
                Err("refused".into())
            },
            |_: &StudioHost, ()| Ok(Commit::done()),
        );
    }
    let presence = |host: &StudioHost| -> Vec<(String, bool, usize)> {
        host.agents_activity()
            .agents
            .into_iter()
            .map(|agent| (agent.name, agent.since_millis.is_some(), agent.tasks))
            .collect()
    };
    assert_eq!(
        presence(&f.host),
        [
            ("Claude Code".to_owned(), true, 1),
            ("Builder".to_owned(), false, 1)
        ]
    );
    f.host.pump_tasks();
    assert_eq!(presence(&f.host), [("Claude Code".to_owned(), true, 0)]);
}

#[test]
fn astra_project_has_no_rust_code_for_agent() {
    let f = Fixture::new();
    assert_eq!(
        f.call("get_scene", json!({"limit": 1}))["language"],
        "astra"
    );
    assert_eq!(f.call("list_code", json!({}))["files"], json!([]));
    assert!(
        f.host
            .mcp_call("write_code", &json!({"path": "a.rs", "text": ""}))
            .is_err()
    );
}

#[test]
fn edit_scene_composes_on_every_host() {
    use asterune_game_core::instance::object::ComponentKind;
    let f = Fixture::new();
    f.host.poll();
    let lighting = {
        let project = f.host.project.borrow();
        let arena = project.document().arena();
        arena
            .iter()
            .find(|node| node.class == ClassId::Environment)
            .map(|node| node.id)
            .unwrap()
    };
    let result = f.call(
        "edit_scene",
        json!({"label":"Compose","operations":[
            {"op":"create","class":"ScreenGui","key":"hud"},
            {"op":"create","class":"Frame","parent":"hud","key":"card"},
            {"op":"component","id":"card","add":["Corner","Layout"]},
            {"op":"component","id":lighting,"add":["Bloom"]},
            {"op":"create","class":"Object","recipe":"TriggerZone","key":"zone"}
        ]}),
    );
    let card = result["keys"]["card"].as_u64().unwrap();
    let zone = result["keys"]["zone"].as_u64().unwrap();
    let project = f.host.project.borrow();
    let arena = project.document().arena();
    assert!(
        arena.has_builtin(card, ComponentKind::Corner)
            && arena.has_builtin(card, ComponentKind::Layout)
    );
    assert!(arena.has_builtin(lighting, ComponentKind::Bloom));
    assert!(
        arena
            .get(zone)
            .is_some_and(|node| node.name == "TriggerZone")
    );
    assert!(
        arena
            .object(zone)
            .unwrap()
            .collider
            .as_ref()
            .unwrap()
            .sensor
    );
}

#[test]
fn agent_instances_and_unlinks_scene() {
    let root = asterune_testkit::scratch_path("mcp-scene");
    crate::test_support::write_game(&root, "Scene Game", &["lobby"]);
    std::fs::create_dir_all(root.join("scenes/props")).unwrap();
    std::fs::write(
        root.join("scenes/props/Crate.json"),
        r#"{ "class": "Object", "id": "000000000002s", "children": [
            { "class": "Object", "id": "000000000002t", "name": "Lid",
              "components": { "@Geometry": { "Size": [4, 1, 4] } } }
        ] }"#,
    )
    .unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(crate::StudioProject::open(&root).unwrap());
    let call = |name: &str, args: Value| -> Value {
        let result = host.mcp_call(name, &args).unwrap();
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let places = call("list_scenes", json!({}));
    assert!(
        places.to_string().contains("props/Crate"),
        "every scene is listed: {places}"
    );

    let made = call("insert_scene", json!({ "key": "props/Crate" }));
    let id = made["id"].as_u64().expect("the instance's id");
    let lid = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        let node = arena.get(id).unwrap();
        assert_eq!(node.scene.as_ref().unwrap().source, "props/Crate");
        let parent = node.parent.and_then(|parent| arena.get(parent)).unwrap();
        assert_eq!(parent.name, "World", "into World, which holds the scene");
        arena
            .find_first_child(id, "Lid", false)
            .expect("its source's nodes")
    };
    let listed = call("get_scene", json!({ "query": "Crate" }));
    let linked = listed["instances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["id"] == json!(id))
        .expect("the copy is listed");
    assert_eq!(
        linked["linked"],
        json!({ "source": "props/Crate", "missing": false })
    );
    call(
        "edit_scene",
        json!({"label":"Widen the lid","operations":[
            {"op":"set","id":lid,"properties":{"Geometry.Size":[6,1,6]}}
        ]}),
    );
    call("save_project", json!({}));
    let text = std::fs::read_to_string(root.join("scenes/lobby/Crate.json")).unwrap();
    assert!(text.contains("\"source\": \"props/Crate\""), "{text}");
    assert!(text.contains("000000000002t"), "the lid's override: {text}");
    assert!(!text.contains("\"Lid\""), "not the source's nodes: {text}");

    let unlinked = call("unlink", json!({ "ids": [id] }));
    assert_eq!(unlinked["unlinked"], json!(1));
    call("save_project", json!({}));
    let text = std::fs::read_to_string(root.join("scenes/lobby/Crate.json")).unwrap();
    assert!(!text.contains("\"source\""), "{text}");
    assert!(text.contains("\"Lid\""), "its own content now: {text}");

    let deleted = call("delete_scene", json!({ "key": "props/Crate" }));
    assert_eq!(deleted["removed"], json!(["scenes/props/Crate.json"]));
    assert!(!root.join("scenes/props/Crate.json").exists());
    assert!(
        !call("list_scenes", json!({}))
            .to_string()
            .contains("props/Crate")
    );
    assert!(
        host.mcp_call("delete_scene", &json!({ "key": "lobby" }))
            .is_err(),
        "the open scene stays"
    );
    drop(host);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn agent_makes_scene_and_manages_overrides() {
    let root = asterune_testkit::scratch_path("mcp-make-scene");
    crate::test_support::write_game(&root, "Scene Game", &["lobby"]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(crate::StudioProject::open(&root).unwrap());
    let call = |name: &str, args: Value| -> Value {
        let result = host.mcp_call(name, &args).unwrap();
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let built = call(
        "edit_scene",
        json!({"label":"A bench","operations":[
            {"op":"create","class":"Object","key":"bench","properties":{"Name":"Bench"}},
            {"op":"create","class":"Object","recipe":"Block","physics":"Static","parent":"bench","key":"seat",
             "properties":{"Name":"Seat","Geometry.Size":[4,1,1]}}
        ]}),
    );
    let bench = built["keys"]["bench"].as_u64().unwrap();
    let seat = built["keys"]["seat"].as_u64().unwrap();

    let made = call("make_scene", json!({ "key": "props/Bench", "id": bench }));
    assert_eq!(made["key"], "props/Bench");
    let text = std::fs::read_to_string(root.join("scenes/props/Bench.json")).unwrap();
    assert!(
        text.contains("\"Seat\""),
        "the scene holds what was selected: {text}"
    );
    {
        let project = host.project.borrow();
        let node = project.document().arena().get(bench).unwrap();
        assert_eq!(node.scene.as_ref().unwrap().source, "props/Bench");
    }
    let none = call("scene_overrides", json!({ "id": seat }));
    assert_eq!(
        none["properties"],
        json!([]),
        "nothing overridden yet: {none}"
    );

    call(
        "edit_scene",
        json!({"label":"Longer","operations":[{"op":"set","id":seat,"properties":{"Geometry.Size":[6,1,1]}}]}),
    );
    let some = call("scene_overrides", json!({ "id": seat }));
    assert!(
        some["properties"].to_string().contains("Geometry.Size"),
        "{some}"
    );
    let shown = call("get_instance", json!({ "id": seat }));
    assert!(
        shown["properties"]
            .to_string()
            .contains("\"overridden\":true"),
        "get_instance marks the override: {shown}"
    );
    let reverted = call(
        "scene_overrides",
        json!({ "id": seat, "action": "revert", "property": "Geometry.Size" }),
    );
    assert_eq!(reverted["properties"], json!([]), "{reverted}");

    call(
        "edit_scene",
        json!({"label":"Longer","operations":[{"op":"set","id":seat,"properties":{"Geometry.Size":[8,1,1]}}]}),
    );
    let applied = call(
        "scene_overrides",
        json!({ "id": seat, "action": "apply", "property": "Geometry.Size" }),
    );
    assert_eq!(applied["scene"], "props/Bench", "{applied}");
    let text = std::fs::read_to_string(root.join("scenes/props/Bench.json")).unwrap();
    assert!(text.contains("[8, 1, 1]"), "the source has it now: {text}");
    let after = call("scene_overrides", json!({ "id": seat }));
    assert_eq!(
        after["properties"],
        json!([]),
        "no longer an override: {after}"
    );

    call("edit_in_context", json!({ "action": "start", "id": bench }));
    call(
        "edit_scene",
        json!({"label":"Wider","operations":[{"op":"set","id":seat,"properties":{"Geometry.Size":[10,1,1]}}]}),
    );
    let done = call("edit_in_context", json!({ "action": "done" }));
    assert_eq!(done["applied"], true, "{done}");
    let text = std::fs::read_to_string(root.join("scenes/props/Bench.json")).unwrap();
    assert!(
        text.contains("[10, 1, 1]"),
        "the source took the edit: {text}"
    );
    let after = call("scene_overrides", json!({ "id": seat }));
    assert_eq!(
        after["properties"],
        json!([]),
        "nothing is left an override: {after}"
    );

    call("save_project", json!({}));
    let uses = call("scene_dependencies", json!({}));
    let lobby = uses["scenes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|scene| scene["key"] == "lobby")
        .unwrap();
    assert_eq!(lobby["uses"], json!(["props/Bench"]), "{uses}");
    assert_eq!(uses["cycles"], json!([]));

    let found = call("find_references", json!({ "key": "props/Bench" }));
    assert!(
        found["references"]
            .to_string()
            .contains("\"how\":\"instance\""),
        "{found}"
    );
    let renamed = call(
        "rename_scene",
        json!({ "from": "props/Bench", "to": "props/Pew" }),
    );
    assert_eq!(renamed["to"], "props/Pew", "{renamed}");
    assert!(root.join("scenes/props/Pew.json").is_file());
    assert!(
        root.join("Shared/Assets.astra").is_file(),
        "the Assets module is written"
    );
    {
        let project = host.project.borrow();
        let arena = project.document().arena();
        let bench = *arena
            .ids_where(|node| node.name == "Bench" && node.scene.is_some())
            .first()
            .expect("the instance is still there");
        let node = arena.get(bench).unwrap();
        assert_eq!(node.scene.as_ref().unwrap().source, "props/Pew");
    }
    drop(host);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn single_file_scene_round_trips_as_document() {
    let root = asterune_testkit::scratch_path("mcp-file-scene");
    crate::test_support::write_game(&root, "Scene Game", &["lobby"]);
    std::fs::create_dir_all(root.join("scenes/props")).unwrap();
    std::fs::write(
        root.join("scenes/props/Crate.json"),
        r#"{ "class": "Object", "id": "000000000002s", "children": [
            { "class": "Object", "id": "000000000002t", "name": "Lid",
              "components": { "@Geometry": { "Size": [4, 1, 4] } } }
        ] }"#,
    )
    .unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(crate::StudioProject::open(&root).unwrap());
    let call = |name: &str, args: Value| -> Value {
        let result = host.mcp_call(name, &args).unwrap();
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    call("open_scene", json!({ "key": "props/Crate" }));
    for _ in 0..400 {
        host.pump_load();
        if host.project.borrow().scene_key() == Some("props/Crate")
            && !host.project.borrow().is_pending()
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(host.project.borrow().scene_key(), Some("props/Crate"));
    let lid = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        arena
            .iter()
            .find(|node| node.name == "Lid")
            .map(|node| node.id)
            .expect("the scene's content is the document")
    };
    call(
        "edit_scene",
        json!({"label":"Taller","operations":[{"op":"set","id":lid,"properties":{"Geometry.Size":[4,2,4]}}]}),
    );
    call("save_project", json!({}));
    let text = std::fs::read_to_string(root.join("scenes/props/Crate.json")).unwrap();
    assert!(text.contains("[4, 2, 4]"), "{text}");
    assert!(
        !root.join("scenes/props/Crate").exists(),
        "kept as one file: {text}"
    );
    drop(host);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn package_tool_lists_and_creates_packages() {
    let f = Fixture::new();
    let listed = f.call("packages", json!({}));
    assert_eq!(listed["packages"], json!([]));
    assert!(listed["available"].is_array());
    std::fs::create_dir_all(f.root.join("Shared/Doors")).unwrap();
    std::fs::write(f.root.join("Shared/Doors/Hinge.astra"), "return {}\n").unwrap();
    let made = f.call(
        "packages",
        json!({ "action": "make", "name": "@me/doors", "code": ["Shared/Doors"] }),
    );
    assert_eq!(
        made["message"], "Created @me/doors in packages/me/doors",
        "{made}"
    );
    let listed = f.call("packages", json!({ "action": "list" }));
    assert_eq!(listed["packages"][0]["name"], "@me/doors");
}

#[test]
fn packages_tool_adds_previews_and_switches() {
    let f = Fixture::new();
    let kit = f.root.parent().unwrap().join(format!(
        "{}-kit",
        f.root.file_name().unwrap().to_string_lossy()
    ));
    std::fs::create_dir_all(kit.join("Client")).unwrap();
    let manifest = |version: &str| {
        json!({ "name": "@me/kit", "version": version, "asterune": "*", "features": { "walk": { "description": "Walks", "slots": [] } } }).to_string()
    };
    std::fs::write(kit.join("package.json"), manifest("1.0.0")).unwrap();
    std::fs::write(kit.join("Client/Steps.client.astra"), "-- steps\n").unwrap();
    let path = kit.to_string_lossy().into_owned();
    let added = f.call("packages", json!({ "action": "add", "path": path }));
    assert_eq!(added["message"], "Added @me/kit 1.0.0", "{added}");

    std::fs::write(kit.join("package.json"), manifest("1.1.0")).unwrap();
    let previewed = f.call(
        "packages",
        json!({ "action": "preview", "name": "@me/kit" }),
    );
    assert_eq!(previewed["changes"][0]["to"], "1.1.0", "{previewed}");
    let lock = std::fs::read_to_string(f.root.join("asterune.lock")).unwrap();
    assert!(
        lock.contains("1.0.0") && !lock.contains("1.1.0"),
        "a preview writes nothing"
    );
    f.call("packages", json!({ "action": "update", "name": "@me/kit" }));

    let off = f.call(
        "packages",
        json!({ "action": "off", "target": "@me/kit/Client/Steps" }),
    );
    assert_eq!(off["message"], "@me/kit/Client/Steps is off", "{off}");
    let feature = f.call(
        "packages",
        json!({ "action": "feature", "feature": "@me/kit:walk", "on": true }),
    );
    assert!(
        feature["message"]
            .as_str()
            .unwrap()
            .contains("on for the project"),
        "{feature}"
    );
    let scene = f.call("get_scene", json!({ "limit": 1 }));
    let listed = &scene["packages"][0];
    assert_eq!(
        (listed["name"].as_str(), listed["version"].as_str()),
        (Some("@me/kit"), Some("1.1.0")),
        "{scene}"
    );
    assert_eq!(listed["off"], json!(["Client/Steps"]));
    assert_eq!(
        listed["features"],
        json!([{ "key": "@me/kit:walk", "on": true }])
    );
    f.call(
        "packages",
        json!({ "action": "on", "target": "@me/kit/Client/Steps" }),
    );
    f.call(
        "packages",
        json!({ "action": "feature", "feature": "@me/kit:walk", "on": false }),
    );
    let scene = f.call("get_scene", json!({ "limit": 1 }));
    assert_eq!(scene["packages"][0]["off"], json!([]));
    assert_eq!(scene["packages"][0]["features"][0]["on"], false);
    std::fs::remove_dir_all(kit).unwrap();
}

fn open(host: &StudioHost, key: &str) {
    host.mcp_call("open_scene", &json!({ "key": key })).unwrap();
    for _ in 0..400 {
        host.pump_load();
        if host.project.borrow().scene_key() == Some(key) && !host.project.borrow().is_pending() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("'{key}' did not open");
}

#[test]
fn package_scene_receives_overrides_and_context_edits() {
    let root = asterune_testkit::scratch_path("mcp-package-overrides");
    crate::test_support::write_game(&root, "Scene Game", &["lobby", "other"]);
    let _process = asterune_engine::GpuLease::acquire();
    {
        let host = StudioHost::new(crate::StudioProject::open(&root).unwrap());
        let call = |name: &str, args: Value| -> Value {
            let result = host.mcp_call(name, &args).unwrap();
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
        };
        for (place, scene) in [("lobby", "Bench"), ("other", "Table")] {
            open(&host, place);
            let built = call(
                "edit_scene",
                json!({"label":"A piece","operations":[
                    {"op":"create","class":"Object","key":"piece","properties":{"Name":"Piece"}},
                    {"op":"create","class":"Object","recipe":"Block","physics":"Static","parent":"piece",
                     "properties":{"Name":"Seat","Geometry.Size":[4,1,1]}}
                ]}),
            );
            let piece = built["keys"]["piece"].as_u64().unwrap();
            call("make_scene", json!({ "key": scene, "id": piece }));
            call("save_project", json!({}));
        }
        let made = call(
            "packages",
            json!({ "action": "make", "name": "@me/kit", "scenes": ["Bench"] }),
        );
        assert!(
            made["message"].as_str().unwrap().contains("@me/kit"),
            "{made}"
        );
    }
    let bench_file = root.join("packages/me/kit/scenes/Bench.json");
    let table_file = root.join("scenes/Table.json");
    assert!(bench_file.is_file() && !root.join("scenes/Bench.json").exists());

    let host = StudioHost::new(crate::StudioProject::open(&root).unwrap());
    let call = |name: &str, args: Value| -> Value {
        let result = host.mcp_call(name, &args).unwrap();
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let piece_and_seat = |host: &StudioHost| {
        let project = host.project.borrow();
        let arena = project.document().arena();
        let piece = arena
            .iter()
            .find(|node| node.name == "Piece")
            .map(|node| node.id)
            .unwrap();
        (piece, arena.find_first_child(piece, "Seat", false).unwrap())
    };
    open(&host, "lobby");
    let (piece, seat) = piece_and_seat(&host);
    call(
        "edit_scene",
        json!({"label":"Longer","operations":[{"op":"set","id":seat,"properties":{"Geometry.Size":[8,1,1]}}]}),
    );
    let applied = call(
        "scene_overrides",
        json!({ "id": seat, "action": "apply", "property": "Geometry.Size" }),
    );
    assert_eq!(applied["scene"], "@me/kit:Bench", "{applied}");
    let text = std::fs::read_to_string(&bench_file).unwrap();
    assert!(
        text.contains("[8, 1, 1]"),
        "the package's scene has it: {text}"
    );

    call("edit_in_context", json!({ "action": "start", "id": piece }));
    call(
        "edit_scene",
        json!({"label":"Wider","operations":[{"op":"set","id":seat,"properties":{"Geometry.Size":[10,1,1]}}]}),
    );
    let done = call("edit_in_context", json!({ "action": "done" }));
    assert_eq!(done["applied"], true, "{done}");
    let text = std::fs::read_to_string(&bench_file).unwrap();
    assert!(
        text.contains("[10, 1, 1]"),
        "the package's scene took the edit: {text}"
    );

    call("edit_in_context", json!({ "action": "start", "id": piece }));
    open(&host, "other");
    let (other_piece, other_seat) = piece_and_seat(&host);
    assert_eq!(
        other_piece, piece,
        "the other scene's instance has the same arena id"
    );
    call(
        "edit_scene",
        json!({"label":"Wider","operations":[{"op":"set","id":other_seat,"properties":{"Geometry.Size":[12,1,1]}}]}),
    );
    let table = std::fs::read_to_string(&table_file).unwrap();
    let done = host.mcp_call("edit_in_context", &json!({ "action": "done" }));
    assert!(done.is_err() || !done.unwrap().to_string().contains("\\\"applied\\\":true"));
    assert_eq!(
        std::fs::read_to_string(&table_file).unwrap(),
        table,
        "Table is not rewritten"
    );
    drop(host);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn agent_edits_adjacent_piece_and_saves_file() {
    let root = asterune_testkit::scratch_path("mcp-beside");
    crate::test_support::write_game(&root, "Beside Game", &["lobby"]);
    std::fs::create_dir_all(root.join("scenes/props")).unwrap();
    std::fs::write(
        root.join("scenes/props/Crate.json"),
        r#"{ "class": "Object", "id": "000000000002s", "children": [
            { "class": "Object", "id": "000000000002t", "name": "Lid",
              "components": { "@Geometry": { "Size": [4, 1, 4] } } }
        ] }"#,
    )
    .unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(crate::StudioProject::open(&root).unwrap());
    let call = |name: &str, args: Value| -> Value {
        let result = host.mcp_call(name, &args).unwrap();
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let beside = |listed: &Value| -> Value {
        listed["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|scene| scene["key"] == "props/Crate")
            .map(|scene| scene["beside"].clone())
            .unwrap()
    };

    let opened = call("open_beside", json!({ "key": "props/Crate" }));
    let id = opened["id"].as_u64().expect("the instance holding it");
    let listed = call("list_scenes", json!({}));
    assert_eq!(beside(&listed), json!({ "id": id, "dirty": false }));
    let lid = {
        let project = host.project.borrow();
        project
            .document()
            .arena()
            .find_first_child(id, "Lid", false)
            .expect("its content")
    };
    call(
        "edit_scene",
        json!({"label":"Widen the lid","operations":[
            {"op":"set","id":lid,"properties":{"Geometry.Size":[6,1,6]}}
        ]}),
    );
    assert_eq!(
        beside(&call("list_scenes", json!({})))["dirty"],
        json!(true)
    );
    call("save_project", json!({}));
    let text = std::fs::read_to_string(root.join("scenes/props/Crate.json")).unwrap();
    assert!(
        text.contains("\"Size\": [6, 1, 6]"),
        "the lid widened in its own file: {text}"
    );
    assert!(
        text.contains("000000000002t"),
        "the lid keeps its id: {text}"
    );
    assert!(
        !root.join("scenes/lobby/Crate.json").exists(),
        "the lobby holds none of it"
    );
    assert!(
        host.mcp_call("open_beside", &json!({ "key": "props/Crate" }))
            .is_err(),
        "a scene is open beside once"
    );

    let dirty = || beside(&call("list_scenes", json!({})))["dirty"].clone();
    call(
        "edit_scene",
        json!({"label":"A wall","operations":[
            {"op":"create","class":"Object","recipe":"Block","physics":"Static"}
        ]}),
    );
    assert_eq!(
        dirty(),
        json!(false),
        "an edit of the lobby leaves the crate saved"
    );
    call(
        "edit_scene",
        json!({"label":"Lid back","operations":[
            {"op":"set","id":lid,"properties":{"Geometry.Size":[4,1,4]}}
        ]}),
    );
    assert_eq!(dirty(), json!(true));
    call("undo", json!({}));
    assert_eq!(dirty(), json!(false), "undone, it is as its file holds it");

    let closed = call("close_beside", json!({ "key": "props/Crate" }));
    assert_eq!(beside(&closed), Value::Null);
    assert!(host.project.borrow().document().arena().get(id).is_none());
    drop(host);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn agent_adds_package_component() {
    let f = Fixture::new();
    crate::host::packages::package_action(&f.root, "add", "@asterune/character", "").unwrap();
    let host = StudioHost::new(crate::StudioProject::open(&f.root).unwrap());
    let edit = json!({"label":"Spawn","operations":[
        {"op":"create","class":"Object","recipe":"Block","key":"pad"},
        {"op":"component","id":"pad","add":["SpawnPoint"]}
    ]});
    assert!(
        f.host.mcp_call("edit_scene", &edit).is_err(),
        "a project opened without the package has no SpawnPoint"
    );
    let result = host.mcp_call("edit_scene", &edit).unwrap();
    let result: Value =
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    let pad = result["keys"]["pad"].as_u64().unwrap();
    let project = host.project.borrow();
    let arena = project.document().arena();
    let key = arena.component_key("SpawnPoint").unwrap();
    assert!(arena.has_component(pad, key));
}
