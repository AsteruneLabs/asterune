use super::*;
use crate::datamodel::{DataModel, RuntimeContext};
use crate::enums;
use crate::enums::MATERIALS;
use crate::instance::{CameraInterpolation, ClassId};
use crate::reflection::TransformValue;
use crate::serialize::props;
use crate::world::{NetworkOwner, World};

fn probe(class: ClassId) -> Option<(World, InstanceId)> {
    let mut world = World::from_instance_arena(
        RuntimeContext::Studio,
        DataModel::new(RuntimeContext::Studio).instances,
    )
    .expect("a blank Studio world is valid");
    let id = match class {
        ClassId::Object => world.spawn(crate::world_api::Object::block()),
        _ => world.create_instance(class)?,
    };
    Some((world, id))
}

fn creatable() -> Vec<ClassId> {
    ReflectionRegistry::standard()
        .classes()
        .filter(|class| class.creatable)
        .map(|class| class.id)
        .collect()
}

#[test]
fn part_exposes_physics_flags() {
    let (world, id) = probe(ClassId::Object).unwrap();
    let slots = slots(world.instances(), id);
    let by_name: BTreeMap<_, _> = slots.iter().map(|slot| (slot.name, slot)).collect();
    for name in [
        "Collider.Massless",
        "Renderable.CastShadow",
        "Collider.CollisionGroup",
        "Collider.CanQuery",
    ] {
        assert!(
            by_name.get(name).is_some_and(|slot| slot.writable()),
            "{name} should be editable",
        );
    }
    assert_eq!(
        by_name.get("Geometry.Size").map(|slot| slot.label),
        Some("Size")
    );
    assert_eq!(
        by_name.get("Geometry.Shape").map(|slot| slot.label),
        Some("Shape")
    );
}

#[test]
fn enum_values_round_trip_index_and_value_storage() {
    let (mut world, id) = probe(ClassId::Object).unwrap();
    let wood = enums::enum_item_value("Material", "Wood").unwrap();
    write(
        world.instances_mut(),
        id,
        "Renderable.Material",
        Variant::Enum(EnumValue {
            enum_name: "Material",
            value: wood,
        }),
    )
    .unwrap();
    let index = MATERIALS
        .iter()
        .position(|(name, _)| *name == "Wood")
        .unwrap();
    assert_eq!(
        world
            .object(id)
            .unwrap()
            .renderable
            .as_ref()
            .unwrap()
            .material as usize,
        index
    );
    let slots = slots(world.instances(), id);
    let material = slots
        .iter()
        .find(|slot| slot.name == "Renderable.Material")
        .unwrap();
    assert_eq!(
        material.value,
        Variant::Enum(EnumValue {
            enum_name: "Material",
            value: wood
        })
    );
}

#[test]
fn property_writes_leave_lazy_mesh_unloaded() {
    use crate::instance::{GeometryComponent, GeometryRecord, object::GeometrySource};

    let (mut world, id) = probe(ClassId::Object).unwrap();
    let mesh = GeometryComponent::from_record(&GeometryRecord {
        mesh_ref: Some(crate::blobs::BlobHash([7; 16])),
        mesh_project: Some(asterune_testkit::scratch_path("missing-mesh").into()),
        extent: Some([2.0; 3]),
        ..Default::default()
    });
    world
        .object_mut(id)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .source = GeometrySource::Mesh(Box::new(mesh));
    write(
        world.instances_mut(),
        id,
        "Renderable.Visible",
        Variant::Bool(false),
    )
    .unwrap();
    write(
        world.instances_mut(),
        id,
        "Geometry.Size",
        Variant::Vector3([3.0, 4.0, 5.0]),
    )
    .unwrap();
    let object = world.object(id).unwrap();
    assert!(!object.renderable.as_ref().unwrap().visible);
    let geometry = object.geometry.as_ref().unwrap();
    assert_eq!(geometry.size.to_array(), [3.0, 4.0, 5.0]);
    assert!(!geometry.source.mesh().unwrap().is_resident());
}

