use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::instance::ClassId;
use crate::reflection::ReflectionRegistry;

#[test]
fn data_type_class_names_disjoint() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../game-core/astra-api.json");
    let source = std::fs::read_to_string(path).expect("astra-api.json is committed");
    let value: serde_json::Value = serde_json::from_str(&source).expect("parses");
    let names = |section: &str| -> BTreeSet<String> {
        value[section]
            .as_array()
            .expect("array")
            .iter()
            .map(|entry| entry["name"].as_str().expect("name").to_owned())
            .collect()
    };
    let shared: Vec<_> = names("classes")
        .intersection(&names("dataTypes"))
        .cloned()
        .collect();
    assert!(
        shared.is_empty(),
        "these names are both a class and a data type: {shared:?}"
    );
}

#[test]
fn class_ids_have_one_spec() {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for spec in classes() {
        *seen.entry(spec.name()).or_default() += 1;
    }
    let duplicates: Vec<_> = seen.iter().filter(|(_, count)| **count > 1).collect();
    assert!(
        duplicates.is_empty(),
        "duplicate class rows: {duplicates:?}"
    );

    let missing: Vec<_> = ClassId::ALL
        .iter()
        .filter(|id| !classes().any(|spec| spec.id() == Some(**id)))
        .map(|id| id.name())
        .collect();
    assert!(
        missing.is_empty(),
        "these ClassIds have no row in api::classes_table: {missing:?}"
    );

    let concrete = classes().filter(|spec| spec.id().is_some()).count();
    assert_eq!(
        concrete,
        ClassId::ALL.len(),
        "the schema has concrete rows that are not ClassIds"
    );
}

#[test]
fn only_abstract_or_planned_classes_lack_id() {
    for spec in classes() {
        if spec.id().is_some() {
            continue;
        }
        assert!(
            matches!(spec.kind, ClassKind::Abstract) || spec.planned,
            "{} has no ClassId but is neither abstract nor planned",
            spec.name()
        );
    }
}

#[test]
fn superclass_chains_end_at_instance() {
    for spec in classes() {
        if spec.planned {
            continue;
        }
        let mut current = spec.name();
        let mut steps = 0;
        while let Some(parent) = superclass_of(current) {
            assert!(
                class_by_name(parent).is_some(),
                "{current} names a superclass {parent} the schema does not have"
            );
            current = parent;
            steps += 1;
            assert!(steps < 32, "{} has a cyclic ancestry", spec.name());
        }
        assert_eq!(
            current,
            "Instance",
            "{}'s chain ends at {current}",
            spec.name()
        );
    }
}

#[test]
fn schema_superclasses_match_class_id() {
    for id in ClassId::ALL {
        let spec = class_by_id(*id);
        assert_eq!(
            spec.superclass,
            Some(id.immediate_superclass_name()),
            "{} superclass",
            id.name()
        );
    }
}

#[test]
fn gated_classes_reachable_from_some_context() {
    for spec in classes() {
        assert!(
            [
                ExecutionContext::GameServer,
                ExecutionContext::GameClient,
                ExecutionContext::Studio,
                ExecutionContext::Plugin,
                ExecutionContext::Core,
            ]
            .into_iter()
            .any(|context| spec.capability.granted_to(context)),
            "{} needs {}, which nothing holds",
            spec.name(),
            spec.capability.name()
        );
    }
}

#[test]
fn gated_services_match_expected_list() {
    let mut gated: Vec<_> = classes()
        .filter(|spec| spec.capability != Capability::None)
        .map(|spec| (spec.name(), spec.capability.name()))
        .collect();

    gated.sort();
    assert!(
        classes()
            .filter(|spec| spec.capability != Capability::None)
            .all(|spec| spec.is_service()),
        "a non-service class is gated; check that Instance.new's enforcement covers it"
    );
    assert_eq!(
        gated,
        [
            ("EngineUI", "CoreUi"),
            ("History", "StudioEdit"),
            ("Selection", "StudioEdit"),
            ("Tests", "TestAutomation"),
        ]
    );
}

