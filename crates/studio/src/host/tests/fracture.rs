use asterune_game_core::instance::object::Recipe;
use glam::Vec3;

use super::*;
use crate::document::fracture::{pieces_of, points_of};

fn wait(host: &StudioHost, task: u64) -> (crate::tasks::State, String) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while host.tasks.borrow().is_live(task) {
        assert!(std::time::Instant::now() < until, "the fracture finishes");
        host.pump_tasks();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let tasks = host.tasks.borrow();
    let record = tasks.record(task).unwrap();
    (record.state, record.error.clone().unwrap_or_default())
}

fn command(host: &StudioHost, command: Value) -> Value {
    host.invoke("document.command", &json!({ "command": command }))
        .unwrap()
}

fn command_err(host: &StudioHost, command: Value) -> bool {
    host.invoke("document.command", &json!({ "command": command }))
        .is_err()
}

fn pieces(host: &StudioHost, id: InstanceId) -> Vec<InstanceId> {
    pieces_of(host.project.borrow().document(), id)
}

fn block(project: &mut crate::StudioProject) -> InstanceId {
    use asterune_game_core::reflection::Variant;
    let document = project.document_mut();
    let id = document.insert_object(Recipe::Block, None).unwrap();
    document
        .set_reflected_property(id, "Geometry.Size", Variant::Vector3([4.0, 1.0, 2.0]))
        .unwrap();
    document
        .set_reflected_property(id, "Position", Variant::Vector3([0.0, 0.5, 0.0]))
        .unwrap();
    id
}

