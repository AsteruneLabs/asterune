use asterune_game_core::baked_lighting::{
    self, BAKE_STATE_BAKED, BAKE_STATE_NOT_BAKED, BAKE_STATE_STALE,
};
use asterune_game_core::instance::InstanceComponent;
use asterune_game_core::instance::object::Recipe;
use asterune_game_core::reflection::Variant;

use super::*;

fn wait(host: &StudioHost, task: u64) -> (crate::tasks::State, String) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while host.tasks.borrow().is_live(task) {
        assert!(std::time::Instant::now() < until, "the bake finishes");
        host.pump_tasks();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let tasks = host.tasks.borrow();
    let record = tasks.record(task).unwrap();
    (record.state, record.error.clone().unwrap_or_default())
}

fn environment(project: &crate::StudioProject) -> InstanceId {
    project
        .document()
        .arena()
        .iter()
        .find(|node| matches!(node.component, InstanceComponent::Environment(_)))
        .map(|node| node.id)
        .expect("a place has its Lighting")
}

fn baked_file(host: &StudioHost) -> String {
    let project = host.project.borrow();
    let id = environment(&project);
    let InstanceComponent::Environment(lighting) =
        &project.document().arena().get(id).unwrap().component
    else {
        unreachable!()
    };
    lighting
        .components
        .lightmaps()
        .unwrap()
        .baked_lighting
        .clone()
}

fn block(
    project: &mut crate::StudioProject,
    size: [f32; 3],
    position: [f32; 3],
    moving: bool,
) -> InstanceId {
    let document = project.document_mut();
    let id = document.insert_object(Recipe::Block, None).unwrap();
    document
        .set_reflected_property(id, "Geometry.Size", Variant::Vector3(size))
        .unwrap();
    document
        .set_reflected_property(id, "Position", Variant::Vector3(position))
        .unwrap();
    let has_body = document.has_named_component(id, "RigidBody");
    if !moving && has_body {
        document
            .remove_components(&[id], "RigidBody", false)
            .unwrap();
    } else if moving && !has_body {
        document.add_components(&[id], "RigidBody").unwrap();
    }
    id
}

fn unique_id(host: &StudioHost, id: InstanceId) -> u64 {
    host.project
        .borrow()
        .document()
        .arena()
        .unique_id(id)
        .unwrap()
}

fn lit_scene(tag: &str) -> (crate::StudioProject, [InstanceId; 3]) {
    let mut project = scratch_project(tag);
    let floor = block(&mut project, [8.0, 1.0, 8.0], [0.0, -0.5, 0.0], false);
    let wall = block(&mut project, [8.0, 4.0, 1.0], [0.0, 2.0, -3.5], false);
    let crate_ = block(&mut project, [1.0, 1.0, 1.0], [0.0, 3.0, 0.0], true);
    let lighting = environment(&project);
    let document = project.document_mut();
    document.add_components(&[lighting], "Lightmaps").unwrap();
    for (name, value) in [("Samples", 16), ("MaxAtlasSize", 256), ("Bounces", 1)] {
        document
            .set_reflected_property(lighting, &format!("Lightmaps.{name}"), Variant::Int(value))
            .unwrap();
    }
    document
        .set_reflected_property(lighting, "Lightmaps.TexelsPerMetre", Variant::Float(2.0))
        .unwrap();
    (project, [floor, wall, crate_])
}

