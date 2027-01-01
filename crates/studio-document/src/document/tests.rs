mod animation;
mod composition;
mod fracture;

use asterune_game_core::PhysicalProperties;
use asterune_game_core::instance::object::{
    BodyMode, ComponentKind, ObjectComponent, ProximityPrompt, Recipe, Shape,
};
use asterune_game_core::instance::{InstanceBuilder, InstanceComponent, PostEffectComponent};
use asterune_game_core::reflection::{EnumValue, TransformValue, Variant};

use super::*;

fn object_at<P: Policy>(document: &Document<P>, id: InstanceId) -> &ObjectComponent {
    document.arena().object(id).expect("an Object")
}

#[test]
fn edits_undo_redo_and_branch() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let folder = document
        .edit("Insert Folder", |arena| {
            Ok(
                InstanceBuilder::new(ClassId::Folder, "Folder", InstanceComponent::None)
                    .parent(world_root)
                    .build(arena),
            )
        })
        .unwrap();

    document.rename(folder, "Gameplay").unwrap();
    assert_eq!(document.arena().get(folder).unwrap().name, "Gameplay");
    assert_eq!(document.undo_label(), Some("Rename to Gameplay"));
    document.undo().unwrap();
    assert_eq!(document.arena().get(folder).unwrap().name, "Folder");
    document.redo().unwrap();
    assert_eq!(document.arena().get(folder).unwrap().name, "Gameplay");

    document.undo().unwrap();
    document.rename(folder, "World").unwrap();
    assert!(!document.can_redo());
    assert_eq!(document.history().len(), 2);
}

#[test]
fn external_steps_follow_undo_order() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    document.rename(world_root, "Place").unwrap();
    document.mark_saved();
    document.record_external("Rename module", 7);
    assert!(!document.is_dirty(), "the place did not change");
    assert_eq!(document.undo_label(), Some("Rename module"));
    document.undo().unwrap();
    assert_eq!(document.take_external(), Some((7, true)));
    assert_eq!(document.take_external(), None, "said once");
    assert_eq!(document.arena().get(world_root).unwrap().name, "Place");
    assert!(!document.is_dirty());
    document.undo().unwrap();
    assert_eq!(document.take_external(), None, "a place step");
    assert_eq!(document.arena().get(world_root).unwrap().name, "World");
    document.redo().unwrap();
    document.redo().unwrap();
    assert_eq!(document.take_external(), Some((7, false)));
    assert!(!document.is_dirty());
}

#[test]
fn last_external_requires_external_step_at_history_tip() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    assert_eq!(document.last_external(), None);
    document.record_external("Edit graph", 9);
    assert_eq!(document.last_external(), Some(9));
    document.undo().unwrap();
    assert_eq!(document.last_external(), None, "undone");
    document.redo().unwrap();
    assert_eq!(document.last_external(), Some(9));
    document.rename(world_root, "Place").unwrap();
    assert_eq!(document.last_external(), None, "a place step came after");
}

#[test]
fn failed_edit_rolls_back() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let folder = document
        .edit("Insert Folder", |arena| {
            Ok(
                InstanceBuilder::new(ClassId::Folder, "Keep", InstanceComponent::None)
                    .parent(world_root)
                    .build(arena),
            )
        })
        .unwrap();
    document.set_selection([folder]);
    let result: Result<()> = document.edit("Broken command", |arena| {
        arena.set_name(folder, "Changed".into()).unwrap();
        Err(anyhow!("tool failed"))
    });
    assert!(result.is_err());
    assert_eq!(document.arena().get(folder).unwrap().name, "Keep");

    document.delete([folder]).unwrap();
    assert_eq!(document.selection().len(), 0);
    document.undo().unwrap();
    assert!(document.arena().get(folder).is_some());
}

#[test]
fn dirty_state_tracks_saved_snapshot() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    assert!(!document.is_dirty());
    document.rename(world_root, "Renamed").unwrap();
    assert!(document.is_dirty());
    document.mark_saved();
    assert!(!document.is_dirty());
    document.undo().unwrap();
    assert!(document.is_dirty());
    document.redo().unwrap();
    assert!(!document.is_dirty());

    document.undo().unwrap();
    document.rename(world_root, "Elsewhere").unwrap();
    assert!(document.is_dirty());
    document.undo().unwrap();
    assert!(
        document.is_dirty(),
        "undoing back past a rewritten history does not reach the saved state"
    );
    document.mark_saved();
    assert!(!document.is_dirty());
}

#[test]
fn base_instance_properties_are_undoable() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    assert!(document.arena().get(world_root).unwrap().archivable);
    document.set_archivable(world_root, false).unwrap();
    assert!(!document.arena().get(world_root).unwrap().archivable);
    assert_eq!(document.undo_label(), Some("Set Archivable"));
    document.undo().unwrap();
    assert!(document.arena().get(world_root).unwrap().archivable);
}

#[test]
fn typing_name_is_one_undo_step() {
    let mut document = StudioDocument::blank();
    let id = document.insert_object(Recipe::Block, None).unwrap();
    let before = document.history().len();
    for name in ["W", "Wa", "Wal", "Wall"] {
        document
            .set_reflected_property(id, "Name", Variant::String(name.to_owned()))
            .unwrap();
    }
    assert_eq!(document.history().len(), before + 1);
}

#[test]
fn undo_subjects_include_modified_parent() {
    let mut document = StudioDocument::blank();
    let parent = document.insert_object(Recipe::Block, None).unwrap();
    let child = document.insert_object(Recipe::Block, Some(parent)).unwrap();
    let sibling = document.insert_object(Recipe::Block, Some(parent)).unwrap();
    document
        .edit("Rename both", |arena| {
            for (id, name) in [(parent, "Folder"), (child, "Leaf")] {
                asterune_game_core::reflection::write(
                    arena,
                    id,
                    "Name",
                    Variant::String(name.to_owned()),
                )
                .map_err(|error| anyhow!("{error}"))?;
            }
            Ok(())
        })
        .unwrap();
    let mut subjects = document.undo_subjects();
    subjects.sort_unstable();
    assert_eq!(subjects, vec![parent, child], "not {sibling}");
}

#[test]
fn attribute_edits_have_distinct_history() {
    use asterune_game_core::reflection::Variant;

    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let before = document.history().len();

    document
        .add_attribute(world_root, "Score", Variant::Float(0.0))
        .unwrap();
    assert_eq!(document.history().len(), before + 1);
    assert!(
        document
            .add_attribute(world_root, "Score", Variant::Float(99.0))
            .is_err(),
        "Add must never overwrite an existing attribute"
    );
    assert_eq!(document.history().len(), before + 1);

    document
        .set_attribute(world_root, "Score", Variant::Float(60.0))
        .unwrap();
    document
        .set_attribute(world_root, "Score", Variant::Float(90.0))
        .unwrap();
    assert_eq!(
        document.history().len(),
        before + 2,
        "consecutive value edits coalesce"
    );

    document.remove_attribute(world_root, "Score").unwrap();
    assert_eq!(
        document.history().len(),
        before + 3,
        "remove is not folded into the preceding value edit"
    );
    assert_eq!(document.arena().attribute(world_root, "Score"), None);

    document.undo().unwrap();
    assert_eq!(
        document.arena().attribute(world_root, "Score"),
        Some(&Variant::Float(90.0))
    );
    document.undo().unwrap();
    assert_eq!(
        document.arena().attribute(world_root, "Score"),
        Some(&Variant::Float(0.0))
    );
    document.undo().unwrap();
    assert_eq!(document.arena().attribute(world_root, "Score"), None);

    let history = document.history().len();
    assert!(
        document
            .add_attribute(world_root, "has space", Variant::Bool(true))
            .is_err()
    );
    assert_eq!(document.history().len(), history);
}

#[test]
fn inserted_classes_have_default_components() {
    let mut document = StudioDocument::blank();
    let sound = document.insert_instance(ClassId::Sound, None).unwrap();
    assert!(matches!(
        document.arena().get(sound).unwrap().component,
        InstanceComponent::Sound(_)
    ));
    assert_eq!(
        document.arena().get(sound).unwrap().parent,
        document
            .arena()
            .iter()
            .find(|node| node.class == ClassId::Audio)
            .map(|node| node.id)
    );
    let screen = document.insert_instance(ClassId::ScreenGui, None).unwrap();
    let label = document
        .insert_instance(ClassId::TextLabel, Some(screen))
        .unwrap();
    assert!(matches!(
        document.arena().get(label).unwrap().component,
        InstanceComponent::GuiObject(_)
    ));
    assert_eq!(document.arena().get(label).unwrap().parent, Some(screen));
    assert!(document.insert_instance(ClassId::World, None).is_err());
    let refused = document
        .insert_instance(ClassId::TextLabel, Some(sound))
        .expect_err("a TextLabel does not go in a Sound");
    assert_eq!(
        refused.to_string(),
        "Cannot insert TextLabel: Sound accepts only SoundEffect"
    );
}

#[test]
fn duplicate_deep_clones_and_rebinds() {
    let mut document = StudioDocument::blank();
    let folder = document.insert_object(Recipe::Group, None).unwrap();
    document.rename(folder, "Gameplay").unwrap();
    let part = document.insert_object(Recipe::Block, Some(folder)).unwrap();
    document.rename(part, "Platform").unwrap();
    let object = document
        .insert_instance(ClassId::Weld, Some(folder))
        .unwrap();
    document
        .set_reflected_property(object, "Object0", Variant::Instance(Some(part)))
        .unwrap();

    let clone = document.duplicate(folder).unwrap();
    let clone_node = document.arena().get(clone).unwrap();
    assert_eq!(clone_node.name, "Gameplay Copy");
    assert_eq!(
        clone_node.parent,
        document.arena().get(folder).unwrap().parent
    );
    assert_eq!(clone_node.children.len(), 2);
    let cloned_part = clone_node
        .children
        .iter()
        .copied()
        .find(|id| document.arena().get(*id).unwrap().class == ClassId::Object)
        .unwrap();
    let cloned_object = clone_node
        .children
        .iter()
        .copied()
        .find(|id| document.arena().get(*id).unwrap().class == ClassId::Weld)
        .unwrap();
    let cloned_part_node = document.arena().get(cloned_part).unwrap();
    assert_eq!(cloned_part_node.name, "Platform");
    assert!(
        object_at(&document, cloned_part).geometry.is_some(),
        "the cloned Object keeps its components"
    );
    assert!(matches!(
        document.arena().get(cloned_object).unwrap().component,
        InstanceComponent::PartLink(ref link) if link.object0 == Some(cloned_part)
    ));
    assert_eq!(document.undo_label(), Some("Duplicate Gameplay"));
    document.undo().unwrap();
    assert!(document.arena().get(clone).is_none());

    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    assert!(document.duplicate(world_root).is_err());
}

#[test]
fn part_properties_undoable() {
    let mut document = StudioDocument::blank();
    let part = document.insert_object(Recipe::Block, None).unwrap();
    document
        .set_reflected_property(part, "Position", Variant::Vector3([4.0, 5.0, 6.0]))
        .unwrap();
    let position = object_at(&document, part).frame.position.to_array();
    assert_eq!(position, [4.0, 5.0, 6.0]);
    assert_eq!(document.undo_label(), Some("Set Position on Block"));
    document.undo().unwrap();
    let position = object_at(&document, part).frame.position.to_array();
    assert_ne!(position, [4.0, 5.0, 6.0]);

    document
        .set_reflected_property(part, "Geometry.Size", Variant::Vector3([1.0, 0.0, 1.0]))
        .unwrap();
    assert_eq!(
        object_at(&document, part).size().y,
        asterune_game_core::world::MIN_SIZE
    );
    assert!(
        document
            .set_reflected_property(part, "Position", Variant::Vector3([f32::NAN, 0.0, 0.0]))
            .is_err()
    );
    document
        .set_reflected_property(part, "Rotation", Variant::Vector3([0.0, 90.0, 0.0]))
        .unwrap();
    document
        .set_reflected_property(part, "Renderable.Color", Variant::Color([2.0, -1.0, 0.5]))
        .unwrap();
    document
        .set_reflected_property(
            part,
            "Geometry.Shape",
            Variant::Enum(asterune_game_core::reflection::EnumValue {
                enum_name: "Shape",
                value: Shape::Cylinder as u32,
            }),
        )
        .unwrap();
    let authored = object_at(&document, part);
    let color =
        asterune_game_core::reflection::read(document.arena(), part, "Renderable.Color").unwrap();
    assert_eq!(color, Variant::Color([1.0, 0.0, 0.5]));
    assert_eq!(
        authored.geometry.as_ref().unwrap().shape(),
        Some(Shape::Cylinder)
    );
    assert!(
        authored
            .frame
            .rotation
            .mul_vec3(glam::Vec3::Z)
            .abs_diff_eq(glam::Vec3::X, 1e-4)
    );
}

#[test]
fn script_properties_round_trip() {
    let mut document = StudioDocument::blank();
    let script = document.insert_instance(ClassId::Script, None).unwrap();
    let module = document
        .insert_instance(ClassId::ModuleScript, None)
        .unwrap();
    let source = "local part = Instance.new(\"Part\")\npart.Parent = world\n";
    document
        .set_script_property(script, ScriptProperty::Source(source.into()))
        .unwrap();
    document
        .set_script_property(script, ScriptProperty::Disabled(true))
        .unwrap();
    assert!(
        document
            .set_script_property(module, ScriptProperty::Disabled(true))
            .is_err()
    );

    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    let authored = match &restored.arena().get(script).unwrap().component {
        InstanceComponent::Script(value) => value,
        _ => panic!("Script must retain its component"),
    };
    assert_eq!(authored.source, source);
    assert!(authored.disabled);

    document.undo().unwrap();
    let authored = match &document.arena().get(script).unwrap().component {
        InstanceComponent::Script(value) => value,
        _ => unreachable!(),
    };
    assert!(!authored.disabled);
    document.undo().unwrap();
    let authored = match &document.arena().get(script).unwrap().component {
        InstanceComponent::Script(value) => value,
        _ => unreachable!(),
    };
    assert!(authored.source.is_empty());
}

