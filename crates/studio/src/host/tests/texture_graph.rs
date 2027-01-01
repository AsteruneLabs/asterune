use std::collections::BTreeSet;
use std::sync::Mutex;

use asterune_game_core::assets::{self, AssetError, AssetKind, AssetPath, ImageGenerator};
use asterune_game_core::instance::object::{ComponentKind, Recipe};

use super::*;

static MADE: Mutex<BTreeSet<Vec<u8>>> = Mutex::new(BTreeSet::new());
const LATE_PICTURE: &str = "asset://volumes/Late.ktx2";
const GREEN: [u8; 4] = [0, 255, 0, 255];

inventory::submit! {
    ImageGenerator {
        kind: AssetKind::VolumeTexture,
        generate: |_, file, _| {
            if !MADE.lock().unwrap().contains(file) {
                return Err(AssetError::StillMaking);
            }
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(8, 8, image::Rgba(GREEN))
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            Ok(bytes.into_inner())
        },
    }
}

fn make_late(name: &str) {
    MADE.lock().unwrap().insert(name.into());
    assets::note_made();
}

fn project_with_late(name: &str) -> StudioProject {
    let project = scratch_project(name);
    let volumes = crate::library::root(&project).join("volumes");
    std::fs::create_dir_all(&volumes).unwrap();
    std::fs::write(volumes.join("Late.ktx2"), name).unwrap();
    project
}

fn late_graph(name: &str) -> std::rc::Rc<StudioHost> {
    let host = StudioHost::new(project_with_late(name));
    host.invoke(
        "texgraph.create",
        &json!({ "name": "Late", "template": "Blank" }),
    )
    .unwrap();
    host.invoke(
        "texgraph.edit",
        &json!({ "label": "Read", "edits": [
            { "op": "settings", "width": 16, "height": 16 },
            { "op": "add", "kind": "Image", "at": [0, 0], "values": { "image": LATE_PICTURE } },
            { "op": "add", "kind": "Output", "at": [200, 0], "from": 2, "values": { "name": "Made" } },
        ] }),
    )
    .unwrap();
    host
}

fn output(host: &StudioHost) -> serde_json::Value {
    let view = host.invoke("texgraph.view", &json!({})).unwrap();
    let nodes = view["nodes"].as_array().unwrap();
    nodes
        .iter()
        .find(|node| node["output"] == "Made")
        .unwrap_or_else(|| panic!("no such output in {view}"))
        .clone()
}

fn run_to_its_end(host: &StudioHost, task: u64) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while host.tasks.borrow().is_live(task) {
        assert!(std::time::Instant::now() < until, "the task finishes");
        host.pump_tasks();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let record = host.tasks.borrow().record(task).unwrap();
    assert_eq!(
        record.state,
        crate::tasks::State::Done,
        "{:?}",
        record.error
    );
}

fn first_pixel(host: &StudioHost, content: &str) -> [u8; 4] {
    let path = AssetPath::parse(content).unwrap().join(&host.assets_root());
    image::open(path).unwrap().to_rgba8().get_pixel(0, 0).0
}

#[test]
fn graph_thumbnails_and_previews_arrive_after_generation() {
    let host = late_graph("graph-late-thumbnails");
    let late = output(&host);
    assert!(
        late["thumbnail"].is_null() && late["issue"].is_null(),
        "{late}"
    );
    let source = host
        .invoke("texgraph.show", &json!({ "node": late["id"] }))
        .unwrap();
    let show = || {
        host.invoke(
            "image.show",
            &json!({ "source": source, "slot": "main", "channel": "rgb", "exposure": 0.0, "tiled": false }),
        )
        .unwrap()
    };
    host.pump_texture_graphs();
    assert_eq!(show()["ready"], false);

    make_late("graph-late-thumbnails");
    host.pump_texture_graphs();
    assert!(output(&host)["thumbnail"].is_string());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while show()["ready"] == false {
        assert!(std::time::Instant::now() < until, "the 2D view gets it");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let pixel = host
        .invoke("image.pixel", &json!({ "source": source, "x": 3, "y": 3 }))
        .unwrap();
    assert_eq!(pixel["rgba"], json!([0.0, 1.0, 0.0, 1.0]));
}

#[test]
fn pending_export_preserves_concurrent_edits() {
    let host = late_graph("graph-late-export");
    let export = host
        .invoke(
            "texgraph.export",
            &json!({ "outputs": ["Made"], "format": "Png" }),
        )
        .unwrap();
    assert_eq!(export["kind"], "pending", "{export}");
    host.invoke(
        "texgraph.edit",
        &json!({ "label": "Seed", "edits": [{ "op": "settings", "seed": 41 }] }),
    )
    .unwrap();

    make_late("graph-late-export");
    run_to_its_end(&host, export["task"].as_u64().unwrap());
    let view = host.invoke("texgraph.view", &json!({})).unwrap();
    assert_eq!(view["seed"], 41);
    let exported = &view["exports"][0];
    assert_eq!(exported["stale"], true, "made before the edit: {exported}");
    assert_eq!(
        first_pixel(&host, exported["file"].as_str().unwrap()),
        GREEN
    );
}

#[test]
fn material_bake_waits_for_maps() {
    let mut project = project_with_late("bake-late-map");
    let document = project.document_mut();
    let target = document.insert_object(Recipe::Block, None).unwrap();
    document
        .edit("texture", |arena| {
            arena.edit_builtin(target, ComponentKind::Renderable, |object| {
                let look = object.renderable.as_mut().unwrap();
                look.color = [1.0; 4];
                look.texture = Some(LATE_PICTURE.into());
            });
            Ok(())
        })
        .unwrap();
    let host = StudioHost::new(project);
    let path = host
        .invoke("bake.newMaterial", &json!({ "id": target, "run": false }))
        .unwrap()["path"]
        .clone();
    host.invoke(
        "bake.set",
        &json!({ "path": path, "changes": { "width": 16, "height": 16, "maps": ["Color"] } }),
    )
    .unwrap();
    let task = host.invoke("bake.run", &json!({ "path": path })).unwrap()["task"]
        .as_u64()
        .unwrap();
    make_late("bake-late-map");
    run_to_its_end(&host, task);
    let view = host.invoke("bake.view", &json!({ "path": path })).unwrap();
    let [red, green, blue, _] = first_pixel(&host, view["outputs"][0]["file"].as_str().unwrap());
    assert!(green > 200 && red < 40 && blue < 40, "{red} {green} {blue}");
}
