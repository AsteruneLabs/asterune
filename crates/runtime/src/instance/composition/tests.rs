use glam::Vec3;

use super::*;
use crate::instance::object::{Collider, ComponentKind, KINDS, Pose, RECIPES, Recipe, RigidBody};
use crate::instance::{ClassId, InstanceArena, InstanceComponent};
use crate::serialize::props::objects::FIELDS;

fn object(
    arena: &mut InstanceArena,
    name: &str,
    parent: Option<InstanceId>,
    object: ObjectComponent,
) -> InstanceId {
    let id = arena.allocate(ClassId::Object, name, InstanceComponent::Object(object));
    if let Some(parent) = parent {
        arena.set_parent_keeping_local(id, Some(parent)).unwrap();
    }
    id
}

fn icon_exists(icon: &str) -> bool {
    let name = icon.strip_prefix("class/").expect("a class icon");
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../engine/assets/icons/class")
        .join(format!("{name}.svg"))
        .is_file()
}

#[test]
fn every_kind_and_field_is_described() {
    for (index, info) in KINDS.iter().enumerate() {
        assert_eq!(
            info.kind.index(),
            index,
            "KINDS is in ComponentKind::ALL order"
        );
        assert_eq!(info.label, info.kind.name(), "card titles are API names");
        assert!(
            !info.summary.is_empty() && !info.docs.is_empty(),
            "{:?}",
            info.kind
        );
        assert!(!info.on.is_empty(), "{:?} lives somewhere", info.kind);
        assert!(
            icon_exists(info.icon),
            "{:?}'s icon {} is drawn",
            info.kind,
            info.icon
        );
        for field in info.fields {
            assert!(
                !field.label.is_empty() && !field.doc.is_empty(),
                "{:?}.{}",
                info.kind,
                field.name
            );
            assert!(
                FIELDS
                    .iter()
                    .any(|spec| spec.kind == info.kind && spec.field() == field.name),
                "{:?}.{} is a saved field",
                info.kind,
                field.name
            );
            if let Some((min, max)) = field.range {
                assert!(min < max, "{:?}.{}", info.kind, field.name);
            }
        }
        if let Some(enabled) = info.enabled {
            assert!(
                info.field(enabled.name).is_some(),
                "{:?}'s toggle is a field",
                info.kind
            );
        }
    }
    for spec in FIELDS {
        assert!(
            spec.kind.info().field(spec.field()).is_some(),
            "{} has registry metadata",
            spec.prop
        );
    }
}

#[test]
fn component_dependencies_are_transitive() {
    assert_eq!(
        ComponentKind::WalkMode.with_needs(),
        vec![ComponentKind::Movement, ComponentKind::WalkMode]
    );
    assert_eq!(
        ComponentKind::Collider.with_needs(),
        vec![ComponentKind::Collider]
    );
    for kind in ComponentKind::ALL {
        let closure = kind.with_needs();
        assert!(closure.contains(&kind));
        for needed in kind.info().needs {
            assert!(closure.contains(needed));
            assert!(
                !kind.info().conflicts.contains(needed),
                "{kind:?} can't need and refuse {needed:?}"
            );
        }
    }
}