fn api_dump_enums() -> BTreeMap<String, BTreeSet<String>> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../game-core/astra-api.json");
    let source = std::fs::read_to_string(path).expect("astra-api.json is committed");
    let value: serde_json::Value = serde_json::from_str(&source).expect("parses");
    value["enums"]
        .as_array()
        .expect("enums array")
        .iter()
        .map(|entry| {
            let name = entry["name"].as_str().expect("enum name").to_owned();
            let items = entry["items"]
                .as_array()
                .expect("items array")
                .iter()
                .map(|item| item["name"].as_str().expect("item name").to_owned())
                .collect();
            (name, items)
        })
        .collect()
}

#[test]
fn live_enums_and_items_are_in_api_dump() {
    let dump = api_dump_enums();
    for spec in enum_specs() {
        let present = match spec.item() {
            None => dump.contains_key(spec.name),
            Some(item) => dump
                .get(spec.name)
                .is_some_and(|items| items.contains(item)),
        };
        let what = match spec.item() {
            None => format!("Enum.{}", spec.name),
            Some(item) => format!("Enum.{}.{item}", spec.name),
        };
        assert!(
            present,
            "{what} is declared live but the dump does not have it"
        );
    }
}

#[test]
fn containment_inherits_from_abstract_class() {
    for light in ["PointLight", "SpotLight", "SurfaceLight", "AreaLight"] {
        assert_eq!(
            parent_rule(light),
            ParentRule::Under(&["Object"]),
            "{light} inherits its home from Light"
        );
    }
    assert_eq!(
        parent_rule("ShaderEffect"),
        ParentRule::Under(&["Environment", "Camera"])
    );
    assert_eq!(family("SpotLight"), Family::Lighting);
    assert_eq!(family("TextButton"), Family::Interface);
    assert_eq!(family("HingeConstraint"), Family::Physics);
    assert_eq!(family("ModuleScript"), Family::Script);
}

#[test]
fn containment_reports_refusing_side() {
    assert!(can_parent("Object", "World").is_allowed());
    assert!(can_parent("Weld", "World").is_allowed());
    assert!(can_parent("ShaderEffect", "Environment").is_allowed());

    assert_eq!(
        can_parent("ShaderEffect", "World"),
        Containment::NotItsPlace {
            child: "ShaderEffect",
            belongs: &["Environment", "Camera"],
        }
    );
    assert!(matches!(
        can_parent("Object", "Environment"),
        Containment::NotAccepted {
            parent: "Environment",
            ..
        }
    ));
    assert_eq!(
        can_parent("Object", "Environment").reason(),
        "Environment holds only ShaderEffect"
    );
    assert!(
        can_parent("Environment", "World").is_allowed(),
        "a scene's content"
    );
}

#[test]
fn storage_and_folder_containment_overrides() {
    assert!(can_parent("ScreenGui", "Shared").is_allowed());
    assert!(can_parent("ShaderEffect", "Server").is_allowed());
    assert!(
        can_parent("ScreenGui", "World").is_allowed(),
        "a HUD is a scene's content"
    );
    assert!(!can_parent("ScreenGui", "Object").is_allowed());

    assert!(can_parent("Folder", "Environment").is_allowed());
    assert!(can_parent("Script", "Environment").is_allowed());
    assert!(!can_parent("Object", "Environment").is_allowed());

    assert_eq!(
        can_parent("Folder", "Tweens").reason(),
        "Tweens holds nothing"
    );
    assert_eq!(can_parent("Script", "Http").reason(), "Http holds nothing");
}

#[test]
fn folder_enforces_child_rules() {
    assert_eq!(parent_rule("Folder"), ParentRule::Anywhere);
    assert_eq!(child_rule("Folder"), ChildRule::Any);
    assert!(can_parent("Folder", "Environment").is_allowed());
    assert!(can_parent("Object", "Folder").is_allowed());
    assert!(!can_parent("Decal", "Folder").is_allowed());
    assert!(!must_parent("Decal", "Folder").is_allowed());
    assert!(must_parent("Decal", "Shared").is_allowed());
}

