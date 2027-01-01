use std::collections::{BTreeMap, BTreeSet};

use crate::instance::ClassId;
use crate::reflection::ReflectionRegistry;
use crate::scripting::api_dump::astra_types::astra_type;
use crate::scripting::api_dump::build::{dump, fold_probed, merge_member, probe_every_type};
use crate::scripting::api_dump::instance_attribution::{
    instance_index_fallback_members, leading_identifier, registering_bodies, scan_instance_surface,
    shadowed_instance_methods, shadowed_instance_properties, shadowed_part_properties,
};
use crate::scripting::api_dump::parameter_names::scan_parameter_names;
use crate::scripting::api_dump::probe::{ProbedKind, probe};
use crate::scripting::api_dump::service_attribution::{
    scan_data_type_index_fallback, scan_service_surface,
};
use crate::scripting::api_dump::source_scan::{fn_body, guard_helpers, registrations};
use crate::scripting::api_dump::sources::{
    INSTANCE_FIELD_SOURCES, INSTANCE_HELPER_SOURCES, INSTANCE_IGNORED_GUARDS,
    INSTANCE_INDEX_FALLBACK, INSTANCE_RECEIVER_GUARDS, SERVICE_SOURCES,
    SHADOWED_INSTANCE_PROPERTIES, SHADOWED_PART_PROPERTIES, SHARED_SERVICE_ROOT, SOURCES,
    TREE_INSTANCE_FAMILIES,
};
#[cfg(all(
    feature = "terrain",
    feature = "physics",
    feature = "foliage",
    feature = "ui",
    feature = "navigation"
))]
use crate::scripting::api_dump::types::ApiSurface;
use crate::scripting::api_dump::types::{
    ApiAttribution, ApiClass, ApiMember, ApiMemberKind, ApiSource, serialize_surface,
};
use crate::scripting::host::setup;
use crate::scripting::signals::LuaConnection;
use crate::scripting::values::spatial::documented::LuaVec3;

#[test]
#[cfg(all(
    feature = "terrain",
    feature = "physics",
    feature = "foliage",
    feature = "ui",
    feature = "navigation"
))]
fn api_dump_is_current() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../game-core/astra-api.json");
    let committed = std::fs::read_to_string(path).unwrap_or_default();
    let generated = serialize_surface(&dump().expect("dump")).expect("serialize");

    if committed == generated {
        return;
    }

    let previous: Option<ApiSurface> = serde_json::from_str(&committed).ok();
    let current: ApiSurface = serde_json::from_str(&generated).expect("reparse");
    let mut delta = String::new();

    match previous {
        None => delta.push_str("  the committed file is missing or unreadable\n"),
        Some(previous) => {
            for line in surface_delta(&previous, &current) {
                delta.push_str(&format!("  {line}\n"));
            }
            if delta.is_empty() {
                delta.push_str("  metadata only (generator version, formatting)\n");
            }
        }
    }

    panic!(
        "astra-api.json is out of date:\n{delta}\nRegenerate it:\n  \
             cargo run --example dump_astra_api\n"
    );
}

#[cfg(feature = "navigation")]
#[test]
fn userdata_types_are_probed() {
    let mut implemented: BTreeSet<String> = BTreeSet::new();
    for source in SOURCES {
        for found in impl_userdata_types(source.text) {
            implemented.insert(found);
        }
    }
    for found in impl_userdata_types(SHARED_SERVICE_ROOT) {
        implemented.insert(found);
    }

    let probed: BTreeSet<String> = probe_every_type().keys().map(|k| (*k).to_owned()).collect();

    let unprobed: Vec<&String> = implemented.difference(&probed).collect();
    assert!(
        unprobed.is_empty(),
        "these types implement UserData but are not in probe_every_type!, so nothing \
             documents them: {unprobed:?}"
    );

    let missing: Vec<&String> = probed.difference(&implemented).collect();
    assert!(
        missing.is_empty(),
        "these types are probed but no scanned source implements UserData for them — \
             either the type was deleted or its file is missing from SOURCES: {missing:?}"
    );
}