#[test]
fn part_physics_properties_round_trip() {
    let mut document = StudioDocument::blank();
    let part = document.insert_object(Recipe::Block, None).unwrap();
    document
        .set_reflected_property(
            part,
            "RigidBody.LinearVelocity",
            Variant::Vector3([1.0, 2.0, 3.0]),
        )
        .unwrap();
    document
        .set_reflected_property(
            part,
            "RigidBody.AngularVelocity",
            Variant::Vector3([4.0, 5.0, 6.0]),
        )
        .unwrap();
    let custom = PhysicalProperties::custom(2.5, 0.8, 0.25, 3.0, 4.0);
    document
        .set_reflected_property(
            part,
            "Collider.CustomPhysicalProperties",
            (Some(custom)).map_or(Variant::Nil, Variant::PhysicalProperties),
        )
        .unwrap();

    let custom_of =
        |object: &ObjectComponent| object.collider.as_ref().unwrap().custom_physical_properties;
    let authored = object_at(&document, part);
    let body = authored.body.as_ref().unwrap();
    assert_eq!(body.linear_velocity.to_array(), [1.0, 2.0, 3.0]);
    assert_eq!(body.angular_velocity.to_array(), [4.0, 5.0, 6.0]);
    assert_eq!(custom_of(authored), Some(custom));

    let astx = document.to_astx().unwrap();
    let restored = StudioDocument::from_astx(&astx).unwrap();
    let restored_part = object_at(&restored, part);
    assert_eq!(custom_of(restored_part), Some(custom));
    assert_eq!(
        restored_part
            .body
            .as_ref()
            .unwrap()
            .linear_velocity
            .to_array(),
        [1.0, 2.0, 3.0]
    );

    document.undo().unwrap();
    assert!(custom_of(object_at(&document, part)).is_none());
    document.redo().unwrap();
    assert_eq!(custom_of(object_at(&document, part)), Some(custom));

    assert!(
        document
            .set_reflected_property(
                part,
                "Collider.CustomPhysicalProperties",
                (Some(PhysicalProperties {
                    density: f32::NAN,
                    friction: 0.3,
                    elasticity: 0.5,
                    friction_weight: 1.0,
                    elasticity_weight: 1.0,
                }))
                .map_or(Variant::Nil, Variant::PhysicalProperties)
            )
            .is_err()
    );
    let history_before_reset = document.history().len();
    document
        .set_reflected_property(part, "Collider.CustomPhysicalProperties", Variant::Nil)
        .unwrap();
    assert_eq!(document.history().len(), history_before_reset - 1);
    assert!(custom_of(object_at(&document, part)).is_none());
}

#[test]
fn lighting_properties_round_trip() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let lighting = document
        .insert_instance(ClassId::Environment, Some(world_root))
        .unwrap();
    let part = document
        .insert_object(Recipe::Block, Some(world_root))
        .unwrap();
    assert!(
        document
            .insert_instance(ClassId::PointLight, Some(world_root))
            .is_err()
    );
    use asterune_game_core::instance::object::ComponentKind;
    assert!(
        document
            .add_builtin([world_root], ComponentKind::Sky)
            .is_err(),
        "a Sky is an Environment's"
    );
    assert!(
        document.add_builtin([part], ComponentKind::Blur).is_err(),
        "a post effect is an Environment's, a Volume's or a Camera's"
    );
    let point = document
        .insert_instance(ClassId::PointLight, Some(part))
        .unwrap();
    let spot = document
        .insert_instance(ClassId::SpotLight, Some(part))
        .unwrap();
    for kind in [
        ComponentKind::Sky,
        ComponentKind::Blur,
        ComponentKind::ColorCorrection,
    ] {
        document.add_builtin([lighting], kind).unwrap();
    }

    document
        .set_reflected_property(point, "Color", Variant::Color([1.0, 0.5, 0.25]))
        .unwrap();
    document
        .set_reflected_property(point, "Brightness", Variant::Float(3.0))
        .unwrap();
    document
        .set_reflected_property(spot, "Angle", Variant::Float(55.0))
        .unwrap();
    document
        .set_reflected_property(spot, "Face", Variant::Int(1))
        .unwrap();
    document
        .set_reflected_property(
            lighting,
            "Sky.SkyboxUp",
            Variant::ContentId("asset://sky-up".into()),
        )
        .unwrap();
    document
        .set_reflected_property(lighting, "Sky.StarCount", Variant::Int(9000))
        .unwrap();
    document
        .set_reflected_property(lighting, "Blur.Size", Variant::Float(20.0))
        .unwrap();
    document
        .set_reflected_property(lighting, "ColorCorrection.Contrast", Variant::Float(0.4))
        .unwrap();
    document
        .set_reflected_property(
            lighting,
            "ColorCorrection.TintColor",
            Variant::Color([0.2, 0.3, 0.4]),
        )
        .unwrap();

    assert!(
        document
            .set_reflected_property(spot, "Face", Variant::Int(9))
            .is_err()
    );
    assert!(
        document
            .set_reflected_property(lighting, "Blur.Contrast", Variant::Float(1.0))
            .is_err()
    );

    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    match &restored.arena().get(point).unwrap().component {
        InstanceComponent::Light(light) => {
            assert_eq!(light.color, [1.0, 0.5, 0.25]);
            assert_eq!(light.brightness, 3.0);
        }
        _ => panic!("PointLight must retain its component"),
    }
    let components = restored.arena().environment_components(lighting).unwrap();
    let sky = components.sky().expect("the Sky");
    assert_eq!(sky.skybox_up, "asset://sky-up");
    assert_eq!(sky.star_count, 5000, "kept to its range");
    let effects: Vec<_> = components.post_effects().collect();
    assert!(matches!(effects[0], PostEffectComponent::Blur { size, .. } if *size == 20.0));
    assert!(matches!(
        effects[1],
        PostEffectComponent::ColorCorrection { contrast, tint, .. }
            if *contrast == 0.4 && *tint == [0.2, 0.3, 0.4]
    ));

    document.undo().unwrap();
    let tint = |document: &StudioDocument| {
        document
            .arena()
            .environment_components(lighting)
            .and_then(|components| {
                components.post_effects().find_map(|effect| match effect {
                    PostEffectComponent::ColorCorrection { tint, .. } => Some(*tint),
                    _ => None,
                })
            })
    };
    assert_eq!(tint(&document), Some([1.0; 3]));
    document.redo().unwrap();
    assert_eq!(tint(&document), Some([0.2, 0.3, 0.4]));
}

#[test]
fn gui_text_properties_round_trip() {
    use asterune_game_core::reflection::UDimValue;

    let mut document = StudioDocument::blank();
    let starter_gui = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let screen = document
        .insert_instance(ClassId::ScreenGui, Some(starter_gui))
        .unwrap();
    let button = document
        .insert_instance(ClassId::TextButton, Some(screen))
        .unwrap();
    let frame = document
        .insert_instance(ClassId::Frame, Some(screen))
        .unwrap();
    let image_button = document
        .insert_instance(ClassId::ImageButton, Some(screen))
        .unwrap();
    let text_box = document
        .insert_instance(ClassId::TextBox, Some(screen))
        .unwrap();
    let scrolling = document
        .insert_instance(ClassId::ScrollingFrame, Some(screen))
        .unwrap();

    document
        .set_reflected_property(
            button,
            "Position",
            Variant::UDim2([
                UDimValue {
                    scale: 0.5,
                    offset: -80,
                },
                UDimValue {
                    scale: 0.75,
                    offset: 12,
                },
            ]),
        )
        .unwrap();
    document
        .set_reflected_property(
            button,
            "Size",
            Variant::UDim2([
                UDimValue {
                    scale: 0.0,
                    offset: 160,
                },
                UDimValue {
                    scale: 0.0,
                    offset: 48,
                },
            ]),
        )
        .unwrap();
    document
        .set_reflected_property(button, "AnchorPoint", Variant::Vector2([0.5, 1.0]))
        .unwrap();
    document
        .set_reflected_property(button, "BackgroundColor", Variant::Color([0.2, 0.4, 1.0]))
        .unwrap();
    document
        .set_reflected_property(button, "AutomaticSize", Variant::Int(3))
        .unwrap();
    document
        .set_reflected_property(button, "InputSink", Variant::Int(100))
        .unwrap();
    document
        .set_reflected_property(button, "Text", Variant::String("Launch".into()))
        .unwrap();
    document
        .set_reflected_property(button, "FontWeight", Variant::Int(600))
        .unwrap();
    document
        .set_reflected_property(button, "TextSize", Variant::Float(24.0))
        .unwrap();
    document
        .set_reflected_property(button, "TextColor", Variant::Color([1.0, 0.8, 0.2]))
        .unwrap();
    document
        .set_reflected_property(button, "TextXAlignment", Variant::Int(0))
        .unwrap();
    document
        .set_reflected_property(button, "TextWrapped", Variant::Bool(true))
        .unwrap();
    document
        .set_reflected_property(
            image_button,
            "Image",
            Variant::ContentId("asset://hud-icon".into()),
        )
        .unwrap();
    document
        .set_reflected_property(image_button, "ImageColor", Variant::Color([0.1, 0.2, 0.3]))
        .unwrap();
    document
        .set_reflected_property(image_button, "ImageTransparency", Variant::Float(0.4))
        .unwrap();
    document
        .set_reflected_property(
            image_button,
            "ImageRectOffset",
            Variant::Vector2([8.0, 16.0]),
        )
        .unwrap();
    document
        .set_reflected_property(
            image_button,
            "ImageRectSize",
            Variant::Vector2([128.0, 64.0]),
        )
        .unwrap();
    document
        .set_reflected_property(image_button, "ScaleType", Variant::Int(1))
        .unwrap();
    document
        .set_reflected_property(
            image_button,
            "SliceCenter",
            Variant::String("4,5,60,61".into()),
        )
        .unwrap();
    document
        .set_reflected_property(image_button, "AutoButtonColor", Variant::Bool(false))
        .unwrap();
    document
        .set_reflected_property(image_button, "Modal", Variant::Bool(true))
        .unwrap();
    document
        .set_reflected_property(text_box, "ClearTextOnFocus", Variant::Bool(false))
        .unwrap();
    document
        .set_reflected_property(text_box, "MultiLine", Variant::Bool(true))
        .unwrap();
    document
        .set_reflected_property(text_box, "TextEditable", Variant::Bool(false))
        .unwrap();
    document
        .set_reflected_property(scrolling, "ScrollingEnabled", Variant::Bool(false))
        .unwrap();
    document
        .set_reflected_property(scrolling, "CanvasPosition", Variant::Vector2([12.0, 24.0]))
        .unwrap();
    document
        .set_reflected_property(
            scrolling,
            "CanvasSize",
            Variant::UDim2([
                UDimValue {
                    scale: 2.0,
                    offset: 100,
                },
                UDimValue {
                    scale: 3.0,
                    offset: 200,
                },
            ]),
        )
        .unwrap();
    document
        .set_reflected_property(scrolling, "ScrollBarThickness", Variant::Int(18))
        .unwrap();

    assert!(
        document
            .set_reflected_property(frame, "Text", Variant::String("invalid".into()))
            .is_err()
    );
    assert!(
        document
            .set_reflected_property(frame, "Image", Variant::ContentId("invalid".into()))
            .is_err()
    );
    assert!(
        document
            .set_reflected_property(button, "AutomaticSize", Variant::Int(9))
            .is_err()
    );
    assert!(
        document
            .set_reflected_property(
                button,
                "Position",
                Variant::UDim2([
                    UDimValue {
                        scale: f32::NAN,
                        offset: 0,
                    },
                    UDimValue {
                        scale: 0.0,
                        offset: 0,
                    },
                ])
            )
            .is_err()
    );

    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    let gui = match &restored.arena().get(button).unwrap().component {
        InstanceComponent::GuiObject(gui) => gui,
        _ => panic!("TextButton must retain its GuiObject component"),
    };
    assert_eq!(gui.position[0].scale, 0.5);
    assert_eq!(gui.position[0].offset, -80);
    assert_eq!(gui.size[0].offset, 160);
    assert_eq!(gui.anchor_point, [0.5, 1.0]);
    assert_eq!(gui.background_color, [0.2, 0.4, 1.0]);
    assert_eq!(gui.automatic_size, 3);
    assert_eq!(gui.input_sink, 100);
    let text = gui.text.as_ref().unwrap();
    assert_eq!(text.text, "Launch");
    assert_eq!(text.font_weight, 600);
    assert_eq!(text.text_size, 24.0);
    assert_eq!(text.font_size, 24);
    assert_eq!(text.text_color, [1.0, 0.8, 0.2]);
    assert_eq!(text.text_x_alignment.wire_value(), 0);
    assert!(text.text_wrapped);

    let image_gui = match &restored.arena().get(image_button).unwrap().component {
        InstanceComponent::GuiObject(gui) => gui,
        _ => panic!("ImageButton must retain its GuiObject component"),
    };
    let image = image_gui.image.as_ref().unwrap();
    assert_eq!(image.image, "asset://hud-icon");
    assert_eq!(image.image_color, [0.1, 0.2, 0.3]);
    assert_eq!(image.image_transparency, 0.4);
    assert_eq!(image.image_rect_offset, [8.0, 16.0]);
    assert_eq!(image.image_rect_size, [128.0, 64.0]);
    assert_eq!(image.scale_type, 1);
    assert_eq!(image.slice_center, [4.0, 5.0, 60.0, 61.0]);
    assert!(!image_gui.button.as_ref().unwrap().auto_button_color);
    assert!(image_gui.button.as_ref().unwrap().modal);

    let text_box_gui = match &restored.arena().get(text_box).unwrap().component {
        InstanceComponent::GuiObject(gui) => gui,
        _ => panic!("TextBox must retain its GuiObject component"),
    };
    assert!(!text_box_gui.text_box.as_ref().unwrap().clear_text_on_focus);
    assert!(text_box_gui.text_box.as_ref().unwrap().multi_line);
    assert!(!text_box_gui.text_box.as_ref().unwrap().text_editable);

    let scrolling_gui = match &restored.arena().get(scrolling).unwrap().component {
        InstanceComponent::GuiObject(gui) => gui,
        _ => panic!("ScrollingFrame must retain its GuiObject component"),
    };
    let scrolling_properties = scrolling_gui.scrolling.as_ref().unwrap();
    assert!(!scrolling_properties.scrolling_enabled);
    assert_eq!(scrolling_properties.canvas_position, [12.0, 24.0]);
    assert_eq!(scrolling_properties.canvas_size[0].scale, 2.0);
    assert_eq!(scrolling_properties.canvas_size[1].offset, 200);
    assert_eq!(scrolling_properties.scroll_bar_thickness, 18);

    document.undo().unwrap();
    let gui = match &document.arena().get(scrolling).unwrap().component {
        InstanceComponent::GuiObject(gui) => gui,
        _ => panic!("ScrollingFrame must retain its GuiObject component"),
    };
    assert_eq!(gui.scrolling.as_ref().unwrap().scroll_bar_thickness, 12);
    document.redo().unwrap();
}