#[test]
fn lightmap_task_bakes_static_objects_in_one_undo_step() {
    let (project, [floor, wall, crate_]) = lit_scene("lightmaps-bake");
    let host = StudioHost::new(project);
    let status = host
        .invoke("lighting.lightmapStatus", &json!(null))
        .unwrap();
    assert_eq!(status["state"], json!(BAKE_STATE_NOT_BAKED));

    let started = host
        .invoke("lighting.bakeLightmaps", &json!({ "quality": "preview" }))
        .unwrap();
    let (state, error) = wait(&host, started["task"].as_u64().unwrap());
    assert_eq!(state, crate::tasks::State::Done, "{error}");

    let file = baked_file(&host);
    assert!(file.starts_with("asset://BakedLighting/"), "{file}");
    let path = asterune_game_core::assets::AssetPath::parse(&file)
        .unwrap()
        .join(&host.assets_root());
    let bake = baked_lighting::decode(&std::fs::read(path).unwrap()).unwrap();
    let bake = bake.as_lightmaps().expect("a lightmap bake");
    let mut covered: Vec<u64> = bake.objects.iter().map(|object| object.unique_id).collect();
    let mut expected = vec![unique_id(&host, floor), unique_id(&host, wall)];
    covered.sort_unstable();
    expected.sort_unstable();
    assert_eq!(
        covered, expected,
        "the static Objects, not the one physics moves"
    );
    assert!(bake.object(unique_id(&host, crate_)).is_none());
    assert_eq!(bake.page_size, 256);

    let status = host
        .invoke("lighting.lightmapStatus", &json!(null))
        .unwrap();
    assert_eq!(status["state"], json!(BAKE_STATE_BAKED), "{status}");
    assert_eq!(status["objects"], json!(2));
    assert_eq!(status["quality"], json!("Preview"));

    let sources = host.invoke("lighting.viewLightmaps", &json!(null)).unwrap();
    let sources: Vec<String> = serde_json::from_value(sources).unwrap();
    assert_eq!(sources.len(), bake.pages.len());
    let listed = host
        .invoke("image.sources", &json!(null))
        .unwrap()
        .to_string();
    assert!(
        sources
            .iter()
            .all(|source| listed.contains(source.as_str())),
        "{listed}"
    );
    let (at, texel) = bake.pages[0]
        .iter()
        .enumerate()
        .map(|(at, texel)| (at, texel.map(|bits| half::f16::from_bits(bits).to_f32())))
        .max_by(|a, b| a.1[3].total_cmp(&b.1[3]))
        .unwrap();
    assert!(texel[3] > 0.5, "an open floor texel: {texel:?}");
    let size = bake.page_size as usize;
    let pixel = host
        .invoke(
            "image.pixel",
            &json!({ "source": sources[0], "x": at % size, "y": at / size }),
        )
        .unwrap();
    for channel in 0..4 {
        let shown = pixel["rgba"][channel].as_f64().unwrap() as f32;
        assert!(
            (shown - texel[channel]).abs() < 1e-3,
            "{pixel} vs {texel:?}"
        );
    }

    host.project
        .borrow_mut()
        .document_mut()
        .set_reflected_property(wall, "Position", Variant::Vector3([0.0, 2.0, -2.5]))
        .unwrap();
    let status = host
        .invoke("lighting.lightmapStatus", &json!(null))
        .unwrap();
    assert_eq!(
        status["state"],
        json!(BAKE_STATE_STALE),
        "moving a lightmapped Object: {status}"
    );
    assert_eq!(status["reason"], json!("inputs"));

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
    assert_eq!(baked_file(&host), file, "the move is undone first");
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
    assert_eq!(baked_file(&host), "", "one undo lets go of the bake");
}

#[test]
fn lightmap_bake_requires_enabled_lightmaps() {
    let mut project = scratch_project("lightmaps-none");
    block(&mut project, [4.0, 1.0, 4.0], [0.0, 0.0, 0.0], false);
    let host = StudioHost::new(project);
    let answer = host.invoke("lighting.bakeLightmaps", &json!({}));
    let refused = match answer {
        Err(_) => true,
        Ok(started) => {
            wait(&host, started["task"].as_u64().unwrap()).0 == crate::tasks::State::Failed
        }
    };
    assert!(refused, "nothing to bake without a Lightmaps component");
    assert!(
        host.invoke("lighting.lightmapStatus", &json!(null))
            .unwrap()
            .is_null()
    );
}