#[test]
fn engine_containment_enforcement() {
    for (child, parent) in [("ScreenGui", "Object"), ("Frame", "World")] {
        assert!(
            !can_parent(child, parent).is_allowed(),
            "{child} does not belong in {parent}"
        );
        assert!(
            must_parent(child, parent).is_allowed(),
            "{child} in {parent} is untidy, not broken"
        );
        assert!(!is_attached(child), "{child} is not attached to its parent");
    }

    for (child, parent) in [
        ("Decal", "Folder"),
        ("PointLight", "World"),
        ("ParticleEmitter", "World"),
        ("Pose", "World"),
        ("EchoSoundEffect", "World"),
        ("StatsItem", "World"),
    ] {
        assert!(is_attached(child), "{child} is attached to its parent");
        assert!(
            !must_parent(child, parent).is_allowed(),
            "{child} in {parent} does nothing at all"
        );
    }

    assert!(!must_parent("Object", "DataModel").is_allowed());
    assert!(!must_parent("World", "World").is_allowed());
    assert!(!must_parent("DataModel", "World").is_allowed());
}

#[test]
fn root_and_service_containment_is_implicit() {
    assert!(can_parent("World", "DataModel").is_allowed());
    assert!(can_parent("Http", "DataModel").is_allowed());
    assert_eq!(
        can_parent("World", "World"),
        Containment::NotItsPlace {
            child: "World",
            belongs: &["DataModel"],
        }
    );
    assert_eq!(
        can_parent("Object", "DataModel"),
        Containment::RootHoldsServices
    );
    assert_eq!(
        can_parent("DataModel", "World"),
        Containment::Unparentable { child: "DataModel" }
    );
}

#[test]
fn default_insert_parent_by_class() {
    assert_eq!(natural_home("Script"), Some("Server"));
    assert_eq!(natural_home("ModuleScript"), Some("Shared"));
    assert_eq!(natural_home("ScreenGui"), Some("PlayerUI"));
    assert_eq!(natural_home("Object"), Some("World"));
    assert_eq!(
        natural_home("Frame"),
        None,
        "a Frame needs something to go in"
    );

    assert_eq!(
        required_home("ShaderEffect"),
        None,
        "a Camera takes one too"
    );
    assert_eq!(natural_home("MaterialVariant"), Some("Materials"));
    assert_eq!(required_home("Terrain"), None, "World or a scene's root");
    assert_eq!(
        required_home("PointLight"),
        None,
        "BasePart is not a service"
    );
}

#[test]
fn authoring_containers_list() {
    let authored: Vec<_> = classes()
        .filter(|spec| spec.is_service())
        .map(|spec| spec.name())
        .filter(|name| is_authored_container(name))
        .collect();
    assert_eq!(
        authored,
        [
            "World",
            "Players",
            "Shared",
            "Server",
            "Client",
            "Audio",
            "Stats",
            "Localization",
            "Materials",
        ]
    );
    assert!(is_container("EngineUI") && !is_authored_container("EngineUI"));
    for child in ["Folder", "ModuleScript", "Script", "ScreenGui"] {
        assert!(
            can_parent(child, "EngineUI").is_allowed(),
            "{child} under EngineUI: {:?}",
            can_parent(child, "EngineUI")
        );
    }
    assert!(
        can_parent("Script", "ScreenGui").is_allowed(),
        "the bootstrap lives under the screen"
    );
    assert!(can_parent("ModuleScript", "Folder").is_allowed());
    assert!(
        !can_parent("Object", "EngineUI").is_allowed(),
        "an object is not interface"
    );
}

#[test]
fn insert_palette_filters_by_container() {
    let lighting = accepted_children("Environment", true);
    assert!(lighting.contains(&"ShaderEffect"));
    assert!(lighting.contains(&"Folder"), "organisation goes anywhere");
    assert!(!lighting.contains(&"Object"));
    assert!(
        lighting.len() < 48,
        "Environment offered {} classes: {lighting:?}",
        lighting.len()
    );

    let world_root = accepted_children("World", true);
    assert!(world_root.contains(&"Object"));
    assert!(!world_root.contains(&"ShaderEffect"));

    assert!(accepted_children("Tweens", true).is_empty());

    let frame = accepted_children("Frame", true);
    assert!(frame.contains(&"TextLabel"));
    assert!(!frame.contains(&"Object"));
}