#[test]
fn sources_declare_types() {
    for source in SOURCES {
        let found = impl_userdata_types(source.text);
        for declared in source.types {
            assert!(
                found.contains(*declared),
                "{} declares {declared} but does not implement UserData for it",
                source.path
            );
        }
        for actual in &found {
            assert!(
                source.types.contains(&actual.as_str()),
                "{} implements UserData for {actual} but does not declare it in SOURCES",
                source.path
            );
        }
    }
}

#[test]
fn service_registrars_have_unique_names() {
    let texts: Vec<&str> = SERVICE_SOURCES.iter().map(|source| source.text).collect();
    let helpers = guard_helpers(&texts);
    let mut claims: BTreeMap<(String, bool), Vec<&'static str>> = BTreeMap::new();

    for source in SERVICE_SOURCES {
        let Some(function) = source.function else {
            continue;
        };
        let Some(body) = fn_body(source.text, function) else {
            continue;
        };
        for registration in registrations(body) {
            let is_field = registration.kind.starts_with("add_field");
            for name in &registration.names {
                let owners = claims.entry((name.clone(), is_field)).or_default();
                if !owners.contains(&function) {
                    owners.push(function);
                }
            }
        }
    }

    let collisions: Vec<String> = claims
        .iter()
        .filter(|(_, owners)| owners.len() > 1)
        .map(|((name, is_field), owners)| {
            format!(
                "{name} ({}) is registered by {}",
                if *is_field { "field" } else { "method" },
                owners.join(" and ")
            )
        })
        .collect();
    assert!(
        collisions.is_empty(),
        "only the last registration of a name answers; rename one of these:\n{}",
        collisions.join("\n")
    );
    let _ = &helpers;
}

#[test]
fn instance_registrars_have_unique_methods() {
    let collisions = shadowed_instance_methods();
    assert!(
        collisions.is_empty(),
        "only the last registration of a name answers; rename one of each pair:\n{}",
        collisions
            .iter()
            .map(|(name, owners)| format!("{name} is registered by {}", owners.join(" and ")))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn service_guard_scan_matches_bindings() {
    let surface = scan_service_surface();

    let universal: Vec<&String> = surface
        .attribution
        .iter()
        .filter(|(_, services)| services.is_empty())
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        universal,
        [
            "ClassName",
            "FindFirstChild",
            "GetChildren",
            "GetDescendants",
            "IsA",
            "Name"
        ]
        .iter()
        .collect::<Vec<_>>(),
        "exactly six shared members are available on every service; anything else here \
             means a guard was not parsed. `WaitForChild` is not among them: it yields, so \
             it is a Lua closure the `__index` fallback hands out, and it reaches every \
             service by inheriting from `Instance`."
    );

    assert_eq!(
        surface
            .services_for("GetTextSize")
            .map(|s| s.iter().collect::<Vec<_>>()),
        Some(vec![&"Text".to_owned()])
    );
    assert_eq!(
        surface
            .services_for("Create")
            .map(|s| s.iter().collect::<Vec<_>>()),
        Some(vec![&"Tweens".to_owned()])
    );
    assert_eq!(
        surface
            .services_for("QualityLevel")
            .map(|s| s.iter().collect::<Vec<_>>()),
        Some(vec![&"Graphics".to_owned()])
    );

    for (member, classes) in &surface.attribution {
        for class in classes {
            assert!(
                ClassId::from_name(class).is_some(),
                "{member} is attributed to {class:?}, which is not a class"
            );
        }
    }
    for (class, members) in &surface.dynamic {
        assert!(
            ClassId::from_name(class).is_some(),
            "the __index fallback attributes {members:?} to {class:?}, not a class"
        );
        assert!(
            !members.contains(class),
            "{class} lists itself as one of its own members"
        );
    }
}

#[test]
#[cfg(all(
    feature = "terrain",
    feature = "physics",
    feature = "foliage",
    feature = "ui",
    feature = "navigation"
))]
fn instance_guard_scan_matches_bindings() {
    let registry = ReflectionRegistry::standard();
    let instances = scan_instance_surface(registry);

    let universal: Vec<&str> = instances
        .attribution
        .iter()
        .filter(|(_, classes)| classes.contains("Instance"))
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(
        universal,
        [
            "AddTag",
            "AncestryChanged",
            "Archivable",
            "AttributeChanged",
            "Changed",
            "ChildAdded",
            "ChildRemoved",
            "ClassName",
            "ClearAllChildren",
            "ClearTags",
            "Clone",
            "DescendantAdded",
            "DescendantRemoving",
            "Destroy",
            "Destroying",
            "FindFirstAncestor",
            "FindFirstAncestorOfClass",
            "FindFirstAncestorWhichIsA",
            "FindFirstChild",
            "FindFirstChildOfClass",
            "FindFirstChildWhichIsA",
            "FindFirstDescendant",
            "GetAttribute",
            "GetAttributeChangedSignal",
            "GetAttributes",
            "GetChildren",
            "GetDebugId",
            "GetDescendants",
            "GetFullName",
            "GetPropertyChangedSignal",
            "GetTags",
            "HasTag",
            "IsA",
            "IsAncestorOf",
            "IsDescendantOf",
            "IsDestroyed",
            "Name",
            "Parent",
            "RemoveTag",
            "SetAttribute",
        ],
        "these are the members every instance has; a new name here means a guard stopped \
             parsing and a class-specific member is now on `Instance`'s page"
    );

    for method in ["BreakJoints", "MakeJoints", "MoveTo"] {
        assert!(
            instances
                .classes_for(method)
                .is_none_or(|classes| !classes.contains("Instance")),
            "{method} is not a universal member and must not be filed on Instance"
        );
    }

    for (member, expected) in [
        ("Asset", "Sound"),
        ("DefaultBlendTime", "Camera"),
        ("GetValue", "StatsItem"),
        ("AbsolutePosition", "Frame"),
    ] {
        let classes = instances
            .classes_for(member)
            .unwrap_or_else(|| panic!("{member} is attributed to nothing"));
        assert!(
            classes.contains(expected),
            "{member} should be valid on {expected}, got {classes:?}"
        );
        assert!(
            !classes.contains("Instance"),
            "{member} is class-specific but landed on Instance too: {classes:?}"
        );
    }

    for (member, classes) in &instances.attribution {
        for class in classes {
            assert!(
                class == "Instance" || ClassId::from_name(class).is_some(),
                "{member} is attributed to {class:?}, which is not a class"
            );
        }
    }
}