#[test]
fn write_preserves_simulation_state() {
    let (mut world, id) = probe(ClassId::Object).unwrap();
    world.set_body_owner(id, NetworkOwner::Player(7));
    write(
        world.instances_mut(),
        id,
        "Renderable.Transparency",
        Variant::Float(0.25),
    )
    .unwrap();
    let part = world.object(id).unwrap();
    assert_eq!(part.renderable.as_ref().unwrap().transparency, 0.25);
    assert_eq!(world.body_owner(id), Some(NetworkOwner::Player(7)));
}

#[test]
fn runtime_fields_preserved_on_edit() {
    use crate::instance::InstanceComponent;

    fn edit(
        class: ClassId,
        property: &str,
        value: Variant,
        perturb: impl FnOnce(&mut InstanceComponent),
        check: impl FnOnce(&InstanceComponent) -> bool,
    ) {
        let (mut world, id) =
            probe(class).unwrap_or_else(|| panic!("{} is creatable", class.name()));
        perturb(&mut world.node_mut(id).unwrap().component);
        write(world.instances_mut(), id, property, value)
            .unwrap_or_else(|error| panic!("{}.{property}: {error:?}", class.name()));
        assert!(
            check(&world.node(id).unwrap().component),
            "{}: runtime state did not survive editing {property}",
            class.name()
        );
    }

    edit(
        ClassId::Camera,
        "FieldOfView",
        Variant::Float(50.0),
        |component| {
            let InstanceComponent::Camera(camera) = component else {
                panic!()
            };
            camera.interpolation = Some(CameraInterpolation {
                start_position: glam::Vec3::ZERO,
                start_rotation: glam::Quat::IDENTITY,
                start_focus_position: glam::Vec3::ZERO,
                start_focus_rotation: glam::Quat::IDENTITY,
                end_position: glam::Vec3::ONE,
                end_rotation: glam::Quat::IDENTITY,
                end_focus_position: glam::Vec3::ONE,
                end_focus_rotation: glam::Quat::IDENTITY,
                elapsed: 0.25,
                duration: 1.0,
            });
        },
        |component| {
            let InstanceComponent::Camera(camera) = component else {
                return false;
            };
            camera.field_of_view == 50.0 && camera.interpolation.is_some_and(|i| i.elapsed == 0.25)
        },
    );
    edit(
        ClassId::Sound,
        "Volume",
        Variant::Float(0.75),
        |component| {
            let InstanceComponent::Sound(sound) = component else {
                panic!()
            };
            sound.play_count = 3;
            sound.playback_generation = 5;
            sound.pause_generation = 2;
            sound.stop_generation = 1;
            sound.transient = true;
        },
        |component| {
            let InstanceComponent::Sound(sound) = component else {
                return false;
            };
            sound.volume == 0.75
                && sound.play_count == 3
                && sound.playback_generation == 5
                && sound.pause_generation == 2
                && sound.stop_generation == 1
                && sound.transient
        },
    );
}

#[test]
fn locked_slots_reject_writes() {
    let (mut world, id) = probe(ClassId::Object).unwrap();
    let error = write(world.instances_mut(), id, "Parent", Variant::Instance(None)).unwrap_err();
    assert!(matches!(error, PropertyError::Locked { .. }));
    let error = write(
        world.instances_mut(),
        id,
        "Renderable.CastShadow",
        Variant::String("yes".into()),
    )
    .unwrap_err();
    assert!(matches!(error, PropertyError::Type { .. }));
}