#[test]
fn agents_start_and_inspect_lightmap_bake() {
    let (project, _) = lit_scene("lightmaps-agent");
    let host = StudioHost::new(project);
    let call = |args: Value| -> Value {
        let answer = host.mcp_call("bake", &args).unwrap();
        serde_json::from_str(answer["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    assert_eq!(
        call(json!({ "action": "lightmapStatus" }))["state"],
        json!(BAKE_STATE_NOT_BAKED)
    );
    let started = call(json!({ "action": "lightmaps", "quality": "preview" }));
    let (state, error) = wait(&host, started["task"].as_u64().unwrap());
    assert_eq!(state, crate::tasks::State::Done, "{error}");
    let status = call(json!({ "action": "lightmapStatus" }));
    assert_eq!(status["state"], json!(BAKE_STATE_BAKED), "{status}");
    assert_eq!(status["objects"], json!(2));
}

fn heard_lightmaps(host: &StudioHost, until: impl Fn(&Value) -> bool) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let heard = host
            .poll()
            .into_iter()
            .rfind(|event| event["kind"] == "lightingStatus")
            .map(|event| event["lightmaps"].clone());
        if let Some(lightmaps) = heard
            && until(&lightmaps)
        {
            return lightmaps;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the lightmaps' state is heard"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn static_object_motion_invalidates_lightmaps() {
    let (project, [_, wall, _]) = lit_scene("lightmaps-live");
    let host = StudioHost::new(project);
    let started = host
        .invoke("lighting.bakeLightmaps", &json!({ "quality": "preview" }))
        .unwrap();
    let (state, error) = wait(&host, started["task"].as_u64().unwrap());
    assert_eq!(state, crate::tasks::State::Done, "{error}");
    heard_lightmaps(&host, |lightmaps| {
        lightmaps["state"] == json!(BAKE_STATE_BAKED)
    });

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "rename", "id": wall, "name": "North wall" } }),
    )
    .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        host.poll()
            .iter()
            .filter(|event| event["kind"] == "lightingStatus")
            .all(|event| event["lightmaps"]["state"] == json!(BAKE_STATE_BAKED)),
        "renaming leaves the bake as it was"
    );

    host.project
        .borrow_mut()
        .document_mut()
        .set_reflected_property(wall, "Position", Variant::Vector3([0.0, 2.0, -2.5]))
        .unwrap();
    let lightmaps = heard_lightmaps(&host, |lightmaps| {
        lightmaps["state"] == json!(BAKE_STATE_STALE)
    });
    assert_eq!(lightmaps["reason"], json!("inputs"));
    let summary = host.invoke("lighting.status", &json!(null)).unwrap();
    assert_eq!(
        summary["lightmaps"]["state"],
        json!(BAKE_STATE_STALE),
        "{summary}"
    );

    host.project
        .borrow_mut()
        .document_mut()
        .set_reflected_property(wall, "Position", Variant::Vector3([0.0, 2.0, -3.5]))
        .unwrap();
    heard_lightmaps(&host, |lightmaps| {
        lightmaps["state"] == json!(BAKE_STATE_BAKED)
    });
}

#[test]
fn imported_model_is_lightmapped_and_drawn_with_bake() {
    let (project, _) = lit_scene("lightmaps-imported");
    let host = StudioHost::new(project);
    let dir = asterune_testkit::scratch_path("lightmaps-imported-source");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("crate.obj"),
        "o Crate\nv -1 0 -1\nv 1 0 -1\nv 1 2 -1\nv -1 2 -1\nv -1 0 1\nv 1 0 1\nv 1 2 1\nv -1 2 1\n\
         f 1 4 3 2\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n",
    )
    .unwrap();
    let answer = host
        .mcp_call(
            "import_model",
            &json!({ "path": dir.join("crate.obj").display().to_string(), "position": [2, 0, 1] }),
        )
        .expect("the model comes in");
    let reply: Value =
        serde_json::from_str(answer["content"][0]["text"].as_str().unwrap()).unwrap();
    let root = reply["id"].as_u64().expect("the new root's id");
    let model = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        std::iter::once(root)
            .chain(arena.descendants(root))
            .find(|id| {
                arena
                    .object(*id)
                    .and_then(|object| object.geometry.as_ref())
                    .is_some_and(|geometry| geometry.source.mesh().is_some())
            })
            .expect("an Object holding the model's mesh")
    };
    host.invoke("document.select", &json!({ "ids": [model] }))
        .unwrap();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "physics", "mode": "Static" } }),
    )
    .unwrap();

    let started = host
        .invoke("lighting.bakeLightmaps", &json!({ "quality": "preview" }))
        .unwrap();
    let (state, error) = wait(&host, started["task"].as_u64().unwrap());
    assert_eq!(state, crate::tasks::State::Done, "{error}");
    let world = host.studio_world().unwrap();
    let bake = baked_lighting::load(&baked_file(&host)).expect("the bake loads");
    let index = asterune_engine::lightmaps::lightmapped(&world, model, &bake)
        .expect("the imported mesh is drawn with its lightmap");
    let vertices = &bake.as_lightmaps().unwrap().objects[index].vertices;
    assert!(
        vertices
            .iter()
            .all(|vertex| vertex.uv2.iter().all(|value| (0.0..=1.0).contains(value))),
        "every vertex has its place on its page"
    );
    let places: std::collections::HashSet<[u32; 2]> = vertices
        .iter()
        .map(|vertex| vertex.uv2.map(f32::to_bits))
        .collect();
    assert!(
        places.len() > 4,
        "its faces are laid out, not stacked on one texel"
    );
}

