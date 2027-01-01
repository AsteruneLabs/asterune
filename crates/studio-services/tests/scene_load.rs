use std::fs;

use asterune_game_core::instance::ClassId;
use asterune_studio_services::{StudioProject, scenes::SceneLoad};

#[test]
fn scene_loader_bakes_visible_meshes() {
    use asterune_game_core::instance::{
        GeometryComponent,
        object::{ComponentKind, GeometrySource, Recipe, Shape},
    };
    use asterune_game_core::reflection::Variant;

    let root = asterune_testkit::scratch_path("viewport-meshes");
    {
        let mut project = StudioProject::create(&root, "Viewport").unwrap();
        let parent = project
            .document()
            .arena()
            .iter()
            .find(|node| node.class == ClassId::World)
            .unwrap()
            .id;
        let doc = project.document_mut();
        let shown = doc.insert_object(Recipe::Mesh, Some(parent)).unwrap();
        doc.rename(shown, "Shown").unwrap();
        let hidden = doc.insert_object(Recipe::Mesh, Some(parent)).unwrap();
        doc.rename(hidden, "Hidden").unwrap();
        doc.edit("Distinct mesh", |arena| {
            for (id, shape) in [(shown, Shape::Block), (hidden, Shape::Ball)] {
                arena
                    .edit_builtin(id, ComponentKind::Geometry, |object| {
                        let mesh = GeometryComponent::from_shape(shape, glam::Vec3::splat(3.0));
                        object.geometry.as_mut().unwrap().source =
                            GeometrySource::Mesh(Box::new(mesh));
                    })
                    .unwrap();
            }
            Ok(())
        })
        .unwrap();
        doc.set_reflected_property(hidden, "Renderable.Visible", Variant::Bool(false))
            .unwrap();
        project.save().unwrap();
    }
    let mut load = SceneLoad::start(&root, "main", None);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !load.finished() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let project = load.take().unwrap();
    let arena = project.document().arena();
    let resident = |name: &str| {
        let id = arena.iter().find(|node| node.name == name).unwrap().id;
        arena
            .object(id)
            .unwrap()
            .geometry
            .as_ref()
            .unwrap()
            .source
            .mesh()
            .unwrap()
            .is_resident()
    };
    assert!(resident("Shown"));
    assert!(!resident("Hidden"));
    asterune_game_core::blobs::flush_background();
    fs::remove_dir_all(root).unwrap();
}