#[test]
fn property_coverage_matches_record() {
    use std::fmt::Write as _;
    let registry = ReflectionRegistry::standard();
    let mut report = String::from(
        "# Property schema against property storage, per creatable class.\n\
             # Generated by reflection::properties::tests; see that test for what it means.\n\
             #   stored   a property the engine saves that the class schema does not declare\n\
             #   unbacked a property the schema declares that nothing stores\n",
    );
    for class in creatable() {
        let Some((world, id)) = probe(class) else {
            continue;
        };
        let descriptor = registry
            .class(class.name())
            .expect("creatable implies described");
        let declared: BTreeSet<&str> = descriptor
            .members
            .iter()
            .filter(|member| member.kind == super::super::MemberKind::Property)
            .map(|member| member.name)
            .collect();
        let slots = slots(world.instances(), id);
        let stored: Vec<&str> = slots
            .iter()
            .filter(|slot| !slot.declared)
            .map(|slot| slot.name)
            .collect();
        let unbacked: Vec<&str> = slots
            .iter()
            .filter(|slot| slot.lock == Some(PropertyLock::Unbacked))
            .map(|slot| slot.name)
            .collect();
        let _ = declared;
        if stored.is_empty() && unbacked.is_empty() {
            continue;
        }
        let _ = writeln!(report, "\n[{}]", class.name());
        if !stored.is_empty() {
            let _ = writeln!(report, "stored   {}", stored.join(" "));
        }
        if !unbacked.is_empty() {
            let _ = writeln!(report, "unbacked {}", unbacked.join(" "));
        }
    }
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/reflection/registry/coverage.txt"
    );
    if asterune_env::BLESS_COVERAGE.flag() {
        std::fs::write(path, &report).expect("coverage report is writable");
        return;
    }
    let recorded = std::fs::read_to_string(path).unwrap_or_default();
    assert_eq!(
        report, recorded,
        "property coverage moved; re-read it, then bless it with \
             ASTERUNE_BLESS_COVERAGE=1",
    );
}

#[test]
fn property_write_round_trip_isolated() {
    let mut damage = Vec::new();
    for class in creatable() {
        let Some((mut world, id)) = probe(class) else {
            continue;
        };
        let before = slots(world.instances(), id);
        for slot in &before {
            if !slot.writable() {
                continue;
            }
            let candidates = different_values(slot);
            if candidates.is_empty() {
                continue;
            }
            let mut survived = None;
            let mut rejected = Vec::new();
            for edited in &candidates {
                if write(world.instances_mut(), id, slot.name, edited.clone()).is_err() {
                    rejected.push(format!("{edited:?} refused"));
                    continue;
                }
                let after = slots(world.instances(), id);
                let read_back = after
                    .iter()
                    .find(|other| other.name == slot.name)
                    .map(|other| other.value.clone());
                if read_back.as_ref() == Some(edited) {
                    survived = Some((edited.clone(), after));
                    break;
                }
                rejected.push(format!("wrote {edited:?}, read back {read_back:?}"));
            }
            match survived {
                Some((_, after)) => {
                    let disturbed: Vec<&str> = before
                        .iter()
                        .zip(&after)
                        .filter(|(a, b)| {
                            a.name == b.name
                                && a.name != slot.name
                                && a.value != b.value
                                && !aliased(slot, a)
                                && !coupled(class, slot.name, a.name)
                        })
                        .map(|(a, _)| a.name)
                        .collect();
                    if !disturbed.is_empty() {
                        damage.push(format!(
                            "{}.{} also moved {disturbed:?}",
                            class.name(),
                            slot.name,
                        ));
                    }
                }
                None => damage.push(format!(
                    "{}.{}: {}",
                    class.name(),
                    slot.name,
                    rejected.join("; "),
                )),
            }
            let _ = write(world.instances_mut(), id, slot.name, slot.value.clone());
        }
    }
    assert!(
        damage.is_empty(),
        "{} properties do not survive being edited:\n{}",
        damage.len(),
        damage.join("\n"),
    );
}

fn aliased(written: &PropertySlot, other: &PropertySlot) -> bool {
    written.alias_for == Some(other.name) || other.alias_for == Some(written.name)
}

fn coupled(class: ClassId, written: &str, moved: &str) -> bool {
    match class {
        ClassId::Object => {
            const FRAME: [&str; 5] = [
                "Transform",
                "LocalTransform",
                "Position",
                "LocalPosition",
                "Rotation",
            ];
            FRAME.contains(&written) && FRAME.contains(&moved)
        }
        _ => false,
    }
}

#[test]
fn stored_property_names_interned() {
    let mut orphans = BTreeSet::new();
    for class in creatable() {
        let Some((world, id)) = probe(class) else {
            continue;
        };
        let node = world.node(id).unwrap();
        for name in live_props(&record_for(node)).keys() {
            if props::intern_prop_name(name).is_none() {
                orphans.insert(*name);
            }
        }
    }
    let world = World::from_instance_arena(
        RuntimeContext::Studio,
        DataModel::new(RuntimeContext::Studio).instances,
    )
    .expect("a blank Studio world is valid");
    for node in world.instances().iter() {
        for name in live_props(&record_for(node)).keys() {
            if props::intern_prop_name(name).is_none() {
                orphans.insert(*name);
            }
        }
    }
    assert!(
        orphans.is_empty(),
        "these are written and dropped on load; add them to PROP_NAMES: {orphans:?}",
    );
}

