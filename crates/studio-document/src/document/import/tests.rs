use asterune_game_core::assets::{AssetIndex, AssetPath};
use asterune_game_core::instance::object::Pose;
use asterune_game_core::instance::{ClassId, InstanceBuilder, InstanceComponent, InstanceId};
use asterune_game_core::serialize::{save_astx, save_astx_subtree};
use asterune_mesh_import::{ImportOptions, SourceFormat, plan, read_bytes};

use crate::asset_store;
use crate::document::StudioDocument;
use crate::document::geometry::{geometry_of, object_of};
use crate::text::English;

const CUBE: &str = "\
o Crate
v -0.5 -0.5 -0.5
v 0.5 -0.5 -0.5
v 0.5 0.5 -0.5
v -0.5 0.5 -0.5
v -0.5 -0.5 0.5
v 0.5 -0.5 0.5
v 0.5 0.5 0.5
v -0.5 0.5 0.5
f 1 4 3 2
f 5 6 7 8
f 1 2 6 5
f 2 3 7 6
f 3 4 8 7
f 4 1 5 8
";

fn cube_plan() -> asterune_mesh_import::ImportPlan {
    let scene = read_bytes(CUBE.as_bytes(), SourceFormat::Obj, None, "Crate").expect("reads");
    plan::plan(&scene, &ImportOptions::default()).expect("plans")
}