#[test]
fn gui_layers_and_layouts_round_trip() {
    let mut document = StudioDocument::blank();
    let screen = document.insert_instance(ClassId::ScreenGui, None).unwrap();
    let wall = document.insert_object(Recipe::Block, None).unwrap();
    let billboard = document
        .insert_instance(ClassId::BillboardGui, Some(wall))
        .unwrap();
    let surface = document
        .insert_instance(ClassId::SurfaceGui, Some(wall))
        .unwrap();
    let frame = document
        .insert_instance(ClassId::Frame, Some(screen))
        .unwrap();
    for kind in ["Layout", "Padding", "Scale", "SizeLimit", "TextSizeLimit"] {
        document.add_components(&[frame], kind).unwrap();
    }
    let udim = |scale, offset| asterune_game_core::reflection::UDimValue { scale, offset };

    document
        .set_reflected_property(screen, "Enabled", Variant::Bool(false))
        .unwrap();
    document
        .set_reflected_property(
            billboard,
            "Size",
            Variant::UDim2([udim(0.5, 12), udim(0.25, 34)]),
        )
        .unwrap();
    document
        .set_reflected_property(billboard, "ViewOffset", Variant::Vector3([1.0, 2.0, 3.0]))
        .unwrap();
    document
        .set_reflected_property(
            billboard,
            "ExtentsOffset",
            Variant::Vector3([4.0, 5.0, 6.0]),
        )
        .unwrap();
    document
        .set_reflected_property(billboard, "SizeOffset", Variant::Vector2([0.2, 0.8]))
        .unwrap();
    document
        .set_reflected_property(billboard, "AlwaysOnTop", Variant::Bool(true))
        .unwrap();
    document
        .set_reflected_property(billboard, "Active", Variant::Bool(true))
        .unwrap();
    document
        .set_reflected_property(surface, "CanvasSize", Variant::Vector2([0.0, 1024.0]))
        .unwrap();
    document
        .set_reflected_property(surface, "Face", Variant::Int(2))
        .unwrap();

    let set = |document: &mut StudioDocument, name: &str, value: Variant| {
        document.set_reflected_property(frame, name, value).unwrap();
    };
    set(&mut document, "Layout.Flow", Variant::Int(4));
    set(&mut document, "Layout.Gap", Variant::UDim(udim(0.1, 8)));
    set(
        &mut document,
        "Layout.CellSize",
        Variant::UDim2([udim(0.25, 1), udim(0.5, 2)]),
    );
    set(
        &mut document,
        "Layout.CellPadding",
        Variant::UDim2([udim(0.0, 3), udim(0.0, 4)]),
    );
    set(&mut document, "Layout.Page", Variant::Int(2));
    for (name, value) in [
        ("Padding.Left", udim(0.1, 1)),
        ("Padding.Right", udim(0.2, 2)),
        ("Padding.Top", udim(0.3, 3)),
        ("Padding.Bottom", udim(0.4, 4)),
    ] {
        set(&mut document, name, Variant::UDim(value));
    }
    set(&mut document, "Scale.Value", Variant::Float(-2.0));
    set(
        &mut document,
        "SizeLimit.MinSize",
        Variant::Vector2([0.0, 12.0]),
    );
    set(
        &mut document,
        "SizeLimit.MaxSize",
        Variant::Vector2([640.0, 480.0]),
    );
    set(&mut document, "TextSizeLimit.Min", Variant::Int(-4));
    set(&mut document, "TextSizeLimit.Max", Variant::Int(72));

    assert!(
        document
            .set_reflected_property(screen, "Face", Variant::Int(5))
            .is_err()
    );
    assert!(
        document
            .set_reflected_property(screen, "Layout.Gap", Variant::UDim(udim(0.0, 1)))
            .is_err(),
        "a ScreenGui given no Layout has no Layout.Gap"
    );

    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    let layer = |id| match &restored.arena().get(id).unwrap().component {
        InstanceComponent::GuiLayer(value) => value,
        _ => panic!("expected GUI layer"),
    };
    assert!(!layer(screen).enabled);
    assert_eq!(layer(billboard).size[0], udim(0.5, 12));
    assert_eq!(layer(billboard).view_offset, [1.0, 2.0, 3.0]);
    assert_eq!(layer(billboard).extents_offset, [4.0, 5.0, 6.0]);
    assert_eq!(layer(billboard).size_offset, [0.2, 0.8]);
    assert!(layer(billboard).always_on_top);
    assert!(layer(billboard).active);
    assert_eq!(layer(surface).canvas_size, [0.0, 1024.0]);
    assert_eq!(layer(surface).face, 2);

    use asterune_game_core::gui::GuiLayoutKind as G;
    let components = restored.arena().gui_components(frame).unwrap();
    let layout = |kind| components.get(kind).unwrap();
    assert_eq!(layout(G::Layout).flow, asterune_game_core::gui::Flow::Grid);
    assert_eq!(layout(G::Layout).gap, udim(0.1, 8));
    assert_eq!(layout(G::Layout).cell_size[1], udim(0.5, 2));
    assert_eq!(layout(G::Layout).cell_padding[1].offset, 4);
    assert_eq!(layout(G::Layout).page, 2);
    assert_eq!(layout(G::Padding).padding_bottom, udim(0.4, 4));
    assert_eq!(layout(G::Scale).scale, 0.0);
    assert_eq!(layout(G::SizeConstraint).min_size, [0.0, 12.0]);
    assert_eq!(layout(G::SizeConstraint).max_size, [640.0, 480.0]);
    assert_eq!(layout(G::TextSizeConstraint).min_text_size, 1);
    assert_eq!(layout(G::TextSizeConstraint).max_text_size, 72);

    document.undo().unwrap();
    let limit = document
        .arena()
        .gui_components(frame)
        .unwrap()
        .get(G::TextSizeConstraint)
        .unwrap()
        .max_text_size;
    assert_eq!(limit, 100);
    document.redo().unwrap();
}

#[test]
fn audio_properties_round_trip() {
    let mut document = StudioDocument::blank();
    let sound_service = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::Audio)
        .unwrap()
        .id;
    let sound = document.insert_instance(ClassId::Sound, None).unwrap();
    let group = document.insert_instance(ClassId::SoundGroup, None).unwrap();
    let chorus = document
        .insert_instance(ClassId::ChorusSoundEffect, Some(sound))
        .unwrap();
    let flange = document
        .insert_instance(ClassId::FlangeSoundEffect, Some(sound))
        .unwrap();
    let echo = document
        .insert_instance(ClassId::EchoSoundEffect, Some(sound))
        .unwrap();
    let equalizer = document
        .insert_instance(ClassId::EqualizerSoundEffect, Some(group))
        .unwrap();
    let pitch = document
        .insert_instance(ClassId::PitchShiftSoundEffect, Some(sound))
        .unwrap();
    let tremolo = document
        .insert_instance(ClassId::TremoloSoundEffect, Some(sound))
        .unwrap();
    let distortion = document
        .insert_instance(ClassId::DistortionSoundEffect, Some(sound))
        .unwrap();
    let compressor = document
        .insert_instance(ClassId::CompressorSoundEffect, Some(group))
        .unwrap();

    for (name, value) in [
        (
            "Asset",
            Variant::ContentId("asset://music/theme.ogg".into()),
        ),
        ("Volume", Variant::Float(12.0)),
        ("PlaybackSpeed", Variant::Float(-2.0)),
        ("Looped", Variant::Bool(true)),
        ("PlaybackPosition", Variant::Float(14.5)),
        ("RolloffMinDistance", Variant::Float(80.0)),
        ("RolloffMaxDistance", Variant::Float(20.0)),
        ("RollOffMode", Variant::Int(2)),
    ] {
        document.set_reflected_property(sound, name, value).unwrap();
    }
    document
        .set_reflected_property(group, "Volume", Variant::Float(-4.0))
        .unwrap();
    let ears = document.insert_instance(ClassId::Object, None).unwrap();
    for (name, value) in [
        ("RespectFilteringEnabled", Variant::Bool(false)),
        ("MasterVolume", Variant::Float(4.0)),
        ("Listener", Variant::Instance(Some(ears))),
    ] {
        document
            .set_reflected_property(sound_service, name, value)
            .unwrap();
    }
    document
        .set_reflected_property(chorus, "Enabled", Variant::Bool(false))
        .unwrap();
    document
        .set_reflected_property(chorus, "Priority", Variant::Int(12))
        .unwrap();

    for (id, field, value) in [
        (chorus, "Depth", 0.11),
        (chorus, "Rate", 0.12),
        (chorus, "Mix", 0.13),
        (flange, "Depth", 0.21),
        (flange, "Rate", 0.22),
        (flange, "Mix", 0.23),
        (echo, "Delay", 0.31),
        (echo, "Decay", 0.32),
        (echo, "DryLevel", 0.33),
        (echo, "WetLevel", 0.34),
        (echo, "Feedback", 0.35),
        (equalizer, "LowGain", 1.1),
        (equalizer, "MidGain", 1.2),
        (equalizer, "HighGain", 1.3),
        (equalizer, "LowFrequency", 210.0),
        (equalizer, "MidFrequency", 810.0),
        (equalizer, "HighFrequency", 3210.0),
        (pitch, "Octave", 1.5),
        (tremolo, "Depth", 0.41),
        (tremolo, "Duty", 0.42),
        (tremolo, "Frequency", 6.0),
        (distortion, "Drive", 0.51),
        (distortion, "Tone", 0.52),
        (distortion, "Mix", 0.53),
        (compressor, "Threshold", -14.0),
        (compressor, "Ratio", 3.0),
        (compressor, "Attack", 0.61),
        (compressor, "Release", 0.62),
        (compressor, "GainMakeup", 4.0),
    ] {
        document
            .set_reflected_property(id, field, Variant::Float(value))
            .unwrap();
    }
    assert!(
        document
            .set_reflected_property(sound, "RollOffMode", Variant::Int(9))
            .is_err()
    );

    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    let InstanceComponent::Sound(sound_value) = &restored.arena().get(sound).unwrap().component
    else {
        panic!("expected Sound")
    };
    assert_eq!(sound_value.sound_id, "asset://music/theme.ogg");
    assert_eq!(sound_value.volume, 10.0);
    assert_eq!(sound_value.pitch, 0.0);
    assert!(sound_value.looped);
    assert!(!sound_value.is_playing);
    assert_eq!(sound_value.time_position, 14.5);
    assert_eq!(sound_value.min_distance, 80.0);
    assert_eq!(sound_value.max_distance, 80.0);
    assert_eq!(sound_value.rolloff_mode, 2);
    let InstanceComponent::SoundGroup(group_value) =
        &restored.arena().get(group).unwrap().component
    else {
        panic!("expected SoundGroup")
    };
    assert_eq!(group_value.volume, 0.0);
    let InstanceComponent::Audio(service) = &restored.arena().get(sound_service).unwrap().component
    else {
        panic!("expected Audio")
    };
    assert!(!service.respect_filtering_enabled);
    assert_eq!(service.master_volume, 1.0);
    assert_eq!(service.listener, Some(ears), "heard from an Object");

    let effect = |id| match &restored.arena().get(id).unwrap().component {
        InstanceComponent::SoundEffect(value) => value,
        _ => panic!("expected SoundEffect"),
    };
    assert!(!effect(chorus).enabled);
    assert_eq!(effect(chorus).priority, 12);
    assert_eq!(
        (
            effect(chorus).depth,
            effect(chorus).rate,
            effect(chorus).mix
        ),
        (0.11, 0.12, 0.13)
    );
    assert_eq!(
        (
            effect(flange).depth,
            effect(flange).rate,
            effect(flange).mix
        ),
        (0.21, 0.22, 0.23)
    );
    assert_eq!(
        (
            effect(echo).delay,
            effect(echo).decay,
            effect(echo).dry_level,
            effect(echo).wet_level,
            effect(echo).feedback
        ),
        (0.31, 0.32, 0.33, 0.34, 0.35)
    );
    assert_eq!(
        (
            effect(equalizer).low_gain,
            effect(equalizer).mid_gain,
            effect(equalizer).high_gain
        ),
        (1.1, 1.2, 1.3)
    );
    assert_eq!(
        (
            effect(equalizer).low_frequency,
            effect(equalizer).mid_frequency,
            effect(equalizer).high_frequency
        ),
        (210.0, 810.0, 3210.0)
    );
    assert_eq!(effect(pitch).octave, 1.5);
    assert_eq!(
        (
            effect(tremolo).depth,
            effect(tremolo).duty,
            effect(tremolo).frequency
        ),
        (0.41, 0.42, 6.0)
    );
    assert_eq!(
        (
            effect(distortion).drive,
            effect(distortion).tone,
            effect(distortion).mix
        ),
        (0.51, 0.52, 0.53)
    );
    assert_eq!(
        (
            effect(compressor).threshold,
            effect(compressor).ratio,
            effect(compressor).attack,
            effect(compressor).release,
            effect(compressor).gain_makeup
        ),
        (-14.0, 3.0, 0.61, 0.62, 4.0)
    );

    document.undo().unwrap();
    let InstanceComponent::SoundEffect(effect) =
        &document.arena().get(compressor).unwrap().component
    else {
        panic!("expected SoundEffect")
    };
    assert_eq!(effect.gain_makeup, 0.0);
    document.redo().unwrap();
}

#[test]
fn face_beam_trail_properties_round_trip() {
    let mut document = StudioDocument::blank();
    let part = document.insert_object(Recipe::Block, None).unwrap();
    let decal = document
        .insert_instance(ClassId::Decal, Some(part))
        .unwrap();
    let texture = document
        .insert_instance(ClassId::Decal, Some(part))
        .unwrap();
    let beam = document.insert_instance(ClassId::Beam, Some(part)).unwrap();
    let trail = document
        .insert_instance(ClassId::Trail, Some(part))
        .unwrap();

    for (id, (name, value)) in [
        (
            decal,
            ("Texture", Variant::ContentId("asset://mark.png".into())),
        ),
        (decal, ("Face", Variant::Int(1))),
        (decal, ("Transparency", Variant::Float(1.0))),
        (
            texture,
            ("Texture", Variant::ContentId("asset://tiles.png".into())),
        ),
        (texture, ("Tiled", Variant::Bool(true))),
        (texture, ("MetersPerTileU", Variant::Float(4.0))),
        (texture, ("MetersPerTileV", Variant::Float(8.0))),
    ] {
        document.set_reflected_property(id, name, value).unwrap();
    }

    for (name, value) in [
        ("Enabled", Variant::Bool(false)),
        ("Color", Variant::Color([1.2, 0.4, -0.2])),
        ("Transparency", Variant::Float(-2.0)),
        ("Width0", Variant::Float(-3.0)),
        ("Width1", Variant::Float(2.5)),
        ("Texture", Variant::ContentId("asset://beam.png".into())),
        ("TextureSpeed", Variant::Float(-4.0)),
    ] {
        document.set_reflected_property(beam, name, value).unwrap();
    }
    for (name, value) in [
        ("Enabled", Variant::Bool(false)),
        ("Lifetime", Variant::Float(-4.0)),
        ("Color", Variant::Color([0.2, 0.3, 0.4])),
        ("Transparency", Variant::Float(0.75)),
        ("MinLength", Variant::Float(0.35)),
    ] {
        document.set_reflected_property(trail, name, value).unwrap();
    }

    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    let appearance = |id| match &restored.arena().get(id).unwrap().component {
        InstanceComponent::FaceAppearance(value) => value,
        _ => panic!("expected face appearance"),
    };
    assert_eq!(appearance(decal).texture, "asset://mark.png");
    assert_eq!(appearance(decal).face, 1);
    assert_eq!(appearance(decal).transparency, 1.0);
    assert_eq!(appearance(texture).metres_per_tile_u, 4.0);
    assert_eq!(appearance(texture).metres_per_tile_v, 8.0);
    let InstanceComponent::Beam(beam_value) = &restored.arena().get(beam).unwrap().component else {
        panic!("expected Beam")
    };
    assert!(!beam_value.enabled);
    assert_eq!(beam_value.color, [1.2, 0.4, -0.2]);
    assert_eq!(beam_value.transparency, 0.0);
    assert_eq!(beam_value.width0, 0.0);
    assert_eq!(beam_value.width1, 2.5);
    assert_eq!(beam_value.texture, "asset://beam.png");
    assert_eq!(beam_value.texture_speed, -4.0);
    let InstanceComponent::Trail(trail_value) = &restored.arena().get(trail).unwrap().component
    else {
        panic!("expected Trail")
    };
    assert!(!trail_value.enabled);
    assert_eq!(trail_value.lifetime, 0.0);
    assert_eq!(trail_value.color, [0.2, 0.3, 0.4]);
    assert_eq!(trail_value.transparency, 0.75);
    assert_eq!(trail_value.min_length, 0.35);

    document.undo().unwrap();
    let InstanceComponent::Trail(trail_value) = &document.arena().get(trail).unwrap().component
    else {
        panic!("expected Trail")
    };
    assert_eq!(trail_value.min_length, 0.028, "the default MinLength");
    document.redo().unwrap();
}