#[test]
fn instance_guard_variants_resolve() {
    let registry = ReflectionRegistry::standard();
    let instances = scan_instance_surface(registry);

    let mut unresolved: BTreeSet<String> = BTreeSet::new();
    for (body, _) in registering_bodies() {
        let mut from = 0usize;
        while let Some(hit) = body[from..].find("InstanceComponent::") {
            let after = from + hit + "InstanceComponent::".len();
            from = after;
            let name = leading_identifier(&body[after..]);
            if name.is_empty() || name == "None" {
                continue;
            }
            if !instances.component_classes.contains_key(&name) {
                unresolved.insert(name);
            }
        }
    }

    assert!(
        unresolved.is_empty(),
        "guards name component variants no class is created with: {unresolved:?} — either \
             the variant was renamed or no class carries it any more"
    );
}

#[test]
fn instance_guard_helpers_are_classified() {
    let bodies: Vec<&str> = registering_bodies()
        .into_iter()
        .map(|(body, _)| body)
        .collect();

    let mut unclassified: BTreeSet<String> = BTreeSet::new();
    for text in INSTANCE_HELPER_SOURCES {
        let mut from = 0usize;
        while let Some(hit) = text[from..].find("fn ") {
            let after = from + hit + "fn ".len();
            from = after;
            let name = leading_identifier(&text[after..]);
            if name.is_empty() {
                continue;
            }
            if INSTANCE_RECEIVER_GUARDS.contains(&name.as_str())
                || INSTANCE_IGNORED_GUARDS
                    .iter()
                    .any(|(known, _)| *known == name)
            {
                continue;
            }
            let Some(body) = fn_body(text, &name) else {
                continue;
            };
            if !body.contains("InstanceComponent::") && !body.contains("ClassId::") {
                continue;
            }
            let call = format!("{name}(");
            if bodies.iter().any(|registering| registering.contains(&call)) {
                unclassified.insert(name);
            }
        }
    }

    assert!(
        unclassified.is_empty(),
        "these helpers name a class and are called from a registration, but are on neither \
             INSTANCE_RECEIVER_GUARDS nor INSTANCE_IGNORED_GUARDS: {unclassified:?} — decide \
             whether each guards the receiver or inspects an argument and list it"
    );
}