#[test]
fn application_write_failure_rolls_back_assets_before_document_edits() {
    use crate::{Document, Policy};
    use std::sync::atomic::{AtomicUsize, Ordering};
    static WRITES: AtomicUsize = AtomicUsize::new(0);
    struct FailSecondWrite;
    impl Policy for FailSecondWrite {
        fn translate(id: &str, args: &[(&str, crate::text::Arg)]) -> String {
            English::translate(id, args)
        }
        fn write_asset(path: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
            if WRITES.fetch_add(1, Ordering::SeqCst) == 1 {
                anyhow::bail!("application rejected the asset write");
            }
            asterune_fs::atomic::write(path, bytes)?;
            Ok(())
        }
    }
    let root = asterune_testkit::scratch_path("document-policy-write-failure");
    let mut plan = cube_plan();
    for color in [[200, 80, 40, 255], [40, 80, 200, 255]] {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2, 2, image::Rgba(color))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        plan.textures.push(
            asterune_mesh_import::texture::ImportedTexture::read(bytes.into_inner(), "paint.png")
                .unwrap(),
        );
    }
    let mut document = Document::<FailSecondWrite>::blank();
    let before = document.to_astx().unwrap();
    let error = document
        .import_model_with_assets(&plan, None, Pose::IDENTITY, Some(&root))
        .unwrap_err();
    assert!(format!("{error:#}").contains("application rejected the asset write"));
    assert_eq!(WRITES.load(Ordering::SeqCst), 2);
    assert_eq!(document.to_astx().unwrap(), before);
    assert!(document.history().is_empty());
    for texture in &plan.textures {
        assert!(
            !AssetPath::parse(&texture.content_id)
                .unwrap()
                .join(&root)
                .exists()
        );
    }
    assert!(AssetIndex::read(&root).unwrap().assets.is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scene_import_undo_includes_lights_cameras_and_hdr() {
    use asterune_mesh_import::{PlanCamera, PlanEnvironment, PlanLight, PlanLightKind, PlanSun};
    let directory = asterune_testkit::scratch_path("scene-import");
    let mut plan = cube_plan();
    plan.lights.push(PlanLight {
        name: "Lamp".into(),
        kind: PlanLightKind::Point,
        position: glam::Vec3::new(1.0, 2.0, 3.0),
        rotation: glam::Quat::IDENTITY,
        color: [1.0, 0.5, 0.25],
        brightness: 3.0,
        range: 12.0,
        shadows: true,
        from_surface: false,
    });
    plan.cameras.push(PlanCamera {
        name: "View".into(),
        position: glam::Vec3::new(3.0, 4.0, 5.0),
        rotation: glam::Quat::IDENTITY,
        fov: 55.0,
    });
    plan.sun = Some(PlanSun {
        direction: glam::Vec3::new(0.5, 0.8, 0.3).normalize(),
        color: [1.0; 3],
        shadows: true,
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::Rgb32FImage::from_pixel(8, 4, image::Rgb([1.0; 3]))
        .write_to(&mut bytes, image::ImageFormat::Hdr)
        .unwrap();
    plan.environment = Some(PlanEnvironment {
        texture: asterune_mesh_import::texture::ImportedTexture::read(
            bytes.into_inner(),
            "sky.hdr",
        )
        .unwrap(),
        brightness: 2.0,
        rotation: 90.0,
    });
    let mut document = StudioDocument::blank();
    let before = document.to_astx().unwrap();
    let into = world_root(&document);
    let offset = glam::Vec3::splat(10.0);
    let imported = document
        .import_model_with_assets(&plan, Some(into), Pose::at(offset), Some(&directory))
        .unwrap();
    assert_eq!(
        document.arena().get(imported.root).unwrap().class,
        ClassId::Object
    );
    let bytes = document.to_astx().unwrap();
    let restored = StudioDocument::from_astx(&bytes).unwrap();
    let arena = restored.arena();
    let light = arena
        .iter()
        .find(|n| n.class == ClassId::PointLight)
        .unwrap();
    let holder_id = light.parent.unwrap();
    let holder = arena.object(holder_id).expect("light holder");
    assert_eq!(holder.kinds().count(), 0, "a holder is a bare frame");
    let at = arena.world_pose(holder_id).unwrap().position;
    assert!((at - (plan.lights[0].position + offset)).length() < 1e-4);
    let camera = arena.iter().find(|n| n.name == "View").unwrap();
    let InstanceComponent::Camera(camera) = &camera.component else {
        panic!("camera")
    };
    assert_eq!(camera.position, plan.cameras[0].position + offset);
    assert_eq!(camera.field_of_view, 55.0);
    let lighting = arena
        .iter()
        .find(|n| n.class == ClassId::Environment)
        .unwrap()
        .id;
    let sky = arena
        .environment_components(lighting)
        .and_then(|components| components.sky())
        .expect("Lighting's Sky");
    assert_eq!(
        sky.skybox_hdr,
        plan.environment.as_ref().unwrap().texture.content_id
    );
    assert_eq!((sky.skybox_brightness, sky.skybox_rotation), (2.0, 90.0));
    assert!(
        AssetPath::parse(&sky.skybox_hdr)
            .unwrap()
            .join(&directory)
            .is_file()
    );
    assert!(document.undo().unwrap());
    assert_eq!(document.to_astx().unwrap(), before);
    assert!(document.redo().unwrap());
    assert_eq!(document.to_astx().unwrap(), bytes);
    std::fs::remove_dir_all(directory).unwrap();
}

fn world_root(document: &StudioDocument) -> asterune_game_core::instance::InstanceId {
    document
        .arena()
        .child_ids(document.root())
        .iter()
        .copied()
        .find(|id| {
            document
                .arena()
                .get(*id)
                .is_some_and(|node| node.name == "World")
        })
        .expect("a document has a world")
}

#[test]
fn textured_import_groups_assets_and_materials_for_undo() {
    use asterune_mesh_import::scene::ImportedMaterial;
    use asterune_mesh_import::texture::ImportedTexture;
    let directory = asterune_testkit::scratch_path("material-import");
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(2, 2, image::Rgba([80, 140, 200, 128]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let texture = ImportedTexture::read(png.into_inner(), "paint.png").unwrap();
    let mut scene = read_bytes(CUBE.as_bytes(), SourceFormat::Obj, None, "Crate").unwrap();
    scene.materials = vec![ImportedMaterial {
        name: "Paint".into(),
        color_texture: Some(texture.clone()),
        normal_texture: Some(texture.clone()),
        metallic_roughness_texture: Some(texture.clone()),
        occlusion_texture: Some(texture.clone()),
        emissive_texture: Some(texture.clone()),
        base_color: [0.8, 0.6, 0.4, 0.5],
        metallic: 0.3,
        roughness: 0.7,
        emissive: [0.2, 0.4, 0.6],
        alpha_mode: 2,
        alpha_cutoff: 0.3,
        double_sided: true,
        normal_scale: 0.4,
        occlusion_strength: 0.6,
        ..Default::default()
    }];
    for primitive in &mut scene.meshes[0].primitives {
        primitive.material = Some(0);
    }
    let plan = plan::plan(&scene, &ImportOptions::default()).unwrap();
    let mut document = StudioDocument::blank();
    let into = world_root(&document);
    let imported = document
        .import_model_with_assets(&plan, Some(into), Pose::IDENTITY, Some(&directory))
        .unwrap();
    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    let surface = restored
        .arena()
        .iter()
        .find_map(|n| match &n.component {
            InstanceComponent::Object(object) => object
                .renderable
                .as_ref()
                .and_then(|look| look.surface.as_deref()),
            _ => None,
        })
        .unwrap();
    assert_eq!(surface.color_map, texture.content_id);
    assert_eq!(surface.normal_map, texture.content_id);
    assert_eq!(surface.metallic_roughness_map, texture.content_id);
    assert_eq!(surface.occlusion_map, texture.content_id);
    assert_eq!(surface.emissive_mask, texture.content_id);
    assert_eq!(surface.alpha_mode, 2);
    assert_eq!(surface.alpha_cutoff, 0.6);
    assert!(surface.double_sided);
    assert_eq!(surface.normal_scale, 0.4);
    assert_eq!(surface.occlusion_strength, 0.6);
    assert_eq!(surface.roughness, 0.7);
    assert_eq!(surface.metalness, 0.3);
    assert!((surface.channels.emissive_strength - 600.0).abs() < 0.001);
    let asset = AssetPath::parse(&texture.content_id).unwrap();
    assert_eq!(
        asset.relative().split('/').next(),
        Some(asterune_game_core::assets::AssetKind::Image.directory()),
        "imported textures go in the library's own Images folder"
    );
    assert_eq!(
        std::fs::read(asset.join(&directory)).unwrap().as_slice(),
        &*texture.bytes
    );
    assert_eq!(AssetIndex::read(&directory).unwrap().assets.len(), 1);
    asset_store::import_model_textures::<English>(&directory, &plan).unwrap();
    assert_eq!(AssetIndex::read(&directory).unwrap().assets.len(), 1);
    assert!(document.undo().unwrap());
    assert!(document.arena().get(imported.root).is_none());
    assert!(document.redo().unwrap());
    assert!(document.arena().get(imported.root).is_some());
    std::fs::remove_dir_all(directory).unwrap();
}

fn only_part(document: &StudioDocument, root: InstanceId) -> InstanceId {
    let children = document.arena().child_ids(root).to_vec();
    let [part] = children[..] else {
        panic!("{children:?} under the model");
    };
    part
}

#[test]
fn imported_cube_is_editable_part() {
    let mut document = StudioDocument::blank();
    let into = world_root(&document);
    let imported = document
        .import_model(&cube_plan(), Some(into), Pose::IDENTITY)
        .expect("imports");
    assert_eq!(imported.parts, 1);

    let part = only_part(&document, imported.root);
    let geometry = geometry_of(document.arena(), part).expect("a mesh");
    assert_eq!(geometry.mesh().face_count(), 6);
    let part = object_of(document.arena(), part).expect("a part");
    assert!(part.body.is_none(), "an import comes in anchored");
    assert!(
        (part.size() - geometry.extent()).length() < 1e-3,
        "{:?} vs {:?}",
        part.size(),
        geometry.extent()
    );
}

#[test]
fn model_import_is_one_undo_step() {
    let mut document = StudioDocument::blank();
    let into = world_root(&document);
    let before = document.arena().iter().count();
    document
        .import_model(&cube_plan(), Some(into), Pose::IDENTITY)
        .expect("imports");
    assert!(document.arena().iter().count() > before);
    assert!(document.undo().expect("undo"));
    assert_eq!(
        document.arena().iter().count(),
        before,
        "one Ctrl+Z takes the whole model back out"
    );
}

#[test]
fn import_offset_translates_model() {
    let mut document = StudioDocument::blank();
    let into = world_root(&document);
    let at_origin = document
        .import_model(&cube_plan(), Some(into), Pose::IDENTITY)
        .expect("imports");
    let origin_position = document
        .arena()
        .frame_of(only_part(&document, at_origin.root))
        .position;

    let moved = document
        .import_model(
            &cube_plan(),
            Some(into),
            Pose::at(glam::Vec3::new(0.0, 20.0, 0.0)),
        )
        .expect("imports");
    let moved_position = document
        .arena()
        .frame_of(only_part(&document, moved.root))
        .position;
    assert!(
        (moved_position - origin_position - glam::Vec3::new(0.0, 20.0, 0.0)).length() < 1e-3,
        "{moved_position:?} vs {origin_position:?}"
    );
}

#[test]
fn multi_material_import_creates_model() {
    let text = format!("{CUBE}usemtl Glass\nv 2 2 2\nv 3 2 2\nv 3 3 2\nv 2 3 2\nf 9 10 11 12\n");
    let scene = read_bytes(text.as_bytes(), SourceFormat::Obj, None, "Crate").expect("reads");
    let plan = plan::plan(&scene, &ImportOptions::default()).expect("plans");
    let mut document = StudioDocument::blank();
    let into = world_root(&document);
    let imported = document
        .import_model(&plan, Some(into), Pose::IDENTITY)
        .expect("imports");
    assert_eq!(imported.parts, 2);
    let root = document.arena().get(imported.root).expect("root");
    assert_eq!(root.class, ClassId::Object);
    assert_eq!(root.name, "Crate");
    let children = document.arena().child_ids(imported.root).to_vec();
    assert_eq!(children.len(), 2);
    for child in children {
        let geometry = geometry_of(document.arena(), child).expect("a mesh");
        assert!(geometry.mesh().face_count() > 0);
    }
}

#[test]
fn imported_mesh_round_trips() {
    let mut document = StudioDocument::blank();
    let into = world_root(&document);
    let imported = document
        .import_model(
            &cube_plan(),
            Some(into),
            Pose::at(glam::Vec3::new(3.0, 4.0, 5.0)),
        )
        .expect("imports");
    let part = only_part(&document, imported.root);
    let before = object_of(document.arena(), part).expect("part").clone();
    let faces = geometry_of(document.arena(), part)
        .expect("a mesh")
        .mesh()
        .face_count();

    let reloaded = StudioDocument::from_astx(&document.to_astx().unwrap()).expect("reloads");
    let root = reloaded
        .arena()
        .iter()
        .find(|node| node.name == "Crate" && document.arena().child_ids(node.id).len() == 1)
        .map(|node| node.id)
        .expect("the model is still called Crate");
    let found = only_part(&reloaded, root);

    let geometry = geometry_of(reloaded.arena(), found).expect("the mesh came back");
    assert_eq!(geometry.mesh().face_count(), faces);
    let after = object_of(reloaded.arena(), found).expect("part");
    let (after_at, before_at) = (
        reloaded.arena().frame_of(found).position,
        document.arena().frame_of(part).position,
    );
    assert!(
        (after_at - before_at).length() < 1e-3,
        "{after_at:?} vs {before_at:?}"
    );
    assert!((after.size() - before.size()).length() < 1e-3);
    assert!(after.body.is_none());
}

#[test]
fn import_into_missing_parent_rejected() {
    let mut document = StudioDocument::blank();
    let missing = 99_999;
    let error = document
        .import_model(&cube_plan(), Some(missing), Pose::IDENTITY)
        .expect_err("refused");
    assert!(error.to_string().contains("No valid parent"), "{error}");
}

fn service(document: &StudioDocument, class: ClassId) -> InstanceId {
    document
        .arena()
        .iter()
        .find(|node| node.class == class)
        .expect("a document has its services")
        .id
}

fn child(document: &StudioDocument, parent: InstanceId, name: &str) -> Option<InstanceId> {
    document.arena().children(parent).into_iter().find(|id| {
        document
            .arena()
            .get(*id)
            .is_some_and(|node| node.name == name)
    })
}

fn saved_folder(name: &str) -> Vec<u8> {
    let mut document = StudioDocument::blank();
    let world_root = world_root(&document);
    let folder = document
        .edit("Insert Folder", |arena| {
            Ok(
                InstanceBuilder::new(ClassId::Folder, name, InstanceComponent::None)
                    .parent(world_root)
                    .build(arena),
            )
        })
        .expect("a folder");
    document
        .edit("Insert Part", |arena| {
            Ok(
                InstanceBuilder::new(ClassId::Object, "Wall", InstanceComponent::None)
                    .parent(folder)
                    .build(arena),
            )
        })
        .expect("a part");
    save_astx_subtree(document.arena(), folder).unwrap()
}

#[test]
fn imported_subtree_uses_insert_parent() {
    let bytes = saved_folder("Props");
    let mut document = StudioDocument::blank();
    let world_root = world_root(&document);
    let imported = document
        .import_instances(&bytes, None, "Props.astx")
        .expect("imports");

    assert_eq!(imported.instances, 2, "the folder and the part in it");
    assert_eq!(imported.destinations, vec!["World".to_owned()]);
    let props = child(&document, world_root, "Props").expect("the folder came in");
    assert_eq!(imported.roots, vec![props]);
    assert_eq!(
        document.selection().collect::<Vec<InstanceId>>(),
        vec![props],
        "what was imported is what is selected"
    );
    assert!(child(&document, props, "Wall").is_some(), "with its part");
}

#[test]
fn instance_import_is_one_undo_step() {
    let bytes = saved_folder("Props");
    let mut document = StudioDocument::blank();
    let before = document.arena().iter().count();
    document
        .import_instances(&bytes, None, "Props.astx")
        .expect("imports");
    assert_eq!(document.undo_label(), Some("Import Props.astx"));
    assert!(document.undo().expect("undo"));
    assert_eq!(
        document.arena().iter().count(),
        before,
        "one Ctrl+Z takes the whole file back out"
    );
}

#[test]
fn import_uses_selected_parent() {
    let bytes = saved_folder("Props");
    let mut document = StudioDocument::blank();
    let storage = service(&document, ClassId::Shared);
    document
        .import_instances(&bytes, Some(storage), "Props.astx")
        .expect("imports");
    assert!(child(&document, storage, "Props").is_some());
    assert!(child(&document, world_root(&document), "Props").is_none());
}

#[test]
fn place_import_merges_services() {
    let mut authored = StudioDocument::blank();
    let authored_world = world_root(&authored);
    authored
        .edit("Insert Part", |arena| {
            Ok(
                InstanceBuilder::new(ClassId::Object, "Baseplate", InstanceComponent::None)
                    .parent(authored_world)
                    .build(arena),
            )
        })
        .expect("a part");
    let storage = service(&authored, ClassId::Shared);
    authored
        .edit("Insert Folder", |arena| {
            Ok(
                InstanceBuilder::new(ClassId::Folder, "Kit", InstanceComponent::None)
                    .parent(storage)
                    .build(arena),
            )
        })
        .expect("a folder");
    let bytes = save_astx(authored.arena()).unwrap();

    let mut document = StudioDocument::blank();
    let imported = document
        .import_instances(&bytes, None, "place.astx")
        .expect("imports");
    let into = world_root(&document);
    assert!(child(&document, into, "Baseplate").is_some());
    assert!(
        child(&document, into, "World").is_none(),
        "a service merges rather than nesting"
    );
    assert!(child(&document, service(&document, ClassId::Shared), "Kit").is_some());
    assert_eq!(
        document
            .arena()
            .iter()
            .filter(|node| node.class == ClassId::World)
            .count(),
        1,
        "and there is still one world"
    );
    assert_eq!(imported.instances, 2, "the empty services bring in nothing");
    assert_eq!(
        imported.destinations,
        vec!["World".to_owned(), "Shared".to_owned()],
        "the report names where things went, in the order they went there"
    );
}

#[test]
fn renamed_service_merges_by_class() {
    let mut authored = StudioDocument::blank();
    let theirs = service(&authored, ClassId::World);
    authored
        .edit("Insert Part", |arena| {
            arena.set_name(theirs, "World".into()).expect("renamed");
            Ok(
                InstanceBuilder::new(ClassId::Object, "Baseplate", InstanceComponent::None)
                    .parent(theirs)
                    .build(arena),
            )
        })
        .expect("a part");
    let bytes = save_astx(authored.arena()).unwrap();

    let mut document = StudioDocument::blank();
    document
        .import_instances(&bytes, None, "place.astx")
        .expect("imports");
    assert!(child(&document, world_root(&document), "Baseplate").is_some());
    assert_eq!(
        document
            .arena()
            .iter()
            .filter(|node| node.class == ClassId::World)
            .count(),
        1,
    );
}

#[test]
fn invalid_astx_import_rejected() {
    let mut document = StudioDocument::blank();
    let before = document.arena().iter().count();
    let error = document
        .import_instances(b"not an astx at all", None, "notes.astx")
        .expect_err("refuses");
    assert!(
        format!("{error:#}").contains("notes.astx"),
        "the refusal names the file: {error:#}"
    );
    assert_eq!(document.arena().iter().count(), before);
    assert!(!document.can_undo(), "and there is nothing to undo");
}