#[test]
fn particle_properties_round_trip() {
    let mut document = StudioDocument::blank();
    let part = document.insert_object(Recipe::Block, None).unwrap();
    let emitter = document
        .insert_instance(ClassId::ParticleEmitter, Some(part))
        .unwrap();
    for (name, value) in [
        ("Enabled", Variant::Bool(false)),
        ("Texture", Variant::ContentId("asset://spark.png".into())),
        ("Rate", Variant::Float(-1.0)),
        ("LightEmission", Variant::Float(0.75)),
        ("VelocitySpread", Variant::Float(12.0)),
        ("Acceleration", Variant::Vector3([1.0, -2.0, 3.0])),
        ("ZOffset", Variant::Float(0.25)),
        ("VelocityInheritance", Variant::Float(0.4)),
        ("Drag", Variant::Float(0.15)),
        ("LockedToObject", Variant::Bool(true)),
        (
            "EmissionDirection",
            Variant::Enum(EnumValue {
                enum_name: "NormalId",
                value: 5,
            }),
        ),
    ] {
        document
            .set_reflected_property(emitter, name, value)
            .unwrap();
    }

    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    let particle = |id| match &restored.arena().get(id).unwrap().component {
        InstanceComponent::Particle(value) => value,
        _ => panic!("expected particle"),
    };
    assert!(!particle(emitter).enabled);
    assert_eq!(particle(emitter).texture, "asset://spark.png");
    assert_eq!(particle(emitter).rate, 0.0);
    assert_eq!(particle(emitter).acceleration, [1.0, -2.0, 3.0]);
    assert_eq!(particle(emitter).emission_direction, 5);
}

#[test]
fn frame_object_properties_round_trip() {
    let mut document = StudioDocument::blank();
    let part = document.insert_object(Recipe::Block, None).unwrap();
    document
        .set_reflected_property(part, "Position", Variant::Vector3([10.0, 0.0, 0.0]))
        .unwrap();
    let attachment = document.insert_object(Recipe::Empty, Some(part)).unwrap();
    document
        .set_reflected_property(
            attachment,
            "LocalTransform",
            transform([1.0, 2.0, 3.0], [10.0, 20.0, 30.0]),
        )
        .unwrap();
    document
        .set_reflected_property(attachment, "Locked", Variant::Bool(true))
        .unwrap();

    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    let world = restored.arena().world_pose(attachment).unwrap();
    assert!(
        world
            .position
            .abs_diff_eq(glam::Vec3::new(11.0, 2.0, 3.0), 1e-4)
    );
    assert!(restored.arena().get(attachment).unwrap().editor_locked);
}

#[test]
fn instance_references_round_trip() {
    let mut document = StudioDocument::blank();
    let part = document.insert_object(Recipe::Block, None).unwrap();
    let attachment0 = document
        .insert_instance(ClassId::Object, Some(part))
        .unwrap();
    let attachment1 = document
        .insert_instance(ClassId::Object, Some(part))
        .unwrap();
    let beam = document.insert_instance(ClassId::Beam, Some(part)).unwrap();
    let trail = document
        .insert_instance(ClassId::Trail, Some(part))
        .unwrap();
    let object = document.insert_instance(ClassId::Weld, None).unwrap();
    let model = document.insert_instance(ClassId::Object, None).unwrap();
    document
        .add_builtin(
            [model],
            asterune_game_core::instance::object::ComponentKind::Animator,
        )
        .unwrap();
    document.reparent(part, Some(model)).unwrap();
    assert!(document.reparent(model, Some(part)).is_err());
    assert!(document.reparent(document.root(), Some(model)).is_err());
    let group = document.insert_instance(ClassId::SoundGroup, None).unwrap();
    let sound = document.insert_instance(ClassId::Sound, None).unwrap();
    let screen = document.insert_instance(ClassId::ScreenGui, None).unwrap();
    let button0 = document
        .insert_instance(ClassId::TextButton, Some(screen))
        .unwrap();
    let button1 = document
        .insert_instance(ClassId::TextButton, Some(screen))
        .unwrap();
    let billboard = document
        .insert_instance(ClassId::BillboardGui, Some(part))
        .unwrap();

    for (owner, name, target) in [
        (model, "Animator.SkeletonRoot", part),
        (object, "Object0", part),
        (beam, "Attachment0", attachment0),
        (beam, "Attachment1", attachment1),
        (trail, "Attachment0", attachment0),
        (trail, "Attachment1", attachment1),
        (sound, "SoundGroup", group),
        (billboard, "Adornee", attachment0),
        (button0, "FocusRing", button1),
        (button0, "NextFocusRight", button1),
    ] {
        document
            .set_reflected_property(owner, name, Variant::Instance(Some(target)))
            .unwrap();
    }

    let history_before_reference_changes = document.history().len();
    document
        .set_reflected_property(object, "Object0", Variant::Instance(None))
        .unwrap();
    document
        .set_reflected_property(object, "Object0", Variant::Instance(Some(part)))
        .unwrap();
    assert_eq!(
        document.history().len(),
        history_before_reference_changes + 2,
        "discrete picker changes must remain separate undo steps"
    );
    document.undo().unwrap();
    assert!(matches!(
        document.arena().get(object).unwrap().component,
        InstanceComponent::PartLink(ref link) if link.object0.is_none()
    ));
    document.redo().unwrap();

    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    let component = |id| &restored.arena().get(id).unwrap().component;
    assert_eq!(
        object_at(&restored, model)
            .animator()
            .unwrap()
            .skeleton_root,
        Some(part)
    );
    assert!(matches!(
        component(object),
        InstanceComponent::PartLink(link) if link.object0 == Some(part)
    ));
    assert!(matches!(
        component(beam),
        InstanceComponent::Beam(value)
            if value.attachment0 == Some(attachment0)
                && value.attachment1 == Some(attachment1)
    ));
    assert!(matches!(
        component(trail),
        InstanceComponent::Trail(value)
            if value.attachment0 == Some(attachment0)
                && value.attachment1 == Some(attachment1)
    ));
    assert!(matches!(
        component(sound),
        InstanceComponent::Sound(value) if value.sound_group == Some(group)
    ));
    assert!(matches!(
        component(billboard),
        InstanceComponent::GuiLayer(value) if value.adornee == Some(attachment0)
    ));
    assert!(matches!(
        component(button0),
        InstanceComponent::GuiObject(value)
            if value.focus.ring == Some(button1)
                && value.focus.neighbour(1) == Some(button1)
    ));

    document.undo().unwrap();
    assert!(matches!(
        document.arena().get(object).unwrap().component,
        InstanceComponent::PartLink(ref link) if link.object0.is_none()
    ));
    document.redo().unwrap();

    document.delete([attachment0]).unwrap();
    assert!(matches!(
        document.arena().get(beam).unwrap().component,
        InstanceComponent::Beam(ref value)
            if value.attachment0.is_none() && value.attachment1 == Some(attachment1)
    ));
    assert!(matches!(
        document.arena().get(trail).unwrap().component,
        InstanceComponent::Trail(ref value)
            if value.attachment0.is_none() && value.attachment1 == Some(attachment1)
    ));
    document.undo().unwrap();
    assert!(document.arena().get(attachment0).is_some());
    assert!(matches!(
        document.arena().get(beam).unwrap().component,
        InstanceComponent::Beam(ref value) if value.attachment0 == Some(attachment0)
    ));
}

#[test]
fn continuous_edits_coalesce() {
    let mut document = StudioDocument::blank();
    let part = document.insert_object(Recipe::Block, None).unwrap();
    let history_before = document.history().len();
    document
        .set_reflected_property(part, "Position", Variant::Vector3([1.0, 0.0, 0.0]))
        .unwrap();
    document
        .set_reflected_property(part, "Position", Variant::Vector3([2.0, 0.0, 0.0]))
        .unwrap();
    document
        .set_reflected_property(part, "Position", Variant::Vector3([3.0, 0.0, 0.0]))
        .unwrap();
    assert_eq!(document.history().len(), history_before + 1);
    document.undo().unwrap();
    let position = object_at(&document, part).frame.position.to_array();
    assert_ne!(position, [1.0, 0.0, 0.0]);
}

#[test]
fn continuous_edits_per_instance_are_separate() {
    let mut document = StudioDocument::blank();
    let first = document.insert_object(Recipe::Block, None).unwrap();
    let second = document.insert_object(Recipe::Block, None).unwrap();
    let history_before = document.history().len();
    document
        .set_reflected_property(first, "Position", Variant::Vector3([1.0, 0.0, 0.0]))
        .unwrap();
    document
        .set_reflected_property(second, "Position", Variant::Vector3([2.0, 0.0, 0.0]))
        .unwrap();
    assert_eq!(document.history().len(), history_before + 2);
    document.undo().unwrap();
    let position = |id| object_at(&document, id).frame.position.to_array();
    assert_eq!(position(first), [1.0, 0.0, 0.0]);
    assert_ne!(position(second), [2.0, 0.0, 0.0]);
}

#[test]
fn animation_properties_round_trip() {
    let mut document = StudioDocument::blank();
    let animation = document.insert_instance(ClassId::Animation, None).unwrap();
    let sequence = document
        .insert_instance(ClassId::KeyframeSequence, None)
        .unwrap();
    let keyframe = document
        .insert_instance(ClassId::Keyframe, Some(sequence))
        .unwrap();
    let pose = document
        .insert_instance(ClassId::Pose, Some(keyframe))
        .unwrap();

    document
        .set_reflected_property(
            animation,
            "AnimationId",
            Variant::ContentId("asset://walk".into()),
        )
        .unwrap();
    document
        .set_reflected_property(sequence, "Loop", Variant::Bool(true))
        .unwrap();
    document
        .set_reflected_property(sequence, "Priority", Variant::Int(2))
        .unwrap();
    document
        .set_reflected_property(keyframe, "Time", Variant::Float(-1.0))
        .unwrap();
    document
        .set_reflected_property(
            pose,
            "Transform",
            transform([1.0, 2.0, 3.0], [10.0, 20.0, 30.0]),
        )
        .unwrap();
    document
        .set_reflected_property(pose, "Weight", Variant::Float(0.75))
        .unwrap();
    document
        .set_reflected_property(pose, "MaskWeight", Variant::Float(0.25))
        .unwrap();

    assert!(matches!(
        &document.arena().get(animation).unwrap().component,
        InstanceComponent::Animation(value) if value.animation_id == "asset://walk"
    ));

    assert!(
        document
            .set_reflected_property(sequence, "Priority", Variant::Int(999))
            .is_err()
    );
    assert!(
        document
            .set_reflected_property(animation, "Weight", Variant::Float(1.0))
            .is_err()
    );
    assert!(
        document
            .set_reflected_property(pose, "Weight", Variant::Float(f64::NAN))
            .is_err()
    );

    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    let restored_animation = match &restored.arena().get(animation).unwrap().component {
        InstanceComponent::Animation(value) => value,
        other => panic!("expected Animation, got {other:?}"),
    };
    assert_eq!(restored_animation.animation_id, "asset://walk");
    assert!(matches!(
        &restored.arena().get(sequence).unwrap().component,
        InstanceComponent::KeyframeSequence(value) if value.looped && value.priority == 2
    ));
    assert!(matches!(
        &restored.arena().get(keyframe).unwrap().component,
        InstanceComponent::Keyframe(value) if value.time == 0.0
    ));
    assert!(matches!(
        &restored.arena().get(pose).unwrap().component,
        InstanceComponent::Pose(value)
            if value.position.to_array() == [1.0, 2.0, 3.0]
                && value.weight == 0.75
                && value.mask_weight == 0.25
    ));

    document.undo().unwrap();
    assert!(matches!(
        &document.arena().get(pose).unwrap().component,
        InstanceComponent::Pose(value) if value.mask_weight != 0.25
    ));
    document.redo().unwrap();
}

#[test]
fn interaction_properties_round_trip() {
    let mut document = StudioDocument::blank();
    let part = document.insert_object(Recipe::Block, None).unwrap();
    document
        .add_builtin([part], ComponentKind::Clickable)
        .unwrap();
    let prompt = document.insert_object(Recipe::Block, None).unwrap();
    document
        .add_builtin([prompt], ComponentKind::ProximityPrompt)
        .unwrap();
    let trigger = document.insert_object(Recipe::Block, None).unwrap();
    document
        .add_builtin([trigger], ComponentKind::Trigger)
        .unwrap();

    document
        .set_reflected_property(
            part,
            "Clickable.MaxActivationDistance",
            Variant::Float(44.0),
        )
        .unwrap();
    document
        .set_reflected_property(prompt, "ProximityPrompt.Enabled", Variant::Bool(false))
        .unwrap();
    document
        .set_reflected_property(
            prompt,
            "ProximityPrompt.ActionText",
            Variant::String("Use".into()),
        )
        .unwrap();
    document
        .set_reflected_property(
            prompt,
            "ProximityPrompt.ObjectText",
            Variant::String("Control Panel".into()),
        )
        .unwrap();
    document
        .set_reflected_property(prompt, "ProximityPrompt.HoldDuration", Variant::Float(1.5))
        .unwrap();
    document
        .set_reflected_property(
            prompt,
            "ProximityPrompt.MaxActivationDistance",
            Variant::Float(12.0),
        )
        .unwrap();
    document
        .set_reflected_property(trigger, "Trigger.Enabled", Variant::Bool(false))
        .unwrap();
    assert!(
        document
            .set_reflected_property(trigger, "Trigger.Duration", Variant::Int(5))
            .is_err(),
        "a Trigger has no Duration"
    );

    assert!(
        document
            .set_reflected_property(
                part,
                "ProximityPrompt.ActionText",
                Variant::String("invalid".into())
            )
            .is_err()
    );
    assert!(
        document
            .set_reflected_property(
                prompt,
                "ProximityPrompt.HoldDuration",
                Variant::Float(f64::NAN)
            )
            .is_err()
    );
    assert!(
        document
            .set_reflected_property(part, "Trigger.Enabled", Variant::Bool(true))
            .is_err()
    );

    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    assert_eq!(
        object_at(&restored, part)
            .clickable()
            .unwrap()
            .max_activation_distance,
        44.0
    );
    assert_eq!(
        *object_at(&restored, prompt).proximity_prompt().unwrap(),
        ProximityPrompt {
            stamp: object_at(&restored, prompt)
                .proximity_prompt()
                .unwrap()
                .stamp,
            enabled: false,
            action_text: "Use".into(),
            object_text: "Control Panel".into(),
            hold_duration: 1.5,
            max_activation_distance: 12.0,
            ..Default::default()
        }
    );
    let restored_trigger = object_at(&restored, trigger).trigger().unwrap();
    assert!(!restored_trigger.enabled);

    document.undo().unwrap();
    assert!(object_at(&document, trigger).trigger().unwrap().enabled);
    document.redo().unwrap();
}