#[test]
fn recipes_build_declared_components() {
    let mut keys = std::collections::HashSet::new();
    let mut builders = std::collections::HashSet::new();
    for info in RECIPES {
        assert!(
            keys.insert(info.key) && builders.insert(info.astra),
            "{} is unique",
            info.key
        );
        assert_eq!(Recipe::from_key(info.key), Some(info.recipe));
        assert_eq!(Recipe::from_builder(info.astra), Some(info.recipe));
        assert!(icon_exists(info.icon), "{}'s icon {}", info.key, info.icon);
        let object = info.recipe.object();
        if let Some(shape) = info.recipe.shape() {
            assert_eq!(
                object.geometry.as_ref().and_then(|g| g.shape()),
                Some(shape)
            );
            assert!(
                object.renderable.is_some() && object.collider.is_some() && object.body.is_some()
            );
        }
        for kind in object.kinds() {
            for needed in kind.with_needs() {
                assert!(
                    object.has(needed),
                    "{} has {needed:?}, which {kind:?} needs",
                    info.key
                );
            }
        }
    }
    for recipe in [Recipe::Block, Recipe::Ball, Recipe::Cylinder] {
        assert_eq!(recipe.object().geometry.unwrap().size, Vec3::ONE);
    }
    let trigger = Recipe::TriggerZone.object();
    assert!(trigger.geometry.is_none() && trigger.renderable.is_none() && trigger.body.is_none());
    assert!(trigger.collider.as_ref().unwrap().sensor);
    assert!(trigger.trigger().is_some());
    let wall = Recipe::InvisibleWall.object();
    assert!(wall.collider.as_ref().unwrap().is_solid() && wall.renderable.is_none());
    assert!(Recipe::WaterVolume.object().collider.unwrap().is_water());
    assert_eq!(
        Recipe::MovingPlatform.object().body.unwrap().mode,
        BodyMode::Kinematic
    );
    assert!(Recipe::Ladder.object().climbable().is_some());
    assert_eq!(Recipe::Group.kinds(), vec![]);
    use ComponentKind as K;
    assert_eq!(Recipe::Card.class(), crate::instance::ClassId::Frame);
    assert_eq!(Recipe::Card.kinds(), vec![K::Padding, K::Corner, K::Stroke]);
    assert_eq!(Recipe::Grid.kinds(), vec![K::Layout]);
    assert_eq!(Recipe::Button.class(), crate::instance::ClassId::TextButton);
    assert_eq!(Recipe::Button.kinds(), vec![K::Padding, K::Corner]);
    for (recipe, preset) in [
        (Recipe::Fire, 1),
        (Recipe::Smoke, 2),
        (Recipe::Sparkles, 3),
        (Recipe::Dust, 0),
    ] {
        assert_eq!(recipe.class(), crate::instance::ClassId::ParticleEmitter);
        assert_eq!(
            recipe.info().group,
            crate::instance::object::RecipeGroup::Effect
        );
        let crate::instance::InstanceComponent::Particle(emitter) = recipe.component() else {
            panic!("{recipe:?} makes an emitter");
        };
        assert_eq!(emitter.preset, preset, "{recipe:?}");
    }
    for recipe in [
        Recipe::Card,
        Recipe::Row,
        Recipe::Column,
        Recipe::Grid,
        Recipe::Button,
    ] {
        assert_eq!(
            recipe.info().group,
            crate::instance::object::RecipeGroup::Gui
        );
        assert!(
            recipe
                .kinds()
                .iter()
                .all(|kind| kind.info().lives_on(crate::instance::object::Host::Gui))
        );
    }
}

#[test]
fn body_reads_mass_owner_and_summary() {
    let mut arena = InstanceArena::new();
    let mut cart = Recipe::Empty.object();
    cart.body = Some(Box::new(RigidBody::default()));
    cart.placed = true;
    let cart = object(&mut arena, "Cart", None, cart);
    let mut bumpers = Vec::new();
    for x in [-1.0, 1.0] {
        let mut piece = ObjectComponent::at(Pose::at(Vec3::new(x, 0.0, 0.0)));
        piece.collider = Some(Collider::primitive(
            crate::instance::object::ColliderShape::Box,
            Vec3::ONE,
        ));
        bumpers.push(object(&mut arena, "Bumper", Some(cart), piece));
    }
    let mass = body_mass(&arena, cart).unwrap();
    assert_eq!((mass.colliders, mass.solid), (2, 2));
    assert!(mass.center.length() < 1e-4, "the two bumpers balance");
    let density = Collider::default().physical_properties().density;
    assert!((mass.mass - 2.0 * density).abs() < 1e-3);
    assert_eq!(
        summary(&arena, cart),
        format!(
            "Body · Dynamic body · 2 colliders · {} kg",
            short(mass.mass)
        )
    );
    let owner = readouts(&arena, bumpers[0]);
    assert_eq!((owner[0].label, owner[0].text.as_str()), ("Body", "Cart"));
    assert_eq!(owner[0].target, Some(cart));
    assert_eq!(
        row_value(&arena, bumpers[0], ComponentKind::Collider),
        "Box"
    );
    assert_eq!(icon(&arena, cart), Some((looks::BODY, "physics")));

    for bumper in &bumpers {
        arena.edit_builtin(*bumper, ComponentKind::Collider, |object| {
            object.collider.as_mut().unwrap().sensor = true;
        });
    }
    let warned = warnings(&arena, cart);
    assert!(
        warned
            .iter()
            .any(|w| w.key == "no_solid_collider"
                && w.fix == Some(Fix::Add(ComponentKind::Collider)))
    );
}