#[test]
fn index_fallback_members_recovered() {
    let surface = scan_service_surface();
    assert!(
        surface
            .dynamic
            .get("Http")
            .is_some_and(|http| http.contains("Request")),
        "Http:Request was not recovered"
    );
    assert!(
        surface
            .dynamic
            .get("Assets")
            .is_some_and(|assets| assets.contains("Preload")),
        "Assets:Preload was not recovered"
    );
    assert!(
        surface
            .dynamic
            .get("Http")
            .is_some_and(|http| http.contains("Stream") && http.contains("WebSocket")),
        "Http:Stream and WebSocket were not recovered"
    );
}

#[test]
fn data_type_index_fallback_members_recovered() {
    let source = SOURCES
        .iter()
        .find(|source| source.types.contains(&"LuaStore"))
        .expect("the store's source is declared");
    let members = scan_data_type_index_fallback(source.text, "LuaStore");
    assert_eq!(
        members.iter().map(String::as_str).collect::<Vec<_>>(),
        ["Delete", "Get", "Increment", "Set", "Update"],
    );
}

#[test]
fn probed_signatures_render() {
    let names = scan_parameter_names();
    let members = fold_probed("LuaVec3", &probe::<LuaVec3>(), &names).expect("render Vector3");

    let lerp = members
        .iter()
        .find(|m| m.name == "Lerp")
        .expect("Vector3:Lerp");
    assert_eq!(lerp.returns.as_deref(), Some("Vector3"));
    assert_eq!(
        lerp.parameters.as_ref().map(|params| params
            .iter()
            .map(|p| format!("{}: {}", p.name.clone().unwrap_or_default(), p.r#type))
            .collect::<Vec<_>>()),
        Some(vec!["other: Vector3".to_owned(), "t: number".to_owned()]),
        "parameter names come from the closure's argument pattern, types from its bound"
    );

    let magnitude = members
        .iter()
        .find(|m| m.name == "Magnitude")
        .expect("Magnitude");
    assert_eq!(magnitude.value_type.as_deref(), Some("number"));
    assert!(magnitude.read_only, "a getter with no setter is read-only");
}

#[test]
fn vector3_documented_members_are_served() {
    let lua = mlua::Lua::new();
    setup::install_pure_value_constructors(&lua, &lua.globals()).expect("install");
    let served = lua
        .load("return function(name) return Vector3.new(1, 2, 3)[name] ~= nil end")
        .eval::<mlua::Function>()
        .expect("probe");
    let mut checked = 0;
    for member in probe::<LuaVec3>() {
        if matches!(member.kind, ProbedKind::Meta | ProbedKind::MetaField) {
            continue;
        }
        assert!(
            served.call::<bool>(member.name.as_str()).expect("index"),
            "Vector3.{} is documented and not served",
            member.name
        );
        checked += 1;
    }
    assert!(checked >= 8, "only {checked} members probed");
}

#[test]
fn contract_has_no_rust_type_names() {
    let surface = dump().expect("dump");
    let mut leaked: Vec<String> = Vec::new();

    let mut check = |context: &str, rendered: Option<&str>| {
        if let Some(text) = rendered
            && text.contains("Lua")
            && !text.contains("LuaSourceContainer")
        {
            leaked.push(format!("{context}: {text}"));
        }
    };

    for class in &surface.classes {
        for member in &class.members {
            check(
                &format!("{}.{}", class.name, member.name),
                member.value_type.as_deref(),
            );
            check(
                &format!("{}.{}", class.name, member.name),
                member.returns.as_deref(),
            );
            for parameter in member.parameters.iter().flatten() {
                check(
                    &format!("{}.{}", class.name, member.name),
                    Some(&parameter.r#type),
                );
            }
        }
    }
    for data_type in &surface.data_types {
        for member in data_type.members.iter().chain(&data_type.constructors) {
            check(
                &format!("{}.{}", data_type.name, member.name),
                member.value_type.as_deref(),
            );
            check(
                &format!("{}.{}", data_type.name, member.name),
                member.returns.as_deref(),
            );
            for parameter in member.parameters.iter().flatten() {
                check(
                    &format!("{}.{}", data_type.name, member.name),
                    Some(&parameter.r#type),
                );
            }
        }
    }

    assert!(
        leaked.is_empty(),
        "Rust type names reached the contract: {leaked:?}"
    );
}

#[test]
fn events_use_asterune_signal_names() {
    let surface = dump().expect("dump");
    let rendered = serialize_surface(&surface).expect("serialize");
    assert!(rendered.contains("AstScriptSignal"));
    assert_eq!(
        astra_type(std::any::type_name::<LuaConnection>()).unwrap(),
        "AstScriptConnection"
    );
}

#[test]
fn classes_reach_instance() {
    let surface = dump().expect("dump");
    let by_name: BTreeMap<&str, &ApiClass> = surface
        .classes
        .iter()
        .map(|class| (class.name.as_str(), class))
        .collect();

    for class in &surface.classes {
        let mut current = class;
        let mut depth = 0;
        while let Some(parent) = current.superclass.as_deref() {
            current = by_name.get(parent).unwrap_or_else(|| {
                panic!(
                    "{}'s superclass {parent} is not in the contract",
                    class.name
                )
            });
            depth += 1;
            assert!(
                depth < 32,
                "{}'s superclass chain does not terminate",
                class.name
            );
        }
        assert_eq!(
            current.name, "Instance",
            "{}'s chain ends at {} rather than Instance",
            class.name, current.name
        );
    }
}

#[test]
fn member_names_unique_per_entity() {
    let surface = dump().expect("dump");

    for (entity, members) in surface
        .classes
        .iter()
        .map(|class| (format!("class {}", class.name), class.members.as_slice()))
        .chain(surface.data_types.iter().flat_map(|data_type| {
            [
                (
                    format!("data type {} constructors", data_type.name),
                    data_type.constructors.as_slice(),
                ),
                (
                    format!("data type {} members", data_type.name),
                    data_type.members.as_slice(),
                ),
            ]
        }))
    {
        let mut names = BTreeSet::new();
        let duplicates: Vec<&str> = members
            .iter()
            .filter_map(|member| {
                (!names.insert(member.name.as_str())).then_some(member.name.as_str())
            })
            .collect();
        assert!(
            duplicates.is_empty(),
            "{entity} emits duplicate member names: {duplicates:?}"
        );
    }
}

#[test]
fn reflection_types_take_precedence() {
    let mut reflected = ApiMember::bare("Material", ApiMemberKind::Property, ApiSource::Reflection);
    reflected.value_type = Some("Enum.Material".to_owned());
    reflected.attribution = Some(ApiAttribution::Reflection);
    let mut members = vec![reflected];

    for generic in ["EnumItem", "any"] {
        let mut probe = ApiMember::bare("Material", ApiMemberKind::Property, ApiSource::Probe);
        probe.value_type = Some(generic.to_owned());
        merge_member(&mut members, probe);
        assert_eq!(members[0].value_type.as_deref(), Some("Enum.Material"));
    }
}

#[test]
fn class_member_attribution() {
    let surface = dump().expect("dump");
    let member = |class: &str, name: &str| {
        surface
            .classes
            .iter()
            .find(|item| item.name == class)
            .and_then(|item| item.members.iter().find(|item| item.name == name))
            .unwrap_or_else(|| panic!("{class}.{name}"))
            .attribution
    };

    assert_eq!(
        member("Object", "Transform"),
        Some(ApiAttribution::Reflection)
    );
    assert_eq!(
        member("Instance", "Destroy"),
        Some(ApiAttribution::Universal)
    );
}

fn impl_userdata_types(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for needle in ["impl UserData for ", "register_userdata_type::<"] {
        let mut at = 0;
        while let Some(offset) = text[at..].find(needle) {
            let start = at + offset + needle.len();
            let name: String = text[start..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                found.insert(name);
            }
            at = start;
        }
    }
    found
}

#[cfg(all(
    feature = "terrain",
    feature = "physics",
    feature = "foliage",
    feature = "ui",
    feature = "navigation"
))]
fn surface_delta(previous: &ApiSurface, current: &ApiSurface) -> Vec<String> {
    let mut lines = Vec::new();

    if previous.schema != current.schema {
        lines.push(format!("schema {} → {}", previous.schema, current.schema));
    }

    let member_names = |surface: &ApiSurface| -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        for class in &surface.classes {
            for member in &class.members {
                names.insert(format!("{}.{}", class.name, member.name));
            }
        }
        for data_type in &surface.data_types {
            for member in data_type.members.iter().chain(&data_type.constructors) {
                names.insert(format!("{}.{}", data_type.name, member.name));
            }
        }
        names
    };

    let before = member_names(previous);
    let after = member_names(current);

    let mut report = |label: &str, set: Vec<&String>| {
        if set.is_empty() {
            return;
        }
        let sample: Vec<&str> = set.iter().take(12).map(|s| s.as_str()).collect();
        let suffix = if set.len() > sample.len() {
            format!(" (+{} more)", set.len() - sample.len())
        } else {
            String::new()
        };
        lines.push(format!(
            "{label} {}: {}{suffix}",
            set.len(),
            sample.join(", ")
        ));
    };

    report("added", after.difference(&before).collect());
    report("removed", before.difference(&after).collect());

    for (label, was, is) in [
        ("classes", previous.classes.len(), current.classes.len()),
        (
            "data types",
            previous.data_types.len(),
            current.data_types.len(),
        ),
        ("enums", previous.enums.len(), current.enums.len()),
        ("globals", previous.globals.len(), current.globals.len()),
    ] {
        if was != is {
            lines.push(format!("{label} {was} → {is}"));
        }
    }

    lines
}