#[test]
fn camera_properties_round_trip() {
    let mut document = StudioDocument::blank();
    let camera = document.insert_instance(ClassId::Camera, None).unwrap();
    let subject = document.insert_object(Recipe::Block, None).unwrap();

    document
        .set_reflected_property(
            camera,
            "Transform",
            transform([1.0, 2.0, 3.0], [10.0, 20.0, 30.0]),
        )
        .unwrap();
    document
        .set_reflected_property(
            camera,
            "Focus",
            transform([4.0, 5.0, 6.0], [-10.0, -20.0, -30.0]),
        )
        .unwrap();
    document
        .set_reflected_property(camera, "FieldOfView", Variant::Float(200.0))
        .unwrap();
    document
        .set_reflected_property(camera, "HeadLocked", Variant::Bool(false))
        .unwrap();

    assert!(
        document
            .set_reflected_property(camera, "FieldOfView", Variant::Float(f64::NAN))
            .is_err()
    );
    assert!(
        document
            .set_reflected_property(subject, "HeadLocked", Variant::Bool(true))
            .is_err()
    );

    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    let restored_camera = match &restored.arena().get(camera).unwrap().component {
        InstanceComponent::Camera(value) => value,
        other => panic!("expected Camera, got {other:?}"),
    };
    assert_eq!(restored_camera.position.to_array(), [1.0, 2.0, 3.0]);
    assert_eq!(restored_camera.focus_position.to_array(), [4.0, 5.0, 6.0]);
    assert_eq!(restored_camera.field_of_view, 120.0);
    assert!(!restored_camera.head_locked);
    assert!(restored_camera.rotation.is_finite());
    assert!(restored_camera.focus_rotation.is_finite());

    document.undo().unwrap();
    assert!(matches!(
        &document.arena().get(camera).unwrap().component,
        InstanceComponent::Camera(value) if value.head_locked
    ));
    document.redo().unwrap();
}

#[test]
fn stats_properties_round_trip() {
    let mut document = StudioDocument::blank();
    let stats_service = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::Stats)
        .map(|node| node.id)
        .expect("blank Studio document includes Stats");
    let stats = document
        .insert_instance(ClassId::StatsItem, Some(stats_service))
        .unwrap();

    document
        .set_reflected_property(stats, "Value", Variant::Float(42.5))
        .unwrap();
    assert!(matches!(
        &document.arena().get(stats).unwrap().component,
        InstanceComponent::StatsItem(value)
            if value.value == 42.5
    ));
    document
        .set_reflected_property(stats, "StringValue", Variant::String("42.5 ms".into()))
        .unwrap();

    assert!(
        document
            .set_reflected_property(stats, "Value", Variant::Float(f64::NAN))
            .is_err()
    );

    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    assert!(matches!(
        &restored.arena().get(stats).unwrap().component,
        InstanceComponent::StatsItem(value)
            if value.value == 42.5 && value.string_value == "42.5 ms"
    ));

    document.undo().unwrap();
    assert!(matches!(
        &document.arena().get(stats).unwrap().component,
        InstanceComponent::StatsItem(value) if value.string_value != "42.5 ms"
    ));
    document.redo().unwrap();
}

#[test]
fn highlight_properties_round_trip() {
    let mut document = StudioDocument::blank();
    let part = document.insert_object(Recipe::Block, None).unwrap();
    document
        .add_builtin([part], ComponentKind::Highlight)
        .unwrap();
    for (name, value) in [
        ("Highlight.Enabled", Variant::Bool(false)),
        ("Highlight.Color", Variant::Color([1.0, 0.25, 0.0])),
        ("Highlight.Transparency", Variant::Float(2.0)),
        ("Highlight.FillColor", Variant::Color([0.1, 0.2, 0.3])),
        ("Highlight.FillTransparency", Variant::Float(-1.0)),
        ("Highlight.LineThickness", Variant::Float(0.4)),
    ] {
        document.set_reflected_property(part, name, value).unwrap();
    }
    let restored = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    let highlight = object_at(&restored, part).highlight().unwrap().clone();
    assert!(!highlight.enabled);
    assert_eq!(highlight.color, [1.0, 0.25, 0.0]);
    assert_eq!(highlight.transparency, 1.0);
    assert_eq!(highlight.fill_color, [0.1, 0.2, 0.3]);
    assert_eq!(highlight.fill_transparency, 0.0);
    assert_eq!(highlight.line_thickness, 0.4);
}

#[test]
fn cut_paste_moves_subtree_in_one_step() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let folder = document
        .edit("Insert Folder", |arena| {
            Ok(
                InstanceBuilder::new(ClassId::Folder, "Props", InstanceComponent::None)
                    .parent(world_root)
                    .build(arena),
            )
        })
        .unwrap();
    let part = document.insert_object(Recipe::Block, Some(folder)).unwrap();
    document.rename(part, "Crate").unwrap();

    document.cut([folder]).unwrap();
    assert!(document.arena().get(folder).is_none());
    assert!(document.can_paste());

    let pasted = document.paste(Some(world_root)).unwrap();
    assert_eq!(pasted.len(), 1);
    let restored = pasted[0];
    assert_eq!(document.arena().get(restored).unwrap().name, "Props");
    let children = document.arena().children(restored);
    assert_eq!(children.len(), 1);
    assert_eq!(document.arena().get(children[0]).unwrap().name, "Crate");
    assert_eq!(document.selection().collect::<Vec<_>>(), vec![restored]);

    document.undo().unwrap();
    assert!(document.arena().get(restored).is_none());
    assert!(document.can_paste());
}

#[test]
fn copy_deduplicates_descendants() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let folder = document
        .edit("Insert Folder", |arena| {
            Ok(
                InstanceBuilder::new(ClassId::Folder, "Props", InstanceComponent::None)
                    .parent(world_root)
                    .build(arena),
            )
        })
        .unwrap();
    let part = document.insert_object(Recipe::Block, Some(folder)).unwrap();

    assert_eq!(document.copy([folder, part]).unwrap(), 1);
    let pasted = document.paste(Some(world_root)).unwrap();
    assert_eq!(pasted.len(), 1);
    assert_eq!(document.arena().children(pasted[0]).len(), 1);
}

#[test]
fn group_ungroup_round_trip() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let folder = document
        .edit("Insert Folder", |arena| {
            Ok(
                InstanceBuilder::new(ClassId::Folder, "Props", InstanceComponent::None)
                    .parent(world_root)
                    .build(arena),
            )
        })
        .unwrap();
    let one = document.insert_object(Recipe::Block, Some(folder)).unwrap();
    let two = document.insert_object(Recipe::Block, Some(folder)).unwrap();

    let model = document.group([one, two]).unwrap();
    assert_eq!(document.arena().get(model).unwrap().class, ClassId::Object);
    assert_eq!(document.arena().get(model).unwrap().parent, Some(folder));
    assert_eq!(document.arena().get(one).unwrap().parent, Some(model));
    assert_eq!(document.selection().collect::<Vec<_>>(), vec![model]);

    let freed = document.ungroup([model]).unwrap();
    assert_eq!(freed.len(), 2);
    assert!(document.arena().get(model).is_none());
    assert_eq!(document.arena().get(two).unwrap().parent, Some(folder));
}

#[test]
fn grouping_centers_pivot_and_preserves_folder_contents() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let cube = document
        .insert_object(Recipe::Block, Some(world_root))
        .unwrap();
    let folder = document
        .edit("Insert Folder", |arena| {
            Ok(
                InstanceBuilder::new(ClassId::Folder, "Props", InstanceComponent::None)
                    .parent(world_root)
                    .build(arena),
            )
        })
        .unwrap();
    let inside = document.insert_object(Recipe::Block, Some(folder)).unwrap();
    document.set_physics([cube, inside], None).unwrap();
    document
        .transform(TransformProperty::Size, &[(cube, [2.0, 2.0, 2.0])])
        .unwrap();
    document
        .transform(
            TransformProperty::Position,
            &[(cube, [100.0, 0.0, 0.0]), (inside, [100.0, 0.0, 4.0])],
        )
        .unwrap();

    let model = document.group([cube, folder]).unwrap();
    let arena = document.arena();
    let pivot = arena.world_pose(model).unwrap().position;
    assert!((pivot.x - 100.0).abs() < 1e-3, "pivot at {pivot}");
    let kept = arena.world_pose(inside).unwrap().position;
    assert!(
        kept.distance(glam::Vec3::new(100.0, 0.0, 4.0)) < 1e-3,
        "the Folder's Object moved to {kept}"
    );
    let cube_at = arena.world_pose(cube).unwrap().position;
    assert!(
        cube_at.distance(glam::Vec3::new(100.0, 0.0, 0.0)) < 1e-3,
        "the cube moved to {cube_at}"
    );
}

#[test]
fn anchor_toggle_uses_first_part() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let one = document
        .insert_object(Recipe::Block, Some(world_root))
        .unwrap();
    let two = document
        .insert_object(Recipe::Block, Some(world_root))
        .unwrap();
    document
        .set_physics([two], Some(PhysicsMode::Static))
        .unwrap();

    let mode = |document: &StudioDocument, id| {
        object_at(document, id)
            .body
            .as_deref()
            .map(|body| body.mode)
    };
    assert_eq!(mode(&document, one), Some(BodyMode::Dynamic));
    assert_eq!(mode(&document, two), None);

    assert_eq!(
        document.set_physics([one, two], None).unwrap(),
        PhysicsMode::Static
    );
    assert_eq!(mode(&document, one), None);
    assert_eq!(mode(&document, two), None);

    document
        .set_physics([one, two], Some(PhysicsMode::Kinematic))
        .unwrap();
    assert_eq!(mode(&document, one), Some(BodyMode::Kinematic));
    document
        .set_physics([one], Some(PhysicsMode::Dynamic))
        .unwrap();
    assert_eq!(mode(&document, one), Some(BodyMode::Dynamic));
    assert_eq!(mode(&document, two), Some(BodyMode::Kinematic));

    document.undo().unwrap();
    document.undo().unwrap();
    document.undo().unwrap();
    assert_eq!(mode(&document, one), Some(BodyMode::Dynamic));
    assert_eq!(mode(&document, two), None);
}

#[test]
fn services_and_root_copy_rejected() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let root = document.root();
    assert!(document.copy([world_root]).is_err());
    assert!(document.copy([root]).is_err());
    assert!(document.group([world_root]).is_err());
    assert!(!document.can_paste());
    assert!(document.paste(Some(world_root)).is_err());
}

#[test]
fn lock_toggle_is_undoable() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let floor = document
        .insert_object(Recipe::Block, Some(world_root))
        .unwrap();
    assert!(!document.is_locked(floor));

    assert!(document.set_locked([floor], None).unwrap());
    assert!(document.is_locked(floor));
    document.undo().unwrap();
    assert!(!document.is_locked(floor));

    let root = document.root();
    assert!(document.set_locked([root], Some(true)).is_err());
}

#[test]
fn shaped_part_insert_is_one_step() {
    use asterune_game_core::instance::object::Shape;

    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let before = document.history().len();
    let wedge = document
        .insert_object(Recipe::Wedge, Some(world_root))
        .unwrap();
    assert_eq!(
        object_at(&document, wedge)
            .geometry
            .as_ref()
            .unwrap()
            .shape(),
        Some(Shape::Wedge)
    );
    assert_eq!(
        document.history().len(),
        before + 1,
        "inserting a wedge is one thing a person did"
    );
    document.undo().unwrap();
    assert!(document.arena().get(wedge).is_none());
}

#[test]
fn batch_edit_is_one_step() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let parts: Vec<_> = (0..3)
        .map(|_| {
            document
                .insert_object(Recipe::Block, Some(world_root))
                .unwrap()
        })
        .collect();
    let before = document.history().len();

    document.batched("Set Transparency", |document| {
        for part in &parts {
            document
                .set_reflected_property(*part, "Renderable.Transparency", Variant::Float(0.5))
                .unwrap();
        }
    });
    assert_eq!(document.history().len(), before + 1, "one step for the lot");

    let transparency = |document: &StudioDocument, id| {
        object_at(document, id)
            .renderable
            .as_ref()
            .map_or(-1.0, |look| look.transparency)
    };
    for part in &parts {
        assert_eq!(transparency(&document, *part), 0.5);
    }

    document.undo().unwrap();
    for part in &parts {
        assert_eq!(
            transparency(&document, *part),
            0.0,
            "and undo takes all of it"
        );
    }

    document.batched("Set Transparency", |document| {
        document
            .set_reflected_property(parts[0], "Renderable.Transparency", Variant::Float(0.25))
            .unwrap();
    });
    document.batched("Set Transparency", |document| {
        document
            .set_reflected_property(parts[1], "Renderable.Transparency", Variant::Float(0.75))
            .unwrap();
    });
    assert_eq!(document.history().len(), before + 2);
    document.undo().unwrap();
    assert_eq!(transparency(&document, parts[1]), 0.0);
    assert_eq!(
        transparency(&document, parts[0]),
        0.25,
        "the first batch stands"
    );
}

#[test]
fn drop_to_floor_rests_part() {
    let mut document = StudioDocument::blank();
    let floor = document
        .insert_object(Recipe::Block, None)
        .expect("a floor to land on");
    document
        .set_reflected_property(floor, "Geometry.Size", Variant::Vector3([40.0, 2.0, 40.0]))
        .expect("size the floor");
    document
        .set_reflected_property(floor, "Position", Variant::Vector3([0.0, 0.0, 0.0]))
        .expect("place the floor");
    let crate_part = document
        .insert_object(Recipe::Block, None)
        .expect("a crate");
    document
        .set_reflected_property(
            crate_part,
            "Geometry.Size",
            Variant::Vector3([2.0, 2.0, 2.0]),
        )
        .expect("size the crate");
    document
        .set_reflected_property(crate_part, "Position", Variant::Vector3([3.0, 30.0, 4.0]))
        .expect("float the crate");

    document.drop_to_floor(&[crate_part]).expect("it falls");
    let position = position_of(&document, crate_part);
    assert_eq!(
        position,
        [3.0, 2.0, 4.0],
        "the crate did not land on the floor"
    );

    document.drop_to_floor(&[crate_part]).ok();
    assert_eq!(position_of(&document, crate_part), position);
}