#[test]
fn identity_reports_object_kind() {
    let mut arena = InstanceArena::new();
    let cases = [
        (Recipe::Block, "Block"),
        (Recipe::TriggerZone, "Trigger zone"),
        (Recipe::InvisibleWall, "Invisible wall"),
        (Recipe::WaterVolume, "Water volume"),
        (Recipe::Lake, "Lake"),
        (Recipe::River, "River"),
        (Recipe::Sea, "Sea"),
        (Recipe::TerrainStamp, "Terrain stamp"),
        (Recipe::Ladder, "Ladder"),
        (Recipe::Empty, "Point"),
        (Recipe::Curve, "Curve"),
        (Recipe::Volume, "Volume"),
        (Recipe::FogVolume, "Fog volume"),
        (Recipe::ReflectionProbe, "Reflection probe"),
        (Recipe::LightProbeVolume, "Light probe volume"),
        (Recipe::DecalProjector, "Decal projector"),
        (Recipe::EntitySpawner, "Entity spawner"),
    ];
    for (recipe, name) in cases {
        let id = object(&mut arena, recipe.key(), None, recipe.object());
        assert_eq!(identity(&arena, id), name, "{recipe:?}");
        assert!(icon(&arena, id).is_some_and(|(glyph, _)| icon_exists(glyph)));
        assert!(warnings(&arena, id).is_empty(), "{recipe:?}");
    }
    let group = object(&mut arena, "Group", None, Recipe::Group.object());
    object(&mut arena, "Child", Some(group), Recipe::Block.object());
    assert_eq!(summary(&arena, group), "Group · 1 child");

    let mut lone = Recipe::Empty.object();
    lone.extras = Some(Box::new(crate::instance::object::Extras {
        walk_mode: Some(Default::default()),
        ..Default::default()
    }));
    let lone = object(&mut arena, "Lone", None, lone);
    assert!(
        warnings(&arena, lone)
            .iter()
            .any(|w| w.fix == Some(Fix::Add(ComponentKind::Movement)))
    );
    let mut bare = Recipe::Block.object();
    bare.renderable = None;
    bare.collider = None;
    let bare = object(&mut arena, "Bare", None, bare);
    assert!(
        warnings(&arena, bare)
            .iter()
            .any(|w| w.fix == Some(Fix::Add(ComponentKind::Renderable)))
    );
}

#[test]
fn layout_reports_target() {
    let mut arena = InstanceArena::new();
    let gui = || InstanceComponent::GuiObject(crate::gui::GuiObjectComponent::default());
    let list = arena.allocate(ClassId::Frame, "List", gui());
    let layout = arena.fresh_builtin(list, ComponentKind::Layout).unwrap();
    arena.add_builtin(list, layout).unwrap();
    assert!(
        warnings(&arena, list)
            .iter()
            .any(|w| w.key == "layout_without_children")
    );
    assert_eq!(readouts(&arena, list)[0].text, "Nothing yet");
    for name in ["A", "B"] {
        let item = arena.allocate(ClassId::TextLabel, name, gui());
        arena.set_parent(item, Some(list)).unwrap();
    }
    assert!(warnings(&arena, list).is_empty());
    assert_eq!(readouts(&arena, list)[0].text, "2 children");
}