#[test]
fn instance_index_fallback_declared() {
    let served = instance_index_fallback_members();
    let declared: BTreeSet<String> = INSTANCE_INDEX_FALLBACK
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect();
    assert_eq!(
        served, declared,
        "every member the instance __index fallback hands out needs a line in \
             INSTANCE_INDEX_FALLBACK, or it is missing from the reference"
    );
}

#[test]
fn shared_property_names_declared() {
    let shadowed = shadowed_instance_properties();
    let declared: BTreeMap<&str, &str> = SHADOWED_INSTANCE_PROPERTIES.iter().copied().collect();

    let undeclared: Vec<&String> = shadowed
        .keys()
        .filter(|name| !declared.contains_key(name.as_str()))
        .collect();
    assert!(
        undeclared.is_empty(),
        "these property names are registered twice, so only the last registration is \
             reachable: {undeclared:?}. Make the winning one handle both cases, then add it \
             to SHADOWED_INSTANCE_PROPERTIES."
    );

    for (name, expected) in &declared {
        let Some(claims) = shadowed.get(*name) else {
            panic!(
                "'{name}' is declared as shadowed but only one body registers it now — \
                     remove the line"
            );
        };
        assert_eq!(
            claims.last().copied(),
            Some(*expected),
            "'{name}' is won by {:?}, not by {expected}",
            claims.last()
        );
    }
}