fn different_values(slot: &PropertySlot) -> Vec<Variant> {
    let float = |value: f32| Variant::Float(f64::from(value));
    match &slot.value {
        Variant::Bool(value) => vec![Variant::Bool(!value)],
        Variant::Int(value) => vec![
            Variant::Int(value.wrapping_add(1)),
            Variant::Int((value - 1).max(0)),
            Variant::Int(if *value == 0 { 1 } else { 0 }),
        ],
        Variant::Float(value) if value.is_finite() => {
            let value = *value as f32;
            vec![
                float(value + 1.0),
                float(if value > 0.5 { 0.25 } else { 0.75 }),
                float((value - 1.0).max(0.0)),
            ]
        }
        Variant::Vector2(axes) => vec![
            Variant::Vector2([axes[0] + 1.0, axes[1] - 2.0]),
            Variant::Vector2(if axes[0] > 0.5 {
                [0.0, -1.0]
            } else {
                [1.0, 0.0]
            }),
        ],
        Variant::Vector3(axes) => {
            vec![Variant::Vector3([
                axes[0] + 1.0,
                axes[1] + 2.0,
                axes[2] + 3.0,
            ])]
        }
        Variant::Color(channels) => {
            let byte = |channel: f32| (channel * 255.0).round() / 255.0;
            vec![Variant::Color([
                byte(if channels[0] > 0.5 { 0.25 } else { 0.75 }),
                byte(channels[1]),
                byte(channels[2]),
            ])]
        }
        Variant::Transform(frame) => vec![Variant::Transform(TransformValue {
            position: [
                frame.position[0] + 1.0,
                frame.position[1] - 2.0,
                frame.position[2] + 3.0,
            ],
            rotation: frame.rotation,
        })],
        Variant::UDim2([x, y]) => vec![Variant::UDim2([
            UDimValue {
                scale: x.scale + 0.25,
                offset: x.offset + 7,
            },
            *y,
        ])],
        Variant::Enum(item) => enums::enum_items(item.enum_name)
            .unwrap_or(&[])
            .iter()
            .map(|(_, value)| *value)
            .filter(|value| *value != item.value)
            .map(|value| {
                Variant::Enum(EnumValue {
                    enum_name: item.enum_name,
                    value,
                })
            })
            .collect(),
        _ => Vec::new(),
    }
}

#[test]
fn content_values_match_slots() {
    let from_slots = |arena: &InstanceArena, id: InstanceId| -> Vec<(&'static str, String)> {
        let mut found: Vec<_> = slots(arena, id)
            .into_iter()
            .filter_map(|slot| match slot.value {
                Variant::ContentId(value) => Some((slot.name, value)),
                Variant::String(value) if is_material_asset(slot.name) => Some((slot.name, value)),
                _ => None,
            })
            .collect();
        found.sort();
        found
    };
    let mut checked = 0;
    for class in creatable() {
        let Some((mut world, id)) = probe(class) else {
            continue;
        };
        let names: Vec<&'static str> = slots(world.instances(), id)
            .into_iter()
            .filter(|slot| slot.writable())
            .filter(|slot| {
                matches!(slot.value, Variant::ContentId(_)) || is_material_asset(slot.name)
            })
            .map(|slot| slot.name)
            .collect();
        for (index, name) in names.iter().enumerate() {
            let value = format!("asset://images/probe{index}.png");
            let variant = if is_material_asset(name) {
                Variant::String(value)
            } else {
                Variant::ContentId(value)
            };
            let _ = write(world.instances_mut(), id, name, variant);
        }
        let mut lean = content_values(world.instances(), id);
        lean.sort();
        assert_eq!(lean, from_slots(world.instances(), id), "{}", class.name());
        let pointing: Vec<ReferenceSlot> = slots(world.instances(), id)
            .into_iter()
            .filter(|slot| {
                slot.name != "Parent"
                    && (matches!(slot.value, Variant::Instance(_) | Variant::ContentId(_))
                        || (is_material_asset(slot.name)
                            && matches!(slot.value, Variant::String(_))))
            })
            .map(|slot| ReferenceSlot {
                name: slot.name,
                label: slot.label,
                value: slot.value,
            })
            .collect();
        assert_eq!(
            reference_slots(world.instances(), id),
            pointing,
            "{}: the same slots in the same order",
            class.name()
        );
        checked += usize::from(!lean.is_empty());
    }
    assert!(checked > 10, "only {checked} classes held content");
}