#[test]
fn trusses_and_asset_meshes_are_lightmapped() {
    let (mut project, _) = lit_scene("lightmaps-truss-asset");
    let document = project.document_mut();
    let truss = document.insert_object(Recipe::Truss, None).unwrap();
    document
        .set_reflected_property(truss, "Geometry.Size", Variant::Vector3([1.0, 4.0, 1.0]))
        .unwrap();
    document
        .set_reflected_property(truss, "Position", Variant::Vector3([2.0, 2.0, 2.0]))
        .unwrap();
    let head = block(&mut project, [1.0, 1.0, 1.0], [-2.0, 1.0, 1.0], false);
    let glb = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../mesh-import/fixtures/waver.glb")
        .to_string_lossy()
        .into_owned();
    let document = project.document_mut();
    document
        .set_reflected_property(head, "Geometry.Asset", Variant::ContentId(glb))
        .unwrap();
    document
        .set_reflected_property(
            head,
            "Geometry.MeshScale",
            Variant::Vector3([2.0, 2.0, 2.0]),
        )
        .unwrap();
    for id in [truss, head] {
        if document.has_named_component(id, "RigidBody") {
            document
                .remove_components(&[id], "RigidBody", false)
                .unwrap();
        }
    }
    let host = StudioHost::new(project);
    let started = host
        .invoke("lighting.bakeLightmaps", &json!({ "quality": "preview" }))
        .unwrap();
    let (state, error) = wait(&host, started["task"].as_u64().unwrap());
    assert_eq!(state, crate::tasks::State::Done, "{error}");
    let world = host.studio_world().unwrap();
    let bake = baked_lighting::load(&baked_file(&host)).expect("the bake loads");
    let lightmaps = bake.as_lightmaps().unwrap();

    let truss = asterune_engine::lightmaps::lightmapped(&world, truss, &bake)
        .expect("the truss is drawn with its lightmap");
    let (bars, _) = asterune_render::mesh::truss_mesh(
        glam::Vec3::new(1.0, 4.0, 1.0),
        asterune_render::mesh::TrussStyle::default(),
    );
    assert!(
        lightmaps.objects[truss].vertices.len() >= bars.len(),
        "the truss's bars are laid out, not its box"
    );

    let head = asterune_engine::lightmaps::lightmapped(&world, head, &bake)
        .expect("the asset mesh is drawn with its lightmap");
    let triangles = lightmaps.objects[head].indices.len() / 3;
    assert!(
        triangles > 12,
        "the head's own triangles, not a box: {triangles}"
    );
    let model = asterune_engine::lightmaps::object_model(&world, head_id(&world)).unwrap();
    let reach = lightmaps.objects[head]
        .vertices
        .iter()
        .map(|vertex| model.transform_point3(glam::Vec3::from_array(vertex.position)))
        .fold(glam::Vec3::ZERO, |far, point| {
            far.max((point - glam::Vec3::new(-2.0, 1.0, 1.0)).abs())
        });
    assert!(
        reach.max_element() > 0.6,
        "drawn at its mesh scale (2), not its size (1): {reach}"
    );
}

fn head_id(world: &asterune_game_core::World) -> InstanceId {
    world
        .objects()
        .find(|(_, object)| {
            object.geometry.as_ref().is_some_and(|geometry| {
                matches!(
                    geometry.source,
                    asterune_game_core::instance::object::GeometrySource::Asset(_)
                )
            })
        })
        .map(|(id, _)| id)
        .expect("the asset Object")
}

#[test]
fn auto_bake_waits_for_stable_scene() {
    let settings = asterune_testkit::scratch_path("lightmaps-auto-settings");
    std::fs::create_dir_all(&settings).unwrap();
    crate::settings::pin_for_test(Some(settings.join("studio.json")));
    let (project, [_, wall, _]) = lit_scene("lightmaps-auto");
    let host = StudioHost::new(project);
    let started = host
        .invoke("lighting.bakeLightmaps", &json!({ "quality": "preview" }))
        .unwrap();
    let (state, error) = wait(&host, started["task"].as_u64().unwrap());
    assert_eq!(state, crate::tasks::State::Done, "{error}");
    let first = baked_file(&host);
    host.invoke("lighting.setOptions", &json!({ "autoBake": true }))
        .unwrap();

    host.project
        .borrow_mut()
        .document_mut()
        .set_reflected_property(wall, "Position", Variant::Vector3([0.0, 2.0, -2.5]))
        .unwrap();
    heard_lightmaps(&host, |lightmaps| {
        lightmaps["state"] == json!(BAKE_STATE_STALE)
    });
    let moved = std::time::Instant::now();
    let deadline = moved + std::time::Duration::from_secs(60);
    while baked_file(&host) == first {
        assert!(
            std::time::Instant::now() < deadline,
            "the stale lightmaps are rebaked"
        );
        host.poll();
        host.pump_tasks();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        moved.elapsed() >= std::time::Duration::from_millis(1500),
        "not before the place settles"
    );
    heard_lightmaps(&host, |lightmaps| {
        lightmaps["state"] == json!(BAKE_STATE_BAKED)
    });
    crate::settings::pin_for_test(None);
}