#[test]
fn shared_part_property_names_declared() {
    let shadowed = shadowed_part_properties();
    let declared: BTreeMap<&str, &str> = SHADOWED_PART_PROPERTIES.iter().copied().collect();

    let undeclared: Vec<&String> = shadowed
        .keys()
        .filter(|name| !declared.contains_key(name.as_str()))
        .collect();
    assert!(
        undeclared.is_empty(),
        "these part property names are registered twice, so only the last registration \
             is reachable: {undeclared:?}. Make the winning one handle both cases, then add \
             it to SHADOWED_PART_PROPERTIES."
    );

    for (name, expected) in &declared {
        let Some(claims) = shadowed.get(*name) else {
            panic!(
                "'{name}' is declared as shadowed but only one body registers it now — \
                     remove the line"
            );
        };
        assert_eq!(
            claims.last().copied(),
            Some(*expected),
            "'{name}' is won by {:?}, not by {expected}",
            claims.last()
        );
    }
}

#[test]
fn service_registrars_scanned() {
    use std::collections::BTreeSet;

    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src/scripting"));
    let mut found: BTreeSet<(String, String)> = BTreeSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("scripting sources are readable") {
            let path = entry.expect("readable entry").path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("source file is utf-8");
            for line in text.lines() {
                let trimmed = line.trim();
                if !trimmed.contains("<LuaServiceObject>>") {
                    continue;
                }
                let Some(after) = trimmed.split("fn ").nth(1) else {
                    continue;
                };
                let name: String = after
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if name == "add_service_methods" || name == "register" {
                    continue;
                }
                let file = path
                    .file_name()
                    .and_then(|f| f.to_str())
                    .expect("file name")
                    .to_owned();
                found.insert((file, name));
            }
        }
    }

    let declared: BTreeSet<(String, String)> = SERVICE_SOURCES
        .iter()
        .filter_map(|source| {
            let file = source.path.rsplit('/').next()?.to_owned();
            Some((file, source.function?.to_owned()))
        })
        .collect();

    let unscanned: Vec<_> = found.difference(&declared).collect();
    assert!(
        unscanned.is_empty(),
        "these functions register members on LuaServiceObject but are not in \
             SERVICE_SOURCES, so their class guards are invisible and their members \
             will be filed on every service: {unscanned:?}"
    );
}