#[test]
fn defaults_match_schema() {
    let registry = ReflectionRegistry::standard();
    let close = |a: f64, b: f64| a == b || (a - b).abs() <= 1e-4 * a.abs().max(b.abs()).max(1.0);
    let mut damage = Vec::new();
    for class in creatable() {
        let Some((world, id)) = probe(class) else {
            continue;
        };
        for slot in slots(world.instances(), id) {
            let Some(default) = registry
                .member(class.name(), slot.name)
                .and_then(|member| member.default.clone())
            else {
                continue;
            };
            let agrees = match (&default, &slot.value) {
                (Variant::Float(a), Variant::Float(b)) => close(*a, *b),
                (Variant::Vector3(a), Variant::Vector3(b)) => a
                    .iter()
                    .zip(b)
                    .all(|(a, b)| close(f64::from(*a), f64::from(*b))),
                (Variant::Vector2(a), Variant::Vector2(b)) => a
                    .iter()
                    .zip(b)
                    .all(|(a, b)| close(f64::from(*a), f64::from(*b))),
                (Variant::NumberRange(a), Variant::NumberRange(b)) => a
                    .iter()
                    .zip(b)
                    .all(|(a, b)| close(f64::from(*a), f64::from(*b))),
                _ => true,
            };
            if !agrees {
                damage.push(format!(
                    "{}.{}: schema says {default:?}, a fresh one holds {:?}",
                    class.name(),
                    slot.name,
                    slot.value
                ));
            }
        }
    }
    assert!(damage.is_empty(), "{}", damage.join("\n"));
}

#[test]
fn gui_field_updates_match_whole_record_writes() {
    use crate::gui::{GuiLayoutComponent, GuiLayoutKind};
    use crate::instance::object::{BuiltinComponent, ComponentKind};
    let (mut world, id) = probe(ClassId::Frame).expect("a frame");
    let kinds: Vec<GuiLayoutKind> = ComponentKind::ALL
        .into_iter()
        .filter_map(ComponentKind::gui)
        .collect();
    let mut written = 0;
    for kind in kinds {
        let Ok(_) = world.add_builtin(
            id,
            BuiltinComponent::Gui(Box::new(GuiLayoutComponent::new(kind))),
        ) else {
            continue;
        };
        let prefix = format!(
            "{}.",
            ComponentKind::ALL
                .into_iter()
                .find(|k| k.gui() == Some(kind))
                .unwrap()
                .name()
        );
        for slot in slots(world.instances(), id) {
            if !slot.name.starts_with(&prefix) || !slot.writable() {
                continue;
            }
            for edited in different_values(&slot) {
                let mut fast = world.instances().share();
                let mut general = world.instances().share();
                let quick = write(&mut fast, id, slot.name, edited.clone());
                let whole = write_through_record(&mut general, id, slot.name, edited.clone());
                assert_eq!(
                    quick.is_ok(),
                    whole.is_ok(),
                    "{}: {quick:?} / {whole:?}",
                    slot.name
                );
                let shown = |arena: &InstanceArena| {
                    format!("{:?}", arena.get(id).map(|node| &node.component))
                };
                assert_eq!(shown(&fast), shown(&general), "{} = {edited:?}", slot.name);
                written += 1;
            }
        }
        let gui_kind = ComponentKind::ALL
            .into_iter()
            .find(|k| k.gui() == Some(kind))
            .unwrap();
        world.remove_builtin(id, gui_kind).expect("taken off again");
    }
    assert!(written > 40, "only {written} component fields written");
}