#[test]
fn bake_includes_light_textures_area_lights_and_sky() {
    use asterune_game_core::instance::ClassId;
    use asterune_geometry::lightmap::{LampShape, Light};
    let (mut project, [floor, wall, _]) = lit_scene("lightmaps-pictures");
    let dir = asterune_testkit::scratch_path("lightmaps-pictures-sky");
    std::fs::create_dir_all(&dir).unwrap();
    let sky_path = dir.join("sky.hdr");
    let texels: Vec<image::Rgb<f32>> = (0..8 * 4)
        .map(|index| {
            if index < 16 {
                image::Rgb([1.0, 0.0, 0.0])
            } else {
                image::Rgb([0.0, 0.0, 1.0])
            }
        })
        .collect();
    image::codecs::hdr::HdrEncoder::new(std::fs::File::create(&sky_path).unwrap())
        .encode(&texels, 8, 4)
        .unwrap();

    let lighting = environment(&project);
    let document = project.document_mut();
    let spot = document
        .insert_instance(ClassId::SpotLight, Some(wall))
        .unwrap();
    document
        .set_reflected_property(
            spot,
            "Texture",
            Variant::ContentId("astasset://cookies/blinds".into()),
        )
        .unwrap();
    let lamp = document
        .insert_instance(ClassId::PointLight, Some(floor))
        .unwrap();
    document
        .set_reflected_property(
            lamp,
            "IesProfile",
            Variant::ContentId("astasset://ies/downlight".into()),
        )
        .unwrap();
    let panel = document
        .insert_instance(ClassId::AreaLight, Some(wall))
        .unwrap();
    document
        .set_reflected_property(panel, "Width", Variant::Float(3.0))
        .unwrap();
    document
        .set_reflected_property(panel, "Height", Variant::Float(1.0))
        .unwrap();
    document
        .set_reflected_property(
            panel,
            "Texture",
            Variant::ContentId("astasset://cookies/blinds".into()),
        )
        .unwrap();
    document.add_components(&[lighting], "Sky").unwrap();
    document
        .set_reflected_property(
            lighting,
            "Sky.SkyboxHdr",
            Variant::ContentId(sky_path.display().to_string()),
        )
        .unwrap();
    let host = StudioHost::new(project);
    let world = host.studio_world().unwrap();
    let mut job =
        crate::host::lightmaps::lightmap_job(&world, baked_lighting::BakeQuality::Preview).unwrap();
    let lamps =
        |job: &crate::host::lightmaps::LightmapJob| -> Vec<asterune_geometry::lightmap::Lamp> {
            job.scene
                .lights
                .iter()
                .filter_map(|light| match light {
                    Light::Lamp(lamp) => Some(lamp.clone()),
                    Light::Sun { .. } => None,
                })
                .collect()
        };
    assert!(
        lamps(&job)
            .iter()
            .all(|lamp| lamp.cookie.is_none() && lamp.profile.is_none()),
        "loaded later"
    );
    assert!(job.scene.sky_map.is_none(), "loaded later");
    job.load_pictures();

    let lamps = lamps(&job);
    assert_eq!(lamps.len(), 3);
    let spot = lamps
        .iter()
        .find(|lamp| matches!(lamp.shape, LampShape::Spot { .. }))
        .unwrap();
    assert_eq!(
        spot.cookie.as_ref().map(|picture| picture.width),
        Some(256),
        "the renderer's layer"
    );
    let point = lamps
        .iter()
        .find(|lamp| matches!(lamp.shape, LampShape::Point))
        .unwrap();
    assert!(point.profile.is_some() && point.cookie.is_none());
    let panel = lamps
        .iter()
        .find(|lamp| matches!(lamp.shape, LampShape::Area { .. }))
        .unwrap();
    let LampShape::Area { u, v, two_sided } = panel.shape else {
        unreachable!()
    };
    assert!(
        (u.length() - 1.5).abs() < 1e-4 && (v.length() - 0.5).abs() < 1e-4,
        "{u} {v}"
    );
    assert!(!two_sided);
    assert_eq!(
        panel.cookie.as_ref().map(|picture| picture.width),
        Some(16),
        "read blurred"
    );

    let sky = job
        .scene
        .sky_map
        .as_ref()
        .expect("the environment map lights bounces");
    let (up, down) = (sky.radiance(glam::Vec3::Y), sky.radiance(glam::Vec3::NEG_Y));
    assert!(up.x > 0.5 && up.z < 0.1, "{up}");
    assert!(down.z > 0.5 && down.x < 0.1, "{down}");
}