#[test]
fn drop_to_floor_rests_model() {
    let mut document = StudioDocument::blank();
    let low = document.insert_object(Recipe::Block, None).expect("a base");
    document
        .set_reflected_property(low, "Geometry.Size", Variant::Vector3([2.0, 2.0, 2.0]))
        .expect("size it");
    document
        .set_reflected_property(low, "Position", Variant::Vector3([0.0, 20.0, 0.0]))
        .expect("float it");
    let high = document.insert_object(Recipe::Block, None).expect("a roof");
    document
        .set_reflected_property(high, "Geometry.Size", Variant::Vector3([2.0, 2.0, 2.0]))
        .expect("size it");
    document
        .set_reflected_property(high, "Position", Variant::Vector3([0.0, 26.0, 0.0]))
        .expect("float it");
    let model = document.group([low, high]).expect("a model");

    document.drop_to_floor(&[model]).expect("the model falls");
    assert_eq!(
        position_of(&document, low),
        [0.0, 1.0, 0.0],
        "the model's lowest part should be resting on the ground"
    );
    assert_eq!(
        position_of(&document, high),
        [0.0, 7.0, 0.0],
        "the model changed shape on the way down"
    );

    document.undo().expect("it undoes");
    assert_eq!(position_of(&document, low), [0.0, 20.0, 0.0]);
}

fn position_of(document: &StudioDocument, id: InstanceId) -> [f32; 3] {
    document
        .arena()
        .world_pose(id)
        .expect("an Object")
        .position
        .to_array()
}

#[test]
fn ancestor_motion_invalidates_combine() {
    use asterune_game_core::instance::BooleanOp;

    let mut document = StudioDocument::blank();
    let group = document.insert_object(Recipe::Empty, None).unwrap();
    let wall = document.insert_object(Recipe::Block, Some(group)).unwrap();
    let cutter = document.insert_object(Recipe::Block, Some(group)).unwrap();
    document.set_physics([wall, cutter], None).unwrap();
    document.set_selection([wall, cutter]);
    let prepared = document.prepare_combine(BooleanOp::Union).unwrap();
    let combined = prepared.compute().unwrap();
    document
        .transform(TransformProperty::Position, &[(group, [9.0, 0.0, 0.0])])
        .unwrap();
    assert!(document.apply_combine(prepared, combined).is_err());
    assert!(document.arena().get(wall).is_some() && document.arena().get(cutter).is_some());
}

#[test]
fn modelled_mesh_save_and_undo() {
    use asterune_game_core::instance::BooleanOp;

    let mut document = StudioDocument::blank();
    let wall = document.insert_object(Recipe::Block, None).unwrap();
    document
        .set_reflected_property(wall, "Geometry.Size", Variant::Vector3([10.0, 10.0, 1.0]))
        .unwrap();
    let cutter = document.insert_object(Recipe::Block, None).unwrap();
    document
        .set_reflected_property(cutter, "Geometry.Size", Variant::Vector3([3.0, 4.0, 4.0]))
        .unwrap();
    document.set_selection([wall, cutter]);

    let doorway = document.combine_selection(BooleanOp::Difference).unwrap();
    let cut = crate::document::geometry::geometry_of(document.arena(), doorway)
        .expect("the result is a part with a mesh")
        .clone();
    assert!(cut.mesh().face_count() > 6, "the wall was cut");
    assert_eq!(cut.operands.len(), 2, "and remembers what did it");

    let astx = document.to_astx().unwrap();
    let restored = StudioDocument::from_astx(&astx).unwrap();
    let read = restored
        .arena()
        .descendants(restored.root())
        .into_iter()
        .find_map(|id| crate::document::geometry::geometry_of(restored.arena(), id))
        .expect("the part came back with its mesh");
    assert_eq!(read.mesh().face_count(), cut.mesh().face_count());
    assert!((read.mesh().volume() - cut.mesh().volume()).abs() < 1.0e-2);
    assert!(
        (read.extent() - cut.extent()).length() < 1.0e-3,
        "and its own box"
    );
    assert_eq!(read.operands.len(), 2, "and can still be separated");
    assert_eq!(
        read.triangle_count(),
        cut.triangle_count(),
        "rebuilt on load"
    );

    document
        .edit_mesh(doorway, "Extrude", |mesh| {
            let top = mesh.faces_facing(glam::Vec3::Y, 1.0);
            mesh.extrude_faces(&top, 2.0);
        })
        .unwrap();
    let extruded = crate::document::geometry::geometry_of(document.arena(), doorway)
        .expect("still a mesh")
        .clone();
    assert!(extruded.extent().y > cut.extent().y + 1.9, "the wall grew");
    assert!(
        !extruded.can_separate(),
        "and editing gave up the right to separate"
    );

    let only_mesh = |document: &StudioDocument| {
        document
            .arena()
            .descendants(document.root())
            .into_iter()
            .find_map(|id| crate::document::geometry::geometry_of(document.arena(), id))
            .expect("exactly one part in this document has a mesh")
            .clone()
    };
    document.undo().unwrap();
    let undone = only_mesh(&document);
    assert!(
        (undone.extent() - cut.extent()).length() < 1.0e-3,
        "the mesh came back"
    );
    assert!(undone.can_separate(), "along with what it was made of");

    document.redo().unwrap();
    assert!(only_mesh(&document).extent().y > cut.extent().y + 1.9);
}

#[test]
fn separate_restores_operands_and_removes_union() {
    use asterune_game_core::instance::BooleanOp;

    let mut document = StudioDocument::blank();
    let first = document.insert_object(Recipe::Block, None).unwrap();
    let second = document.insert_object(Recipe::Block, None).unwrap();
    document
        .set_reflected_property(second, "Geometry.Size", Variant::Vector3([6.0, 3.0, 2.0]))
        .unwrap();
    document
        .set_reflected_property(second, "Position", Variant::Vector3([2.0, 0.0, 0.0]))
        .unwrap();
    document.set_selection([first, second]);

    let joined = document.combine_selection(BooleanOp::Union).unwrap();
    let restored = document.separate(joined).unwrap();
    assert_eq!(restored.len(), 2);
    assert!(document.arena().get(joined).is_none(), "the union is gone");

    let parts: Vec<_> = restored
        .iter()
        .filter_map(|id| crate::document::geometry::object_of(document.arena(), *id))
        .collect();
    assert_eq!(parts.len(), 2);
    let moved = parts
        .iter()
        .find(|part| part.frame.position.x == 2.0)
        .expect("the operand is back where it was");
    assert_eq!(moved.size().to_array(), [6.0, 3.0, 2.0]);
}

#[test]
fn compact_transform_history_renumbering() {
    let mut doc = StudioDocument::blank();
    let first = doc.insert_object(Recipe::Block, None).unwrap();
    let removed = doc.insert_object(Recipe::Block, None).unwrap();
    let last = doc.insert_object(Recipe::Block, None).unwrap();
    doc.rename(first, "First").unwrap();
    doc.rename(last, "Last").unwrap();
    doc.delete([removed]).unwrap();
    let origin = geometry::object_of(doc.arena(), last)
        .unwrap()
        .frame
        .position
        .to_array();
    doc.transform(TransformProperty::Position, &[(last, [10.0, 20.0, 30.0])])
        .unwrap();
    doc.transform(TransformProperty::Position, &[(last, [20.0, 30.0, 40.0])])
        .unwrap();
    doc.rename(first, "Renamed").unwrap();
    doc.undo().unwrap();
    doc.undo().unwrap();
    let last = doc
        .arena()
        .iter()
        .find(|node| node.name == "Last")
        .unwrap()
        .id;
    assert_eq!(
        geometry::object_of(doc.arena(), last)
            .unwrap()
            .frame
            .position
            .to_array(),
        origin
    );
    doc.redo().unwrap();
    assert_eq!(
        geometry::object_of(doc.arena(), last)
            .unwrap()
            .frame
            .position
            .to_array(),
        [20.0, 30.0, 40.0]
    );
    doc.undo().unwrap();
    doc.transform(TransformProperty::Size, &[(last, [2.0, 3.0, 4.0])])
        .unwrap();
    assert!(!doc.can_redo());
}

#[test]
fn compact_transforms_validate_atomically() {
    let mut doc = StudioDocument::blank();
    let id = doc.insert_object(Recipe::Block, None).unwrap();
    let position = geometry::object_of(doc.arena(), id)
        .unwrap()
        .frame
        .position
        .to_array();
    let count = doc.history().len();
    doc.mark_saved();
    doc.transform(TransformProperty::Position, &[(id, position)])
        .unwrap();
    assert_eq!(doc.history().len(), count);
    assert!(!doc.is_dirty());
    assert!(
        doc.transform(TransformProperty::Size, &[(id, [2.0; 3]), (id, [-1.0; 3])])
            .is_err()
    );
    assert!(!doc.is_dirty());
    doc.transform(TransformProperty::Position, &[(id, [99.0; 3])])
        .unwrap();
    doc.transform(TransformProperty::Position, &[(id, position)])
        .unwrap();
    assert_eq!(doc.history().len(), count);
    assert!(!doc.is_dirty());
    doc.transform(TransformProperty::Position, &[(id, [99.0; 3])])
        .unwrap();
    doc.mark_saved();
    doc.transform(TransformProperty::Position, &[(id, [100.0; 3])])
        .unwrap();
    assert!(doc.is_dirty());
}

#[test]
fn resize_gesture_coalesces() {
    let mut doc = StudioDocument::blank();
    let id = doc.insert_object(Recipe::Block, None).unwrap();
    let original = TransformPose::read(geometry::object_of(doc.arena(), id).unwrap());
    let count = doc.history().len();
    doc.begin_transform("Scale");
    for frame in 1..20 {
        doc.transform(TransformProperty::Size, &[(id, [frame as f32 + 1.0; 3])])
            .unwrap();
        doc.transform(TransformProperty::Position, &[(id, [frame as f32; 3])])
            .unwrap();
    }
    doc.end_transform();
    assert_eq!(doc.history().len(), count + 1);
    doc.undo().unwrap();
    assert_eq!(
        TransformPose::read(geometry::object_of(doc.arena(), id).unwrap()),
        original
    );
    doc.redo().unwrap();
    assert_eq!(
        geometry::object_of(doc.arena(), id).unwrap().size(),
        glam::Vec3::splat(20.0)
    );
    doc.begin_transform("Scale");
    doc.transform(TransformProperty::Size, &[(id, [30.0; 3])])
        .unwrap();
    doc.end_transform();
    assert_eq!(doc.history().len(), count + 2);
}

#[test]
fn drag_rejects_engine_invalid_parents() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let folder = document
        .insert_instance(ClassId::Folder, Some(world_root))
        .unwrap();
    let wall = document
        .insert_instance(ClassId::Object, Some(world_root))
        .unwrap();

    let ladder = document.insert_object(Recipe::Ladder, None).unwrap();
    document
        .reparent(ladder, Some(folder))
        .expect("an Object may be filed in a Folder");
    let screen = document.insert_instance(ClassId::ScreenGui, None).unwrap();
    document
        .reparent(screen, Some(world_root))
        .expect("a ScreenGui in the world does not draw, which is not the same as illegal");

    let decal = document
        .insert_instance(ClassId::Decal, Some(wall))
        .unwrap();
    assert!(
        document.reparent(decal, Some(folder)).is_err(),
        "a Decal has no face to sit on in a Folder"
    );

    let sound = document.insert_instance(ClassId::Sound, None).unwrap();
    assert_eq!(
        document
            .insert_instance(ClassId::TextLabel, Some(sound))
            .expect_err("the palette does not offer a TextLabel inside a Sound")
            .to_string(),
        "Cannot insert TextLabel: Sound accepts only SoundEffect"
    );
}

#[test]
fn consecutive_edits_share_snapshot() {
    let mut doc = StudioDocument::blank();
    let id = doc.insert_object(Recipe::Block, None).unwrap();
    let origin = geometry::object_of(doc.arena(), id)
        .unwrap()
        .frame
        .position
        .to_array();
    let whole = doc.to_astx().unwrap().len();
    let one = doc.history_bytes();
    for name in ["A", "B", "C", "D"] {
        doc.rename(id, name).unwrap();
    }
    let steps = doc.history().len();
    let bytes = doc.history_bytes();
    assert!(
        bytes - one < 4 * 4096 && (bytes - one) * 8 < whole,
        "{bytes} bytes for {steps} steps on a {whole}-byte document: a rename holds one instance"
    );
    doc.transform(TransformProperty::Position, &[(id, [1.0, 2.0, 3.0])])
        .unwrap();
    doc.rename(id, "E").unwrap();
    doc.undo().unwrap();
    doc.undo().unwrap();
    assert_eq!(doc.arena().get(id).unwrap().name, "D");
    assert_eq!(
        geometry::object_of(doc.arena(), id)
            .unwrap()
            .frame
            .position
            .to_array(),
        origin
    );
}

#[test]
fn coalesced_edits_recheck_history_memory_budget() {
    let mut doc = StudioDocument::blank();
    let id = doc.insert_object(Recipe::Block, None).unwrap();
    let origin = geometry::object_of(doc.arena(), id)
        .unwrap()
        .frame
        .position
        .to_array();
    doc.set_reflected_property(id, "Position", Variant::Vector3([1.0, 2.0, 3.0]))
        .unwrap();
    let HistoryState::Document(snapshot) = &mut doc.history[0].before else {
        panic!("document snapshot");
    };
    snapshot.unshared_bytes = MAX_HISTORY_BYTES + 1;
    assert!(doc.history_bytes() > MAX_HISTORY_BYTES);
    doc.set_reflected_property(id, "Position", Variant::Vector3([4.0, 5.0, 6.0]))
        .unwrap();
    assert_eq!(
        doc.history.len(),
        1,
        "coalescing also trims older large steps"
    );
    assert!(doc.history_bytes() <= MAX_HISTORY_BYTES);
    assert!(doc.undo().unwrap());
    assert_eq!(
        geometry::object_of(doc.arena(), id)
            .unwrap()
            .frame
            .position
            .to_array(),
        origin
    );
    assert!(!doc.undo().unwrap());
    assert!(doc.redo().unwrap());
    assert_eq!(
        geometry::object_of(doc.arena(), id)
            .unwrap()
            .frame
            .position
            .to_array(),
        [4.0, 5.0, 6.0]
    );
}