#[test]
fn catalog_families_cover_creatable_classes() {
    let other: Vec<_> = classes()
        .filter(|spec| spec.is_creatable() && !spec.planned)
        .map(|spec| spec.name())
        .filter(|name| family(name) == Family::Other)
        .collect();
    assert_eq!(other, ["StatsItem", "Camera"]);
    for family_kind in Family::ALL {
        if matches!(family_kind, Family::Service | Family::Other) {
            continue;
        }
        assert!(
            classes().any(|spec| { spec.is_creatable() && family(spec.name()) == *family_kind }),
            "{} is an empty drawer",
            family_kind.label()
        );
    }
}

#[test]
fn methods_are_audited_for_parallel_use() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../game-core/astra-api.json");
    let source = std::fs::read_to_string(path).expect("astra-api.json is committed");
    let value: serde_json::Value = serde_json::from_str(&source).expect("parses");
    let unaudited: Vec<String> = value["classes"]
        .as_array()
        .expect("classes array")
        .iter()
        .flat_map(|class| {
            let name = class["name"].as_str().expect("class name").to_owned();
            class["members"]
                .as_array()
                .expect("members array")
                .iter()
                .filter(|member| member["kind"] == "method")
                .filter(|member| member["threadSafety"] == "Unsafe")
                .map(move |member| {
                    format!("{name}.{}", member["name"].as_str().expect("member name"))
                })
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        unaudited.is_empty(),
        "these methods have no ThreadSafety decision. Read what each one does and add a row to \
         api::members_table: ReadParallel if it only reads, SerialOnly if it writes anything the \
         calling thread does not own or hands back a handle that writes, WriteParallel if what it \
         writes is group-private or internally synchronised. {unaudited:?}"
    );
}

#[test]
fn subclass_reflects_ancestor_members() {
    let registry = ReflectionRegistry::standard();
    let mut missing = Vec::new();
    for child in ClassId::ALL {
        if *child == ClassId::World {
            continue;
        }
        let Some(child_members) = registry.class(child.name()) else {
            continue;
        };
        for ancestor in ClassId::ALL {
            if ancestor == child || !child.is_a(ancestor.name()) {
                continue;
            }
            let Some(ancestor_members) = registry.class(ancestor.name()) else {
                continue;
            };
            for member in &ancestor_members.members {
                if !child_members
                    .members
                    .iter()
                    .any(|own| own.name == member.name)
                {
                    missing.push(format!(
                        "{}.{} (from {})",
                        child.name(),
                        member.name,
                        ancestor.name()
                    ));
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "members a subclass does not inherit:\n  {}",
        missing.join("\n  ")
    );
}

#[test]
fn family_members_reflect_family_surface() {
    let registry = ReflectionRegistry::standard();
    let families: &[(&str, &[&str], &[&str])] = &[
        (
            "BasePart",
            &["Anchored", "Transform", "CanCollide", "Material"],
            &["Terrain"],
        ),
        (
            "Constraint",
            &["Attachment0", "Attachment1", "Enabled"],
            &[],
        ),
        ("GuiObject", &["Position", "Size", "Visible", "ZIndex"], &[]),
        ("GuiLayerCollector", &["Enabled"], &[]),
        ("Light", &["Brightness", "Color", "Enabled"], &[]),
        ("FaceInstance", &["Face"], &[]),
        ("LuaSourceContainer", &["Source"], &[]),
        ("BaseScript", &["Disabled"], &[]),
        ("SoundEffect", &["Enabled", "Priority"], &[]),
        ("BevelMesh", &["Bevel"], &[]),
    ];
    let mut missing = Vec::new();
    for (family, surface, except) in families {
        for id in ClassId::ALL {
            if !id.is_a(family) || except.contains(&id.name()) {
                continue;
            }
            let Some(descriptor) = registry.class(id.name()) else {
                continue;
            };
            for member in *surface {
                if !descriptor.members.iter().any(|own| own.name == *member) {
                    missing.push(format!("{}.{member} (a {family})", id.name()));
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "family members a class lacks:\n  {}",
        missing.join("\n  ")
    );
}