#[test]
fn tree_instance_registrars_scanned() {
    use std::collections::BTreeSet;

    const EXCUSED: &[&str] = &[
        "add_constraint_base_fields",
        "add_part_link_fields",
        "add_constraint_class_fields",
        "add_constraint_tuning_fields",
        "register",
        "install_getters_erased",
        "install_setters_erased",
    ];

    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src/scripting"));
    let mut found: BTreeSet<String> = BTreeSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("scripting sources are readable") {
            let path = entry.expect("readable entry").path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("source file is utf-8");
            for line in text.lines() {
                let trimmed = line.trim();
                if !trimmed.contains("UserDataFields<LuaTreeInstance>>")
                    && !trimmed.contains("UserDataMethods<LuaTreeInstance>>")
                {
                    continue;
                }
                let Some(after) = trimmed.split("fn ").nth(1) else {
                    continue;
                };
                found.insert(
                    after
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect(),
                );
            }
        }
    }
    assert!(
        found.len() >= 8,
        "the signature scan found only {} registrars, which means it stopped \
             matching the code rather than that the code changed",
        found.len()
    );

    let families = TREE_INSTANCE_FAMILIES
        .iter()
        .flat_map(|text| {
            ["add_fields", "add_methods"]
                .into_iter()
                .filter(|registry| fn_body(text, registry).is_some())
        })
        .map(str::to_owned);
    let declared: BTreeSet<String> = INSTANCE_FIELD_SOURCES
        .iter()
        .map(|(_, function, _)| (*function).to_owned())
        .chain(EXCUSED.iter().map(|name| (*name).to_owned()))
        .chain(families)
        .collect();
    let unscanned: Vec<_> = found.difference(&declared).collect();
    assert!(
        unscanned.is_empty(),
        "these functions register members on LuaTreeInstance but are neither in \
             INSTANCE_FIELD_SOURCES nor excused, so an unguarded registration in \
             them is filed on Instance: {unscanned:?}"
    );
}

#[test]
#[cfg(all(
    feature = "terrain",
    feature = "physics",
    feature = "foliage",
    feature = "ui",
    feature = "navigation"
))]
fn every_signature_resolves_member_type() {
    let (_, stale) = super::build::dump_reporting().expect("dump");
    assert!(
        stale.is_empty(),
        "these lines of signatures.api type nothing (a member renamed, withdrawn, or a typo):\n{}",
        stale.join("\n")
    );
}