#[test]
fn compact_transform_history_obeys_memory_budget() {
    let mut doc = StudioDocument::blank();
    let id = doc.insert_object(Recipe::Block, None).unwrap();
    doc.transform(TransformProperty::Position, &[(id, [1.0, 2.0, 3.0])])
        .unwrap();
    let before_resize = doc.history_bytes();
    doc.mark_saved();
    doc.transform(TransformProperty::Size, &[(id, [8.0, 9.0, 10.0])])
        .unwrap();
    let resized_bytes = doc.history_bytes() - before_resize;
    assert!(resized_bytes > 0, "resize uses part of the history budget");
    doc.forget_oldest_past_limits(MAX_HISTORY_ENTRIES, resized_bytes);
    assert_eq!(
        doc.history.len(),
        1,
        "old poses are evicted by their byte cost"
    );
    assert_eq!(doc.history_bytes(), resized_bytes);
    assert!(doc.is_dirty());
    assert!(doc.undo().unwrap());
    assert!(
        !doc.is_dirty(),
        "the retained saved state remains reachable"
    );
    assert_eq!(
        geometry::object_of(doc.arena(), id)
            .unwrap()
            .frame
            .position
            .to_array(),
        [1.0, 2.0, 3.0]
    );
    assert!(!doc.undo().unwrap(), "the older position step was evicted");
    assert!(doc.redo().unwrap());
    assert_eq!(
        geometry::object_of(doc.arena(), id)
            .unwrap()
            .size()
            .to_array(),
        [8.0, 9.0, 10.0]
    );
}

#[test]
fn steps_recorded_changes_with_history_full() {
    let mut doc = StudioDocument::blank();
    let id = doc.insert_object(Recipe::Block, None).unwrap();
    for index in 0..MAX_HISTORY_ENTRIES {
        doc.rename(id, format!("N{index}")).unwrap();
    }
    let (length, cursor, steps) = (
        doc.history().len(),
        doc.history_cursor(),
        doc.steps_recorded(),
    );
    doc.rename(id, "Last").unwrap();
    assert_eq!(
        (doc.history().len(), doc.history_cursor()),
        (length, cursor)
    );
    assert_ne!(doc.steps_recorded(), steps);
}

#[test]
fn history_drops_oldest_past_budget() {
    let mut doc = StudioDocument::blank();
    let id = doc.insert_object(Recipe::Block, None).unwrap();
    doc.mark_saved();
    for index in 0..MAX_HISTORY_ENTRIES + 10 {
        doc.rename(id, format!("N{index}")).unwrap();
    }
    assert_eq!(doc.history().len(), MAX_HISTORY_ENTRIES);
    assert!(doc.can_undo());
    assert!(!doc.can_redo());
    assert!(doc.is_dirty());
    for _ in 0..MAX_HISTORY_ENTRIES {
        assert!(doc.undo().unwrap());
    }
    assert!(!doc.can_undo());
    assert_eq!(doc.arena().get(id).unwrap().name, "N9");
    assert!(
        doc.is_dirty(),
        "the saved state is one the history no longer reaches"
    );

    let mut doc = StudioDocument::blank();
    let id = doc.insert_object(Recipe::Block, None).unwrap();
    for index in 0..MAX_HISTORY_ENTRIES - 2 {
        doc.rename(id, format!("N{index}")).unwrap();
    }
    doc.mark_saved();
    for index in 0..8 {
        doc.rename(id, format!("M{index}")).unwrap();
    }
    assert_eq!(doc.history().len(), MAX_HISTORY_ENTRIES);
    assert!(doc.is_dirty());
    for _ in 0..8 {
        doc.undo().unwrap();
    }
    assert!(
        !doc.is_dirty(),
        "undone back to the saved point, which moved with the history"
    );
    assert_eq!(
        doc.arena().get(id).unwrap().name,
        format!("N{}", MAX_HISTORY_ENTRIES - 3)
    );
}

#[test]
fn failed_restore_rolls_back() {
    let mut doc = StudioDocument::blank();
    let first = doc.insert_object(Recipe::Block, None).unwrap();
    let second = doc.insert_object(Recipe::Block, None).unwrap();
    doc.transform(
        TransformProperty::Position,
        &[(first, [1.0, 0.0, 0.0]), (second, [2.0, 0.0, 0.0])],
    )
    .unwrap();
    let record = doc.history.last().unwrap().before.clone();
    doc.delete([second]).unwrap();
    let before = doc.to_astx().unwrap();
    let revision = doc.revision();
    let error = doc.restore(&record).expect_err("a target is missing");
    assert!(error.to_string().contains("missing"), "{error}");
    assert_eq!(
        doc.revision(),
        revision,
        "nothing changed, so the revision says so"
    );
    assert_eq!(
        doc.to_astx().unwrap(),
        before,
        "and the first part was not moved on its own"
    );
    assert_eq!(
        geometry::object_of(doc.arena(), first)
            .unwrap()
            .frame
            .position
            .to_array(),
        [1.0, 0.0, 0.0]
    );

    let root = doc.root();
    let error = doc
        .restore(&HistoryState::Document(Snapshot {
            arena: Arc::new(asterune_game_core::instance::InstanceArena::new()),
            unshared_bytes: 0,
        }))
        .expect_err("no DataModel");
    assert!(!error.to_string().is_empty());
    assert_eq!(doc.revision(), revision);
    assert_eq!(doc.root(), root);
    assert_eq!(doc.to_astx().unwrap(), before);
}

#[test]
fn baked_lighting_is_one_undo_step() {
    use asterune_game_core::instance::object::{ComponentKind, Recipe};
    let mut document = StudioDocument::blank();
    let room = document
        .insert_object(Recipe::LightProbeVolume, None)
        .unwrap();
    document
        .add_components(&[room], "ReflectionProbe")
        .expect("one Object holds both");
    let baked = |document: &StudioDocument| {
        let object = document.arena().object(room).unwrap();
        (
            object.light_probe_volume().unwrap().baked_lighting.clone(),
            object.reflection_probe().unwrap().baked_lighting.clone(),
        )
    };
    let none = (String::new(), String::new());
    assert_eq!(baked(&document), none);

    let volume = (room, ComponentKind::LightProbeVolume);
    let probe = (room, ComponentKind::ReflectionProbe);
    let grid = "asset://BakedLighting/Place/0123456789abcdef.astbake".to_owned();
    let cube = "asset://BakedLighting/Place/fedcba9876543210.astbake".to_owned();
    assert_eq!(
        document
            .set_baked_lighting(vec![(volume, grid.clone()), (probe, cube.clone())])
            .unwrap(),
        2
    );
    assert_eq!(baked(&document), (grid.clone(), cube.clone()));
    assert_eq!(document.undo_label(), Some("Bake Lighting"));
    let reopened = StudioDocument::from_astx(&document.to_astx().unwrap()).unwrap();
    let saved = reopened
        .arena()
        .iter()
        .find_map(|node| reopened.arena().object(node.id)?.light_probe_volume())
        .unwrap();
    assert_eq!(saved.baked_lighting, grid, "saved with the place");

    document.undo().unwrap();
    assert_eq!(baked(&document), none);
    document.redo().unwrap();
    document
        .set_baked_lighting(vec![(volume, String::new())])
        .unwrap();
    assert_eq!(document.undo_label(), Some("Clear Baked Lighting"));
    assert_eq!(baked(&document), (String::new(), cube), "the other stays");
    assert!(
        document
            .set_baked_lighting(vec![((9_999_999, ComponentKind::ReflectionProbe), grid)])
            .is_err(),
        "a bake for what is gone is refused"
    );
}

#[test]
fn instances_keep_ids_through_rebuilds_and_history() {
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let made = |name: &'static str| {
        move |arena: &mut InstanceArena| {
            Ok(
                InstanceBuilder::new(ClassId::Folder, name, InstanceComponent::None)
                    .parent(world_root)
                    .build(arena),
            )
        }
    };
    let first = document.edit("First", made("First")).unwrap();
    let second = document.edit("Second", made("Second")).unwrap();
    for index in 0..5 {
        document
            .edit(format!("Filler {index}"), made("Filler"))
            .unwrap();
    }

    let third = document
        .transaction("Staged", |staged| {
            staged.edit("inner", |arena| {
                arena.set_name(first, "Renamed".into()).unwrap();
                arena.set_parent(second, Some(first)).unwrap();
                Ok(())
            })?;
            staged.edit("inner", made("Third"))
        })
        .unwrap();
    assert!(
        third > second,
        "a staged edit makes ids past every id issued"
    );
    assert_eq!(document.arena().get(first).unwrap().name, "Renamed");
    assert_eq!(document.arena().get(second).unwrap().parent, Some(first));
    assert_eq!(document.arena().get(third).unwrap().name, "Third");

    document.undo().unwrap();
    assert_eq!(document.arena().get(first).unwrap().name, "First");
    assert_eq!(
        document.arena().get(second).unwrap().parent,
        Some(world_root)
    );
    assert!(document.arena().get(third).is_none());
    document.redo().unwrap();
    assert_eq!(document.arena().get(third).unwrap().name, "Third");

    document.delete([second]).unwrap();
    assert!(document.arena().get(second).is_none());
    document.undo().unwrap();
    assert_eq!(document.arena().get(second).unwrap().name, "Second");
    document.undo().unwrap();
    let fourth = document.edit("Fourth", made("Fourth")).unwrap();
    assert!(
        fourth > third,
        "an id given out before an undo is never given out again"
    );
    assert!(document.arena().get(third).is_none());
}

#[test]
fn undo_reports_inverse_changes() {
    use super::changes::ChangeKind;
    let mut document = StudioDocument::blank();
    document.follow_changes();
    let part = document.insert_object(Recipe::Block, None).unwrap();
    let start = document.revision();
    let last = |document: &StudioDocument| {
        let records = document
            .changes_since(document.revision() - 1)
            .expect("known");
        assert_eq!(records.len(), 1);
        let record = records[0];
        (record.kind, record.set.clone())
    };

    document
        .set_reflected_property(part, "Geometry.Size", Variant::Vector3([4.0, 1.0, 2.0]))
        .unwrap();
    let (kind, set) = last(&document);
    assert_eq!(kind, ChangeKind::Edit);
    let (ghost, what) = &set.changed[&part];
    assert_eq!(ghost.class, "Object");
    assert!(what.contains("Geometry.Size"), "{what:?}");
    assert!(
        !what.contains("Transform") && !what.contains("LocalTransform"),
        "{what:?}"
    );

    document.rename(part, "Wall").unwrap();
    assert!(last(&document).1.changed[&part].1.contains("Name"));

    document
        .add_attribute(part, "Health", Variant::Float(5.0))
        .unwrap();
    assert!(last(&document).1.changed[&part].1.contains("@Health"));

    document
        .transaction("Staged", |staged| {
            staged.set_reflected_property(part, "Renderable.Transparency", Variant::Float(0.5))
        })
        .unwrap();
    let (_, set) = last(&document);
    assert!(
        set.changed[&part].1.contains("Renderable.Transparency"),
        "{set:?}"
    );
    assert_eq!(set.changed.len(), 1, "only the part changed: {set:?}");

    document.delete([part]).unwrap();
    let (_, set) = last(&document);
    assert_eq!(set.removed[&part].name, "Wall");
    document.undo().unwrap();
    let (kind, set) = last(&document);
    assert_eq!(kind, ChangeKind::Undo);
    assert!(set.added.contains_key(&part), "{set:?}");
    document.redo().unwrap();
    let (kind, set) = last(&document);
    assert_eq!(kind, ChangeKind::Redo);
    assert!(set.removed.contains_key(&part));

    let all = document.changes_since(start).expect("the log reaches back");
    assert_eq!(all.len() as u64, document.revision() - start);
    assert!(document.changes_since(0).is_none() || start <= 256);
}

#[test]
fn edit_sessions_preview_then_commit_or_cancel_as_one_step() {
    let mut document = StudioDocument::blank();
    let part = document.insert_object(Recipe::Block, None).unwrap();
    let steps = document.history().len();
    let size = |document: &StudioDocument| object_at(document, part).size().x;
    let start = size(&document);

    document.preview_begin("Grow", "test.plugin").unwrap();
    document
        .preview_apply(false, |document| {
            document.set_reflected_property(
                part,
                "Geometry.Size",
                Variant::Vector3([5.0, 1.0, 1.0]),
            )
        })
        .unwrap();
    assert_eq!(size(&document), 5.0);
    assert_eq!(document.history().len(), steps);
    assert!(document.is_dirty());
    let made = document
        .preview_apply(true, |document| document.insert_object(Recipe::Block, None))
        .unwrap();
    assert_eq!(size(&document), start, "replace starts from the base");
    assert!(document.arena().get(made).is_some());
    document
        .preview_apply(false, |document| {
            document.set_reflected_property(
                part,
                "Geometry.Size",
                Variant::Vector3([7.0, 1.0, 1.0]),
            )
        })
        .unwrap();
    assert!(document.preview_commit().unwrap());
    assert_eq!(document.history().len(), steps + 1);
    assert_eq!(document.undo_label(), Some("Grow"));
    assert_eq!(document.preview_end().unwrap().reason, "committed");
    document.undo().unwrap();
    assert_eq!(size(&document), start);
    assert!(document.arena().get(made).is_none());
    document.redo().unwrap();
    assert_eq!(size(&document), 7.0);

    document.preview_begin("Shrink", "test.plugin").unwrap();
    document
        .preview_apply(false, |document| {
            document.set_reflected_property(
                part,
                "Geometry.Size",
                Variant::Vector3([1.0, 1.0, 1.0]),
            )
        })
        .unwrap();
    assert!(document.preview_cancel().unwrap());
    assert_eq!(size(&document), 7.0);
    assert_eq!(document.undo_label(), Some("Grow"));

    document.preview_begin("Shrink", "test.plugin").unwrap();
    document
        .preview_apply(false, |document| {
            document.set_reflected_property(
                part,
                "Geometry.Size",
                Variant::Vector3([2.0, 1.0, 1.0]),
            )
        })
        .unwrap();
    document.undo().unwrap();
    assert_eq!(size(&document), 7.0);
    assert!(document.preview().is_none());
    assert_eq!(document.preview_end().unwrap().reason, "cancelled by undo");

    document.preview_begin("Shrink", "test.plugin").unwrap();
    document
        .preview_apply(false, |document| {
            document.set_reflected_property(
                part,
                "Geometry.Size",
                Variant::Vector3([3.0, 1.0, 1.0]),
            )
        })
        .unwrap();
    assert!(document.preview_begin("Other", "test.other").is_err());
    document.rename(part, "Kept").unwrap();
    assert_eq!(size(&document), 3.0);
    assert_eq!(document.history().len(), steps + 3);
    document.undo().unwrap();
    assert_eq!(document.undo_label(), Some("Shrink"));
    assert_eq!(
        document.preview_end().unwrap().reason,
        "another edit came first"
    );
}

#[test]
fn object_inserted_on_surface_is_one_step() {
    let mut doc = StudioDocument::blank();
    let steps = doc.history().len();
    let id = doc
        .insert_object_at(
            Recipe::Block,
            None,
            Some(&|size: glam::Vec3| glam::Vec3::new(3.0, size.y / 2.0, -2.0)),
        )
        .unwrap();
    assert_eq!(
        doc.history().len(),
        steps + 1,
        "placed in the insert itself"
    );
    let part = geometry::object_of(doc.arena(), id).unwrap();
    assert_eq!(
        part.frame.position,
        glam::Vec3::new(3.0, part.size().y / 2.0, -2.0)
    );
    doc.undo().unwrap();
    assert!(doc.arena().get(id).is_none());
    assert!(
        doc.insert_object_at(Recipe::Block, None, Some(&|_| glam::Vec3::splat(f32::NAN)),)
            .is_err(),
        "a place that is not a place is refused"
    );
    assert_eq!(doc.history().len(), steps + 1);
}