fn tool(host: &StudioHost, args: Value) -> Value {
    let answer = host.mcp_call("fracture", &args).unwrap();
    serde_json::from_str(answer["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn fracture_task_creates_single_undo_step() {
    let mut project = scratch_project("fracture-task");
    let id = block(&mut project);
    let host = StudioHost::new(project);

    let started = command(
        &host,
        json!({ "command": "fracture.apply", "id": id, "pieces": 6, "seed": 4 }),
    );
    assert_eq!(started["kind"], "pending", "{started}");
    assert_eq!(
        wait(&host, started["task"].as_u64().unwrap()).0,
        crate::tasks::State::Done
    );
    let first = pieces(&host, id);
    assert_eq!(first.len(), 6);

    let again = command(
        &host,
        json!({ "command": "fracture.apply", "id": first[0], "pattern": "Slices", "pieces": 2 }),
    );
    assert_eq!(
        wait(&host, again["task"].as_u64().unwrap()).0,
        crate::tasks::State::Done
    );
    let second = pieces(&host, id);
    assert_eq!(second.len(), 2);
    {
        let project = host.project.borrow();
        let settings = project
            .document()
            .arena()
            .object(id)
            .unwrap()
            .destructible()
            .unwrap()
            .clone();
        assert_eq!(
            (settings.pattern, settings.pieces, settings.seed),
            (2, 2, 4),
            "the settings it was cut with are kept"
        );
    }
    command(&host, json!({ "command": "undo" }));
    assert_eq!(
        pieces(&host, id),
        first,
        "one undo brings the earlier pieces back"
    );
}

#[test]
fn concurrent_transform_invalidates_fracture() {
    let mut project = scratch_project("fracture-moved");
    let id = block(&mut project);
    let host = StudioHost::new(project);
    let started = command(&host, json!({ "command": "fracture.apply", "id": id }));
    host.project
        .borrow_mut()
        .document_mut()
        .set_reflected_property(
            id,
            "Position",
            asterune_game_core::reflection::Variant::Vector3([0.0, 9.0, 0.0]),
        )
        .unwrap();
    let (state, error) = wait(&host, started["task"].as_u64().unwrap());
    assert_eq!(state, crate::tasks::State::Failed);
    assert!(error.contains("Block changed during fracture"), "{error}");
    assert!(pieces(&host, id).is_empty());
}

#[test]
fn agents_place_points_fracture_and_remove() {
    let mut project = scratch_project("fracture-agent");
    let id = block(&mut project);
    let host = StudioHost::new(project);

    assert_eq!(
        tool(&host, json!({ "action": "view", "id": id }))["fractured"],
        false
    );
    let refused = host.mcp_call(
        "fracture",
        &json!({ "action": "apply", "id": id, "pattern": "Points", "wait": true }),
    );
    assert!(refused.is_err(), "Points needs guide points");
    for x in [-1.0, 1.0] {
        tool(
            &host,
            json!({ "action": "addPoint", "id": id, "position": [x, 0.5, 0.0] }),
        );
    }
    assert_eq!(points_of(host.project.borrow().document(), id).len(), 2);
    tool(
        &host,
        json!({ "action": "apply", "id": id, "pattern": "Points", "wait": true }),
    );
    let view = tool(&host, json!({ "action": "view", "id": id }));
    assert_eq!(view["fractured"], true);
    assert_eq!(view["settings"]["pattern"], "Points");
    assert_eq!(view["pieces"].as_array().unwrap().len(), 2, "{view}");
    assert_eq!(view["points"][1]["position"], json!([1.0, 0.5, 0.0]));

    tool(&host, json!({ "action": "remove", "id": id }));
    assert!(pieces(&host, id).is_empty());
    assert_eq!(
        tool(&host, json!({ "action": "view", "id": id }))["fractured"],
        false
    );
}

#[test]
fn fracture_commands_send_edits_and_fill_tools_panel() {
    super::tasks::run_feature_spec(include_str!("fracture_feature.astra"), "fracture_feature");
}

#[test]
fn fracture_preview_restores_pieces_after_playback() {
    let mut project = scratch_project("fracture-preview");
    let id = block(&mut project);
    project
        .document_mut()
        .set_reflected_property(
            id,
            "Position",
            asterune_game_core::reflection::Variant::Vector3([0.0, 5.5, 0.0]),
        )
        .unwrap();
    let host = StudioHost::new(project);
    assert!(
        command_err(&host, json!({ "command": "fracture.preview", "id": id })),
        "not fractured yet"
    );
    command(
        &host,
        json!({ "command": "fracture.apply", "id": id, "pieces": 4, "background": false }),
    );
    let rest: Vec<(InstanceId, Vec3)> = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        pieces(&host, id)
            .into_iter()
            .map(|piece| (piece, arena.object(piece).unwrap().frame.position))
            .collect()
    };

    let mut preview = {
        let project = host.project.borrow();
        super::super::fracture::Preview::start(project.document(), id, None, 1.0).unwrap()
    };
    preview.wait().unwrap();
    assert_eq!(preview.frame_count(), 60);
    let (first, over) = preview.at(0.0);
    assert!(!over && first.len() == 4);
    assert!(preview.at(0.001).0.is_empty(), "a frame is sent once");
    let (last, _) = preview.at(0.99);
    for (piece, at) in &rest {
        let fell = last
            .iter()
            .find(|transform| transform.id == *piece)
            .unwrap();
        assert!(
            fell.position.y < at.y - 1.0,
            "{piece}: {} from {}",
            fell.position,
            at
        );
    }
    let (back, over) = preview.at(2.5);
    assert!(over, "over once the last frame has been held");
    for (piece, at) in &rest {
        assert_eq!(
            back.iter()
                .find(|transform| transform.id == *piece)
                .unwrap()
                .position,
            *at,
            "back where it was"
        );
    }
    let project = host.project.borrow();
    for (piece, at) in &rest {
        assert_eq!(
            project
                .document()
                .arena()
                .object(*piece)
                .unwrap()
                .frame
                .position,
            *at,
            "the document never moved"
        );
    }
}

#[test]
fn preview_command_plays_frames_simulated_off_main_thread() {
    let mut project = scratch_project("fracture-preview-host");
    let id = block(&mut project);
    project
        .document_mut()
        .set_reflected_property(
            id,
            "Position",
            asterune_game_core::reflection::Variant::Vector3([0.0, 5.5, 0.0]),
        )
        .unwrap();
    let host = StudioHost::new(project);
    command(
        &host,
        json!({ "command": "fracture.apply", "id": id, "pieces": 4, "background": false }),
    );
    let rest: Vec<(InstanceId, Vec3)> = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        pieces(&host, id)
            .into_iter()
            .map(|piece| (piece, arena.object(piece).unwrap().frame.position))
            .collect()
    };
    let answer = command(
        &host,
        json!({ "command": "fracture.preview", "id": id, "seconds": 0.5 }),
    );
    assert_eq!(answer, json!({ "kind": "count", "count": 30 }));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut lowest = f32::MAX;
    let mut moved = std::collections::HashSet::new();
    while host.scene.fracture_preview.borrow().is_some() {
        assert!(
            std::time::Instant::now() < deadline,
            "the preview never finished"
        );
        host.play_fracture_preview();
        for (piece, transform) in std::mem::take(&mut *host.scene.transforms.borrow_mut()) {
            moved.insert(piece);
            lowest = lowest.min(transform.position.y);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(moved.len(), rest.len(), "every piece was played");
    let highest_rest = rest.iter().map(|(_, at)| at.y).fold(f32::MIN, f32::max);
    assert!(
        lowest < highest_rest - 0.8,
        "the pieces fell: lowest {lowest}"
    );
}

#[test]
fn fracture_point_stroke_is_single_undo_step() {
    let mut project = scratch_project("fracture-paint");
    let id = block(&mut project);
    let other = {
        let document = project.document_mut();
        document.insert_object(Recipe::Block, None).unwrap()
    };
    let host = StudioHost::new(project);
    host.invoke("document.select", &json!({ "ids": [id] }))
        .unwrap();
    let history = host.project.borrow().document().history().len();

    host.invoke(
        "document.beginTransform",
        &json!({ "label": "Paint fracture points" }),
    )
    .unwrap();
    for x in [-1.0, 0.0, 1.0] {
        command(
            &host,
            json!({ "command": "fracture.addPoint", "id": id, "position": [x, 0.9, 0.0], "select": false, "within": id }),
        );
    }
    assert!(
        command_err(
            &host,
            json!({ "command": "fracture.addPoint", "id": other, "position": [9.0, 0.0, 0.0], "select": false, "within": id })
        ),
        "a stroke over another Object places nothing there"
    );
    host.invoke("document.endTransform", &json!(null)).unwrap();

    let document_points = |host: &StudioHost| points_of(host.project.borrow().document(), id);
    assert_eq!(document_points(&host).len(), 3);
    assert!(points_of(host.project.borrow().document(), other).is_empty());
    assert_eq!(
        host.project
            .borrow()
            .document()
            .selection()
            .collect::<Vec<_>>(),
        vec![id],
        "still painting the Object"
    );
    assert_eq!(
        host.project.borrow().document().history().len(),
        history + 1,
        "one stroke, one step"
    );
    command(&host, json!({ "command": "undo" }));
    assert!(
        document_points(&host).is_empty(),
        "undo takes the whole stroke"
    );
}

fn dense_box(n: u32) -> asterune_geometry::EditableMesh {
    let mut mesh = asterune_geometry::EditableMesh::default();
    let half = Vec3::new(2.0, 0.5, 1.0);
    for axis in 0..3 {
        for sign in [-1.0f32, 1.0] {
            let normal = Vec3::AXES[axis] * sign;
            let u = Vec3::AXES[(axis + 1) % 3];
            let v = normal.cross(u);
            let start = mesh.positions.len() as u32;
            for j in 0..=n {
                for i in 0..=n {
                    let (a, b) = (
                        i as f32 / n as f32 * 2.0 - 1.0,
                        j as f32 / n as f32 * 2.0 - 1.0,
                    );
                    mesh.positions.push((normal + u * a + v * b) * half);
                }
            }
            let at = |i: u32, j: u32| start + j * (n + 1) + i;
            for j in 0..n {
                for i in 0..n {
                    mesh.add_face(&[at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]);
                }
            }
        }
    }
    mesh
}

#[test]
fn detailed_mesh_fracture_generates_piece_lods() {
    let mut project = scratch_project("fracture-lods");
    let id = block(&mut project);
    let mesh = project.document_mut().make_editable(id).expect("editable");
    project
        .document_mut()
        .edit_mesh(
            mesh,
            "dense",
            |edit: &mut asterune_geometry::EditableMesh| *edit = dense_box(24),
        )
        .expect("a dense box");
    let host = StudioHost::new(project);
    command(
        &host,
        json!({ "command": "fracture.apply", "id": id, "pattern": "Slices", "pieces": 2, "background": false }),
    );

    let project = host.project.borrow();
    let arena = project.document().arena();
    let pieces = pieces_of(project.document(), id);
    assert_eq!(pieces.len(), 2);
    for piece in pieces {
        let baked = crate::document::geometry::geometry_of(arena, piece)
            .expect("a mesh piece")
            .baked();
        let vertices: Vec<asterune_render::mesh::Vertex> = baked
            .vertices
            .iter()
            .map(|vertex| asterune_render::mesh::Vertex {
                position: vertex.position,
                normal: vertex.normal,
                ..asterune_render::mesh::Vertex::PLAIN
            })
            .collect();
        let triangles = baked.indices.len() / 3;
        assert!(
            triangles > 1000,
            "half a dense box keeps its detail: {triangles}"
        );
        let levels =
            asterune_render::render::lod_indices(&vertices, &baked.indices, false, false).levels;
        assert!(
            !levels.is_empty(),
            "piece {piece} ({triangles} triangles) simplifies into levels"
        );
        assert!(
            levels[0].indices.len() < baked.indices.len(),
            "its first level is lighter"
        );
    }
}
