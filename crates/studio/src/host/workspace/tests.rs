use std::path::Path;

use asterune_game_core::HostBridge;
use asterune_game_core::instance::object::Recipe;
use asterune_game_core::reflection::Variant;
use serde_json::{Value, json};

use crate::host::StudioHost;

fn host(tag: &str) -> std::rc::Rc<StudioHost> {
    StudioHost::new(crate::test_support::scratch_project(
        &format!("studio-workspace-{tag}"),
        "Workspace",
    ))
}

fn material(root: &Path, name: &str, rgb: [u8; 3]) -> std::path::PathBuf {
    let folder = root.join("Materials").join(name);
    solid(&folder.join("color.png"), rgb);
    solid(&folder.join("normal.png"), [128, 128, 255]);
    std::fs::write(
        folder.join("material.json"),
        r#"{ "format": 1, "base": "Plastic", "maps": { "color": "color.png", "normal": "normal.png" } }"#,
    )
    .unwrap();
    folder.join("color.png")
}

fn solid(path: &Path, rgb: [u8; 3]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbaImage::from_pixel(16, 16, image::Rgba([rgb[0], rgb[1], rgb[2], 255]))
        .save(path)
        .unwrap();
}

fn render(host: &StudioHost, id: &Value) -> Value {
    for _ in 0..200 {
        let frame = host
            .invoke(
                "workspace.render",
                &json!({ "id": id, "width": 160, "height": 120 }),
            )
            .expect("render");
        if frame["loading"] == false {
            return frame;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the workspace's pictures never loaded");
}

fn tinted(frame: &Value, channel: usize) -> usize {
    let picture = asterune_engine::generated_image(frame["content"].as_str().unwrap())
        .expect("the frame is published");
    picture
        .2
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| {
            let own = i32::from(pixel[channel]);
            (0..3)
                .filter(|other| *other != channel)
                .all(|other| own > i32::from(pixel[other]) + 40)
        })
        .count()
}

fn point(value: &Value) -> glam::Vec3 {
    let at: Vec<f32> = serde_json::from_value(value.clone()).unwrap();
    glam::Vec3::from_slice(&at)
}

#[test]
fn repeated_asset_open_reuses_workspace_and_maps() {
    let host = host("open");
    let root = host.assets_root();
    material(&root, "Rock", [200, 40, 40]);
    solid(&root.join("Images/flat.png"), [0, 0, 0]);
    let opened = host
        .invoke(
            "workspace.open",
            &json!({ "asset": "asset://Materials/Rock" }),
        )
        .expect("open");
    assert_eq!(opened["kind"], "material");
    assert_eq!(opened["label"], "Rock");
    assert_eq!(
        opened["images"],
        json!([
            { "name": "color", "source": "asset://Materials/Rock/color.png" },
            { "name": "normal", "source": "asset://Materials/Rock/normal.png" },
        ])
    );
    assert_eq!(
        opened["settings"]["show"],
        json!({ "bounds": true, "grid": true, "lightRanges": false, "navAreas": false, "soundRanges": false }),
        "a workspace starts with the grid and the asset's box"
    );
    assert_eq!(
        opened["settings"]["look"]["studio"], true,
        "lit by the studio light"
    );
    let again = host
        .invoke(
            "workspace.open",
            &json!({ "asset": "asset://Materials/Rock" }),
        )
        .expect("open again");
    assert_eq!(again["id"], opened["id"]);

    let refused = host
        .invoke(
            "workspace.open",
            &json!({ "asset": "asset://Images/flat.png" }),
        )
        .expect_err("an image is not a workspace");
    assert_eq!(refused.code, "refused");
    let missing = host
        .invoke(
            "workspace.open",
            &json!({ "asset": "asset://Materials/Gone" }),
        )
        .expect_err("not in the project");
    assert_eq!(missing.code, "missing");

    let id = &opened["id"];
    let settings = host
        .invoke(
            "workspace.setShow",
            &json!({ "id": id, "name": "grid", "on": false }),
        )
        .expect("show");
    assert_eq!(settings["show"]["grid"], false);
    assert_eq!(
        host.invoke(
            "workspace.setShow",
            &json!({ "id": id, "name": "gizmos", "on": true })
        )
        .expect_err("no such switch")
        .code,
        "malformed"
    );
    let settings = host
        .invoke(
            "workspace.setLook",
            &json!({ "id": id, "sunElevation": 200.0 }),
        )
        .expect("look");
    assert_eq!(
        settings["look"]["sunElevation"], 89.0,
        "kept above the horizon"
    );
    assert_eq!(
        host.invoke("workspace.close", &json!({ "id": id }))
            .unwrap(),
        true
    );
    assert_eq!(
        host.invoke("workspace.close", &json!({ "id": id }))
            .unwrap(),
        false
    );
}

#[test]
fn material_workspace_tracks_file_changes() {
    let _gpu = asterune_engine::GpuLease::acquire();
    let host = host("material");
    {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let block = document.insert_object(Recipe::Block, None).unwrap();
        document
            .set_reflected_property(block, "Renderable.Color", Variant::Color([0.0, 1.0, 0.0]))
            .unwrap();
    }
    let color = material(&host.assets_root(), "Paint", [230, 20, 20]);
    let opened = host
        .invoke(
            "workspace.open",
            &json!({ "asset": "asset://Materials/Paint" }),
        )
        .expect("open");
    let id = &opened["id"];
    host.invoke(
        "workspace.setShow",
        &json!({ "id": id, "name": "grid", "on": false }),
    )
    .expect("show");
    let red = render(&host, id);
    assert!(tinted(&red, 0) > 500, "the ball and block wear the red map");
    assert_eq!(tinted(&red, 1), 0, "nothing of the place shows");
    let still = render(&host, id);
    assert_eq!(
        still["content"], red["content"],
        "nothing changed, the same frame"
    );

    std::thread::sleep(std::time::Duration::from_millis(20));
    solid(&color, [20, 20, 230]);
    std::thread::sleep(std::time::Duration::from_millis(300));
    let blue = render(&host, id);
    assert_ne!(blue["content"], red["content"]);
    assert!(
        tinted(&blue, 2) > tinted(&red, 2) + 500,
        "the new map shows (the sky is blue too)"
    );
    assert_eq!(tinted(&blue, 0), 0, "the old one is gone");
}

#[test]
fn object_workspace_follows_edits_and_camera() {
    let _gpu = asterune_engine::GpuLease::acquire();
    let host = host("object");
    let block = {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let block = document.insert_object(Recipe::Block, None).unwrap();
        document
            .set_reflected_property(block, "Renderable.Color", Variant::Color([0.0, 0.9, 0.0]))
            .unwrap();
        block
    };
    let opened = host
        .invoke("workspace.open", &json!({ "object": block }))
        .expect("open");
    assert_eq!(opened["kind"], "object", "a block is not an editable mesh");
    assert_eq!(opened["object"], block);
    let id = &opened["id"];
    let green = render(&host, id);
    assert!(tinted(&green, 1) > 500, "the block shows");

    host.project
        .borrow_mut()
        .document_mut()
        .set_reflected_property(block, "Renderable.Color", Variant::Color([0.9, 0.0, 0.0]))
        .unwrap();
    let red = render(&host, id);
    assert!(tinted(&red, 0) > 500, "an edit in the place shows");
    assert_eq!(tinted(&red, 1), 0);

    let focus = point(&red["focus"]);
    let camera = |action: Value| {
        let mut request = json!({ "id": id });
        request
            .as_object_mut()
            .unwrap()
            .extend(action.as_object().unwrap().clone());
        host.invoke("workspace.camera", &request).expect("camera");
        render(&host, id)
    };
    let orbited = camera(json!({ "action": "orbit", "dx": 120.0, "dy": 0.0 }));
    assert!(
        point(&orbited["eye"]).distance(point(&red["eye"])) > 0.5,
        "orbit moves the eye"
    );
    assert!(
        point(&orbited["focus"]).distance(focus) < 1e-3,
        "about the focus"
    );
    let reach = |frame: &Value| point(&frame["eye"]).distance(point(&frame["focus"]));
    let closer = camera(json!({ "action": "zoom", "amount": 2.0 }));
    assert!(
        reach(&closer) < reach(&orbited) * 0.9,
        "the wheel forward comes closer"
    );
    let top = camera(json!({ "action": "view", "preset": "Top" }));
    let from = point(&top["eye"]) - point(&top["focus"]);
    assert!(
        from.y > 0.0 && from.x.abs().max(from.z.abs()) < from.y * 0.05,
        "looks down: {from}"
    );
    let flat = camera(json!({ "action": "projection", "orthographic": true }));
    assert_eq!(flat["orthographic"], true);

    let mut project = host.project.borrow_mut();
    project.document_mut().delete([block]).unwrap();
    drop(project);
    let gone = host
        .invoke(
            "workspace.render",
            &json!({ "id": id, "width": 160, "height": 120 }),
        )
        .expect_err("its Object was deleted");
    assert_eq!(gone.code, "refused");
}