fn transform(position: [f32; 3], degrees: [f32; 3]) -> Variant {
    let [x, y, z] = degrees.map(f32::to_radians);
    Variant::Transform(TransformValue {
        position,
        rotation: glam::Quat::from_euler(glam::EulerRot::XYZ, x, y, z).to_array(),
    })
}

#[test]
fn save_mark_belongs_to_one_document() {
    let original = StudioDocument::blank();
    let mark = original.save_mark();
    let mut replacement = StudioDocument::blank();
    replacement.mark_unsaved();
    replacement.mark_saved_at(mark);
    assert!(replacement.is_dirty());
}

#[test]
fn rust_component_list_tracks_build() {
    use asterune_game_core::instance::ecs::{ComponentDef, FieldDef};
    let mut document = StudioDocument::blank();
    let world_root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id;
    let part = document
        .edit("Insert Crate", |arena| {
            Ok(
                InstanceBuilder::new(ClassId::Folder, "Crate", InstanceComponent::None)
                    .parent(world_root)
                    .build(arena),
            )
        })
        .unwrap();
    let health = ComponentDef::new("Vitality").field(FieldDef::number("Current", 100.0));
    let problems = document.define_native_components(vec![health.clone()]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(document.native_components(), ["Vitality"]);
    assert_eq!(
        document.add_components(&[part], "Vitality").unwrap().things,
        1
    );
    let key = document.arena().component_key("Vitality").unwrap();
    assert!(document.arena().has_component(part, key));

    document.define_native_components(vec![health]);
    assert!(document.arena().has_component(part, key));

    document.define_native_components(Vec::new());
    assert!(document.native_components().is_empty());
    assert!(document.arena().components().definition(key).is_none());
}

#[test]
fn group_move_preserves_independent_body_motion() {
    let mut document = StudioDocument::blank();
    let body = document.insert_object(Recipe::Block, None).unwrap();
    let wall = document.insert_object(Recipe::Block, None).unwrap();
    document
        .remove_builtin([wall], ComponentKind::RigidBody)
        .unwrap();
    let rider = document.insert_object(Recipe::Block, None).unwrap();
    let place = |document: &mut StudioDocument, id, at: [f32; 3]| {
        document
            .transform(TransformProperty::Position, &[(id, at)])
            .unwrap();
    };
    place(&mut document, body, [0.0, 1.0, 0.0]);
    place(&mut document, wall, [6.0, 1.0, 0.0]);
    place(&mut document, rider, [6.0, 3.0, 0.0]);
    document.reparent(rider, Some(wall)).unwrap();
    let group = document.group([body, wall]).unwrap();
    let world = |document: &StudioDocument, id| document.arena().world_pose(id).unwrap().position;
    assert!(document.arena().object(body).unwrap().world_authoritative());
    assert!(
        document
            .arena()
            .object(rider)
            .unwrap()
            .world_authoritative()
    );
    let before: Vec<_> = [group, body, wall, rider]
        .map(|id| world(&document, id))
        .into();

    let to = world(&document, group) + glam::Vec3::new(10.0, 0.0, -4.0);
    document
        .transform(TransformProperty::Position, &[(group, to.into())])
        .unwrap();
    for (index, id) in [group, body, wall, rider].into_iter().enumerate() {
        let moved = world(&document, id) - before[index];
        assert!(
            (moved - glam::Vec3::new(10.0, 0.0, -4.0)).length() < 1e-4,
            "{index} moved by {moved}, once"
        );
    }
    assert!(document.undo().unwrap());
    for (index, id) in [group, body, wall, rider].into_iter().enumerate() {
        assert!(
            (world(&document, id) - before[index]).length() < 1e-4,
            "one undo step puts {index} back"
        );
    }

    document
        .transform(TransformProperty::Position, &[(rider, [6.0, 8.0, 0.0])])
        .unwrap();
    assert!((world(&document, rider) - glam::Vec3::new(6.0, 8.0, 0.0)).length() < 1e-4);
    for (index, id) in [group, body, wall].into_iter().enumerate() {
        assert!(
            (world(&document, id) - before[index]).length() < 1e-4,
            "{index} stays"
        );
    }
}

#[test]
fn curve_simplification_keeps_endpoints_within_64_points() {
    let mut document = StudioDocument::blank();
    let points: Vec<glam::Vec3> = (0..128)
        .map(|i| glam::Vec3::new(i as f32, 0.0, 0.0))
        .collect();
    let id = document.curve_through("Path", &points).unwrap();
    let shape = document
        .arena()
        .object(id)
        .unwrap()
        .curve()
        .unwrap()
        .shape();
    assert_eq!(shape.points.len(), 64);
    assert_eq!(shape.points.first().unwrap().position, points[0]);
    assert_eq!(shape.points.last().unwrap().position, points[127]);
}

#[test]
fn curve_edits_undo_and_drags_coalesce() {
    let mut doc = StudioDocument::blank();
    let id = doc.insert_object(Recipe::Curve, None).unwrap();
    let original = doc.curve(id).unwrap();
    assert_eq!(original.points.len(), 3);
    let count = doc.history().len();
    doc.edit_curve(id, "Add curve point", |curve| Ok(curve.extend()))
        .unwrap();
    assert_eq!(doc.curve(id).unwrap().points.len(), 4);
    doc.begin_transform("Move curve point");
    for step in 1..10 {
        doc.edit_curve(id, "unused", |curve| {
            curve.points[0].position = glam::Vec3::splat(step as f32);
            Ok(())
        })
        .unwrap();
    }
    doc.end_transform();
    assert_eq!(doc.history().len(), count + 2);
    assert_eq!(
        doc.curve(id).unwrap().points[0].position,
        glam::Vec3::splat(9.0)
    );
    doc.undo().unwrap();
    assert_eq!(
        doc.curve(id).unwrap().points[0].position,
        original.points[0].position
    );
    assert_eq!(doc.curve(id).unwrap().points.len(), 4);
    doc.undo().unwrap();
    assert_eq!(doc.curve(id).unwrap(), original);
    let block = doc.insert_object(Recipe::Block, None).unwrap();
    assert!(doc.edit_curve(block, "x", |_| Ok(())).is_err());
}

#[test]
fn curve_meshes_follow_curve_edits_in_one_step() {
    use asterune_game_core::instance::object::{BuiltinComponent, CurveMesh};
    let mut doc = StudioDocument::blank();
    let line = doc.insert_object(Recipe::Curve, None).unwrap();
    let road = doc.insert_object(Recipe::Block, Some(line)).unwrap();
    doc.edit_curve(line, "Straighten", |curve| {
        curve.points = vec![
            asterune_geometry::CurvePoint::at(glam::Vec3::ZERO),
            asterune_geometry::CurvePoint::at(glam::Vec3::new(8.0, 0.0, 0.0)),
        ];
        Ok(())
    })
    .unwrap();
    doc.edit("Make road", |arena| {
        arena
            .add_builtin(road, BuiltinComponent::CurveMesh(CurveMesh::default()))
            .map_err(|error| anyhow::anyhow!("{error:?}"))?;
        Ok(())
    })
    .unwrap();
    let width = |doc: &StudioDocument| doc.arena().object(road).unwrap().size().x;
    let before = width(&doc);
    assert!(
        (before - 8.0).abs() < 1e-3,
        "the road spans the 8 m curve: {before}"
    );
    let count = doc.history().len();
    doc.edit_curve(line, "Move curve point", |curve| {
        curve.points[1].position.x = 18.0;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        doc.history().len(),
        count + 1,
        "the curve and its road are one step"
    );
    assert!(
        (width(&doc) - 18.0).abs() < 0.2,
        "the road grew with it: {}",
        width(&doc)
    );
    doc.undo().unwrap();
    assert!(
        (width(&doc) - before).abs() < 1e-4,
        "and undo takes both back"
    );
}

#[test]
fn swept_curve_mesh_is_static() {
    let mut doc = StudioDocument::blank();
    let line = doc.insert_object(Recipe::Curve, None).unwrap();
    let road = doc.sweep_curve(line, "Road").unwrap();
    let object = doc.arena().object(road).unwrap();
    assert!(object.body.is_none(), "a road does not fall when played");
    assert!(object.collider.is_some(), "but it is walked on");
}

#[test]
fn terrain_tracks_curve_edits() {
    use asterune_game_core::instance::terrain::TerrainMaterial;
    use asterune_game_core::instance::terrain::sculpt::{Brush, BrushShape, SculptOp};
    use asterune_game_core::terrain::query;
    use asterune_game_core::terrain::sculpt::sculpt;
    let mut doc = StudioDocument::blank();
    let cube = |center: glam::Vec3, radius: f32, material| Brush {
        shape: BrushShape::Cube,
        center,
        radius,
        strength: 1.0,
        falloff: 0.0,
        material,
        ..Brush::default()
    };
    doc.terrain_edit("Hill", |grid| {
        sculpt(
            grid,
            SculptOp::Add,
            &cube(
                glam::Vec3::new(0.0, -4.0, 0.0),
                16.0,
                TerrainMaterial::GRASS,
            ),
        );
        Ok(())
    })
    .unwrap();
    let line = doc.insert_object(Recipe::Curve, None).unwrap();
    let lay = |doc: &mut StudioDocument, z: f32| {
        doc.edit_curve(line, "Lay", |curve| {
            curve.points = vec![
                asterune_geometry::CurvePoint::at(glam::Vec3::new(-6.0, 4.0, z)),
                asterune_geometry::CurvePoint::at(glam::Vec3::new(6.0, 4.0, z)),
            ];
            Ok(())
        })
        .unwrap();
    };
    lay(&mut doc, 0.0);
    let solid_at = |doc: &StudioDocument, at: glam::Vec3| {
        query::sample(&doc.terrain().unwrap().field, at).distance < 0.0
    };
    let on_old = glam::Vec3::new(-3.0, 6.0, 0.0);
    let on_new = glam::Vec3::new(0.0, 6.0, 9.0);
    assert!(solid_at(&doc, on_old), "the hill stands above the curve");
    let history = doc.history().len();
    let asphalt = asterune_game_core::enums::MATERIALS
        .iter()
        .position(|(name, _)| *name == "Asphalt")
        .unwrap() as u8;
    let shaper = doc.terrain_along_curve(line, 0, 4.0, 2.0, asphalt).unwrap();
    assert_eq!(doc.arena().get(shaper).unwrap().parent, Some(line));
    assert_eq!(doc.history().len(), history + 1, "one step");
    assert!(!solid_at(&doc, on_old), "cut down to the curve");
    assert!(
        solid_at(&doc, glam::Vec3::new(0.0, 3.0, 0.0)),
        "the ground under it stays"
    );
    assert!(solid_at(&doc, on_new), "the hill beside it stays");

    let built = glam::Vec3::new(3.0, 6.0, 0.0);
    doc.terrain_edit("Mound", |grid| {
        sculpt(
            grid,
            SculptOp::Add,
            &cube(built, 1.0, TerrainMaterial::ROCK),
        );
        Ok(())
    })
    .unwrap();
    lay(&mut doc, 9.0);
    assert!(!solid_at(&doc, on_new), "the bed follows the curve");
    assert!(
        solid_at(&doc, on_old),
        "the hill comes back where the road was"
    );
    let material_at = |doc: &StudioDocument, at: glam::Vec3| {
        query::sample(&doc.terrain().unwrap().field, at).material
    };
    assert_eq!(
        material_at(&doc, built),
        TerrainMaterial::ROCK,
        "what was built on it since stays"
    );

    doc.undo().unwrap();
    assert!(
        !solid_at(&doc, on_old) && solid_at(&doc, on_new),
        "one undo takes back the move and the bed"
    );
}

#[test]
fn river_tracks_curve_edits() {
    use asterune_game_core::instance::terrain::TerrainMaterial;
    use asterune_game_core::instance::terrain::sculpt::{Brush, BrushShape, SculptOp};
    let mut doc = StudioDocument::blank();
    doc.terrain_edit("Plain", |grid| {
        let plain = Brush {
            shape: BrushShape::Cube,
            center: glam::Vec3::Y * -24.0,
            radius: 24.0,
            strength: 1.0,
            falloff: 0.0,
            material: TerrainMaterial::GRASS,
            ..Brush::default()
        };
        asterune_game_core::terrain::sculpt::sculpt(grid, SculptOp::Add, &plain);
        Ok(())
    })
    .unwrap();
    let line = doc.insert_object(Recipe::Curve, None).unwrap();
    doc.edit_curve(line, "Lay", |curve| {
        let ends = [-20.0, 20.0].map(|x| glam::Vec3::new(x, 0.0, 5.0));
        curve.points = ends.map(asterune_geometry::CurvePoint::at).to_vec();
        Ok(())
    })
    .unwrap();
    let river = doc.water_along_curve(line, 6.0, 2.0).unwrap();

    let saved = asterune_game_core::place::save_place(doc.arena()).unwrap();
    let loaded = asterune_game_core::place::load_place(&saved).unwrap();
    let mut world = World::from_instance_arena(RuntimeContext::Studio, loaded).unwrap();
    world.sync_ground_features();
    world.sync_waters(0.0, 0.0);
    let on_curve = doc.arena().world_pose(line).unwrap();
    let on_curve = on_curve.transform_point(glam::Vec3::new(0.0, 0.0, 5.0));
    let found = world
        .sample_water(on_curve, 1.0)
        .expect("water at the middle of the curve");
    let object = world.instances().get(found.object).unwrap();
    assert_eq!(object.name, "River");
    assert!((found.height - on_curve.y).abs() < 1.0, "{found:?}");
    assert!(
        world
            .sample_water(on_curve + glam::Vec3::Z * 12.0, 1.0)
            .is_none()
    );

    doc.undo().unwrap();
    assert!(doc.arena().object(river).is_none(), "one step");
}

#[test]
fn preview_preserves_save_state() {
    let mut document = StudioDocument::blank();
    let part = document.insert_object(Recipe::Block, None).unwrap();
    document.mark_saved();
    let grow = |document: &mut StudioDocument| {
        document
            .preview_apply(false, |document| {
                document.set_reflected_property(
                    part,
                    "Geometry.Size",
                    Variant::Vector3([5.0, 1.0, 1.0]),
                )
            })
            .unwrap();
    };
    document.preview_begin("Past", "test.history").unwrap();
    document.preview_shows_only();
    grow(&mut document);
    assert_eq!(object_at(&document, part).size().x, 5.0, "it shows");
    assert!(!document.is_dirty());
    document.preview_cancel().unwrap();
    document.preview_begin("Grow", "test.plugin").unwrap();
    grow(&mut document);
    assert!(document.is_dirty());
}