#[test]
#[cfg(all(
    feature = "terrain",
    feature = "physics",
    feature = "foliage",
    feature = "ui",
    feature = "navigation"
))]
fn untyped_members_stay_under_budget() {
    const BUDGET: usize = UNTYPED_BUDGET;
    let surface = dump().expect("dump");
    let untyped = super::signatures::untyped(&surface.classes, &surface.data_types);
    assert!(
        untyped.len() <= BUDGET,
        "{} untyped members, over the budget of {BUDGET}; new ones:\n{}",
        untyped.len(),
        untyped.join("\n")
    );
    assert!(
        untyped.len() + 25 > BUDGET,
        "{} untyped members, well under the budget of {BUDGET}: lower it so it holds",
        untyped.len()
    );
}

#[cfg(all(
    feature = "terrain",
    feature = "physics",
    feature = "foliage",
    feature = "ui",
    feature = "navigation"
))]
const UNTYPED_BUDGET: usize = 20;

#[test]
fn reference_classes_come_from_signatures_through_inheritance() {
    use super::signatures::reference_class;
    assert_eq!(reference_class("Beam", "Attachment0"), Some("Object"));
    assert_eq!(
        reference_class("HingeConstraint", "Attachment1"),
        Some("Object")
    );
    assert_eq!(reference_class("Motor6D", "Object0"), Some("Object"));
    assert_eq!(
        reference_class("MaterialVariant", "Shader"),
        Some("SurfaceShader")
    );
    assert_eq!(
        reference_class("ParticleEmitter", "Shader"),
        Some("ParticleOperator")
    );
    assert_eq!(
        reference_class("ParticleEmitter", "SubEmitter"),
        Some("ParticleEmitter")
    );
    assert_eq!(reference_class("Object", "Name"), None);
}

#[test]
fn components_are_data_types_with_own_members() {
    let surface = dump().expect("dump");
    let data_type = |name: &str| {
        surface
            .data_types
            .iter()
            .find(|item| item.name == name)
            .unwrap_or_else(|| panic!("{name} is a data type"))
    };
    let member = |owner: &str, name: &str| {
        data_type(owner)
            .members
            .iter()
            .find(|member| member.name == name)
            .cloned()
    };
    assert_eq!(
        member("Geometry", "Size")
            .and_then(|m| m.value_type)
            .as_deref(),
        Some("Vector3")
    );
    assert_eq!(
        member("Renderable", "Material")
            .and_then(|m| m.value_type)
            .as_deref(),
        Some("Enum.Material")
    );
    assert!(member("Collider", "Friction").is_some_and(|m| !m.read_only));
    assert!(member("RigidBody", "CenterOfMass").is_some_and(|m| m.read_only));
    assert!(member("RigidBody", "ApplyImpulse").is_some());
    assert!(
        member("Geometry", "ApplyImpulse").is_none(),
        "a body's method only"
    );
    assert!(member("Collider", "GetPropertyChangedSignal").is_some());
    for kind in crate::instance::object::ComponentKind::ALL {
        assert!(member(kind.name(), "Object").is_some(), "{}", kind.name());
    }

    let handle = crate::scripting::api_dump::probe::probe_with::<
        crate::scripting::objects::builtin::LuaBuiltinHandle,
    >(
        <crate::scripting::objects::builtin::LuaBuiltinHandle as mlua::UserData>::add_fields,
        <crate::scripting::objects::builtin::LuaBuiltinHandle as mlua::UserData>::add_methods,
    );
    for &(_, name, _, _) in crate::scripting::objects::builtin::METHODS {
        assert!(
            handle.iter().any(|registered| registered.name == name),
            "{name} is listed but no handle answers it"
        );
    }
    for registered in &handle {
        if matches!(registered.kind, ProbedKind::Method) {
            assert!(
                crate::scripting::objects::builtin::METHODS
                    .iter()
                    .any(|(_, name, _, _)| *name == registered.name),
                "{} is answered but not listed in METHODS",
                registered.name
            );
        }
    }
}
