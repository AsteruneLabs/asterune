use std::collections::{BTreeMap, BTreeSet};

use crate::api;
use crate::instance::{COMPONENT_DATA_TYPES, InstanceComponent};
use crate::reflection::ReflectionRegistry;
#[cfg(test)]
use crate::scripting::api_dump::source_scan::impl_body;
use crate::scripting::api_dump::source_scan::{balanced, fn_body, registrations};
use crate::scripting::api_dump::sources::{
    INSTANCE_FIELD_SOURCES, INSTANCE_HELPER_SOURCES, INSTANCE_RECEIVER_GUARDS,
    INSTANCE_UNIVERSAL_SOURCES, SOURCES, registry_bodies,
};
use crate::world::World;

#[derive(Debug, Default)]
pub struct InstanceSurface {
    pub attribution: BTreeMap<String, BTreeSet<String>>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub component_classes: BTreeMap<String, BTreeSet<String>>,
    pub universal: BTreeSet<String>,
    pub read_only: Vec<(String, &'static str)>,
}

impl InstanceSurface {
    pub fn classes_for(&self, member: &str) -> Option<&BTreeSet<String>> {
        self.attribution.get(member).filter(|set| !set.is_empty())
    }

    pub fn read_only_on(&self, member: &str, class: &str) -> bool {
        let Some(class) = crate::instance::ClassId::from_name(class) else {
            return false;
        };
        self.read_only
            .iter()
            .any(|(name, scope)| name == member && class.is_a(scope))
    }
}

fn component_classes(_registry: &ReflectionRegistry) -> BTreeMap<String, BTreeSet<String>> {
    let mut classes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut world = World::new();

    for spec in api::classes() {
        let Some(class) = spec.id() else { continue };
        let Some(id) = world.create_instance(class) else {
            continue;
        };
        let Some(node) = world.node(id) else {
            continue;
        };
        classes
            .entry(variant_name(&node.component))
            .or_default()
            .insert(spec.name().to_owned());
    }

    for node in world.instances().iter() {
        if matches!(node.component, InstanceComponent::None) {
            continue;
        }
        classes
            .entry(variant_name(&node.component))
            .or_default()
            .insert(node.class.name().to_owned());
    }

    classes
}

fn variant_name(component: &InstanceComponent) -> String {
    let rendered = format!("{component:?}");
    let end = rendered
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(rendered.len());
    rendered[..end].to_owned()
}

fn guarded_classes(
    extent: &str,
    component_classes: &BTreeMap<String, BTreeSet<String>>,
) -> BTreeSet<String> {
    let mut classes = BTreeSet::new();

    for needle in [
        "InstanceComponent::",
        "ClassId::",
        "component::<",
        "component_mut::<",
        "require::<",
        "edit::<",
        "try_component::<",
        "try_edit::<",
    ] {
        let mut from = 0usize;
        while let Some(hit) = extent[from..].find(needle) {
            let after = from + hit + needle.len();
            from = after;
            let name = leading_identifier(&extent[after..]);
            if name.is_empty() {
                continue;
            }
            let variant = match needle {
                "InstanceComponent::" => Some(name.as_str()),
                "ClassId::" => {
                    classes.insert(name);
                    continue;
                }
                _ => COMPONENT_DATA_TYPES
                    .iter()
                    .find(|(type_name, _)| *type_name == name)
                    .map(|(_, variant)| *variant),
            };
            if let Some(named) = variant.and_then(|variant| component_classes.get(variant)) {
                classes.extend(named.iter().cloned());
            }
        }
    }

    classes
}

fn split_by_name(extent: &str) -> (String, BTreeMap<String, String>) {
    let mut shared = String::new();
    let mut per_name: BTreeMap<String, String> = BTreeMap::new();
    let mut rest = extent;

    while let Some(hit) = rest.find("if name") {
        let before = &rest[..hit];
        let after = &rest[hit..];
        let Some(condition) = after.find('{') else {
            break;
        };
        let head = &after[..condition];
        let Some(literal) = name_literal(head) else {
            shared.push_str(before);
            shared.push_str(&after[..condition + 1]);
            rest = &after[condition + 1..];
            continue;
        };
        let Some(end) = balanced(after, condition, b'{', b'}') else {
            break;
        };
        shared.push_str(before);
        per_name.entry(literal).or_default().push_str(&after[..end]);
        rest = &after[end..];
    }
    shared.push_str(rest);
    (shared, per_name)
}

fn name_literal(condition: &str) -> Option<String> {
    let compare = condition.find("==")?;
    let after = condition[compare + 2..].trim_start();
    let literal = after.strip_prefix('"')?;
    let end = literal.find('"')?;
    Some(literal[..end].to_owned())
}

pub(super) fn leading_identifier(input: &str) -> String {
    let end = input
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(input.len());
    input[..end].to_owned()
}

pub(super) fn registering_bodies() -> Vec<(&'static str, Option<&'static str>)> {
    let mut bodies = Vec::new();

    for source in SOURCES {
        if !source.types.contains(&"LuaTreeInstance") {
            continue;
        }
        for registry in ["add_fields", "add_methods"] {
            bodies.extend(
                registry_bodies(source, "LuaTreeInstance", registry)
                    .into_iter()
                    .map(|body| (body, None)),
            );
        }
    }

    for (text, function, default) in INSTANCE_FIELD_SOURCES {
        if let Some(body) = fn_body(text, function) {
            bodies.push((body, Some(*default)));
        }
    }

    for (text, function) in INSTANCE_UNIVERSAL_SOURCES {
        if let Some(body) = fn_body(text, function) {
            bodies.push((body, None));
        }
    }

    bodies
}

fn universal_family_members() -> impl Iterator<Item = String> {
    crate::world_api::FAMILIES
        .iter()
        .filter(|family| family.class == "Instance")
        .flat_map(|family| family.members.iter())
        .map(|member| member.astra.to_owned())
}

fn universal_registrations() -> BTreeSet<String> {
    let mut names: BTreeSet<String> = universal_family_members().collect();
    for (text, function) in INSTANCE_UNIVERSAL_SOURCES {
        let Some(body) = fn_body(text, function) else {
            continue;
        };
        for registration in registrations(body) {
            names.extend(registration.names.iter().cloned());
        }
    }
    names
}

pub fn receiver_guard_classes(
    component_classes: &BTreeMap<String, BTreeSet<String>>,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut helpers = BTreeMap::new();

    for name in INSTANCE_RECEIVER_GUARDS {
        let classes = INSTANCE_HELPER_SOURCES
            .iter()
            .filter_map(|text| fn_body(text, name))
            .flat_map(|body| guarded_classes(body, component_classes))
            .collect::<BTreeSet<String>>();
        if !classes.is_empty() {
            helpers.insert((*name).to_owned(), classes);
        }
    }

    helpers
}

fn delegated_classes(
    extent: &str,
    helpers: &BTreeMap<String, BTreeSet<String>>,
) -> BTreeSet<String> {
    let mut classes = BTreeSet::new();
    for (helper, guarded) in helpers {
        if extent.contains(&format!("{helper}(")) {
            classes.extend(guarded.iter().cloned());
        }
    }
    classes
}

#[cfg(test)]
pub fn instance_index_fallback_members() -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for source in SOURCES {
        if !source.types.contains(&"LuaTreeInstance") {
            continue;
        }
        let Some(impl_body) = impl_body(source.text, "LuaTreeInstance") else {
            continue;
        };
        let Some(methods) = fn_body(impl_body, "add_methods") else {
            continue;
        };
        let Some(fallback) = registrations(methods)
            .into_iter()
            .find(|registration| registration.extent.contains("MetaMethod::Index"))
        else {
            continue;
        };
        let mut rest = fallback.extent;
        while let Some(open) = rest.find('"') {
            let after = &rest[open + 1..];
            let Some(end) = after.find('"') else { break };
            let literal = &after[..end];
            if literal.starts_with(|c: char| c.is_ascii_uppercase())
                && literal.chars().all(|c| c.is_ascii_alphanumeric())
            {
                names.insert(literal.to_owned());
            }
            rest = &after[end + 1..];
        }
    }
    names
}

#[cfg(test)]
fn shadowed_fields(
    bodies: Vec<(&'static str, &'static str)>,
) -> BTreeMap<String, Vec<&'static str>> {
    let mut claims: BTreeMap<(String, String), Vec<&'static str>> = BTreeMap::new();
    for (function, body) in bodies {
        for registration in registrations(body) {
            if !registration.kind.starts_with("add_field_method") {
                continue;
            }
            for name in &registration.names {
                claims
                    .entry((registration.kind.to_owned(), name.clone()))
                    .or_default()
                    .push(function);
            }
        }
    }
    claims.retain(|_, functions| functions.len() > 1);
    let mut by_name: BTreeMap<String, Vec<&'static str>> = BTreeMap::new();
    for ((_, name), functions) in claims {
        let entry = by_name.entry(name).or_default();
        for function in functions {
            if !entry.contains(&function) {
                entry.push(function);
            }
        }
    }
    by_name
}

#[cfg(test)]
pub fn shadowed_instance_properties() -> BTreeMap<String, Vec<&'static str>> {
    let bodies: Vec<(&'static str, &'static str)> = SOURCES
        .iter()
        .filter(|source| source.types.contains(&"LuaTreeInstance"))
        .flat_map(|source| {
            registry_bodies(source, "LuaTreeInstance", "add_fields")
                .into_iter()
                .map(|body| ("LuaTreeInstance::add_fields", body))
        })
        .chain(
            INSTANCE_UNIVERSAL_SOURCES
                .iter()
                .filter_map(|(text, function)| {
                    fn_body(text, function).map(|body| (*function, body))
                }),
        )
        .chain(
            INSTANCE_FIELD_SOURCES
                .iter()
                .filter_map(|(text, function, _)| {
                    fn_body(text, function).map(|body| (*function, body))
                }),
        )
        .collect();

    shadowed_fields(bodies)
}

#[cfg(test)]
pub fn shadowed_instance_methods() -> BTreeMap<String, Vec<&'static str>> {
    let bodies: Vec<(&'static str, &'static str)> = SOURCES
        .iter()
        .filter(|source| source.types.contains(&"LuaTreeInstance"))
        .flat_map(|source| {
            registry_bodies(source, "LuaTreeInstance", "add_methods")
                .into_iter()
                .map(|body| ("LuaTreeInstance::add_methods", body))
        })
        .chain(
            INSTANCE_UNIVERSAL_SOURCES
                .iter()
                .filter_map(|(text, function)| {
                    fn_body(text, function).map(|body| (*function, body))
                }),
        )
        .chain(
            INSTANCE_FIELD_SOURCES
                .iter()
                .filter_map(|(text, function, _)| {
                    fn_body(text, function).map(|body| (*function, body))
                }),
        )
        .collect();

    let mut claims: BTreeMap<String, Vec<&'static str>> = BTreeMap::new();
    for (function, body) in bodies {
        for registration in registrations(body) {
            if registration.kind != "add_method" {
                continue;
            }
            for name in &registration.names {
                let entry = claims.entry(name.clone()).or_default();
                if !entry.contains(&function) {
                    entry.push(function);
                }
            }
        }
    }
    claims.retain(|_, functions| functions.len() > 1);
    claims
}

#[cfg(test)]
pub fn shadowed_part_properties() -> BTreeMap<String, Vec<&'static str>> {
    let mut bodies: Vec<(&'static str, &'static str)> = Vec::new();
    for source in SOURCES {
        if !source.types.contains(&"LuaObject") {
            continue;
        }
        if let Some(impl_body) = impl_body(source.text, "LuaObject")
            && let Some(body) = fn_body(impl_body, "add_fields")
        {
            bodies.push(("LuaObject::add_fields", body));
        }
    }
    for (text, function, _) in INSTANCE_FIELD_SOURCES {
        if !text.contains("UserDataFields<LuaObject>") {
            continue;
        }
        if let Some(body) = fn_body(text, function) {
            bodies.push((*function, body));
        }
    }

    shadowed_fields(bodies)
}

pub fn scan_instance_surface(registry: &ReflectionRegistry) -> InstanceSurface {
    let component_classes = component_classes(registry);

    let mut attribution: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for descriptor in registry.classes() {
        for member in &descriptor.members {
            attribution
                .entry(member.name.to_owned())
                .or_default()
                .insert(descriptor.name.to_owned());
        }
    }

    for (name, scope) in crate::scripting::instances::tree_field_scopes()
        .into_iter()
        .chain(crate::scripting::instances::tree_method_scopes())
    {
        let classes = crate::instance::ClassId::ALL
            .iter()
            .filter(|class| class.is_a(scope))
            .map(|class| class.name().to_owned());
        attribution.entry(name).or_default().extend(classes);
    }

    let helpers = receiver_guard_classes(&component_classes);

    let mut guards: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    let mut universal: BTreeSet<String> = BTreeSet::new();
    let mut defaults: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for (body, default) in registering_bodies() {
        for registration in registrations(body) {
            if registration.names.is_empty() {
                continue;
            }
            let (shared, per_name) = split_by_name(registration.extent);
            let mut guarded = guarded_classes(&shared, &component_classes);
            guarded.extend(delegated_classes(&shared, &helpers));

            for name in &registration.names {
                if let Some(branch) = per_name.get(name) {
                    let mut own = guarded_classes(branch, &component_classes);
                    own.extend(delegated_classes(branch, &helpers));
                    guards.entry(name.clone()).or_default().extend(own);
                }
                guards
                    .entry(name.clone())
                    .or_default()
                    .extend(guarded.iter().cloned());
                match default {
                    None => {
                        universal.insert(name.clone());
                    }
                    Some(component) => {
                        defaults
                            .entry(name.clone())
                            .or_default()
                            .insert(component.to_owned());
                    }
                }
            }
        }
    }

    for name in universal_family_members() {
        universal.insert(name.clone());
        guards.entry(name).or_default();
    }

    for (name, guarded) in guards {
        if !guarded.is_empty() {
            attribution.entry(name).or_default().extend(guarded);
            continue;
        }

        let mut classes = BTreeSet::new();
        if !universal.contains(&name) {
            for component in defaults.get(&name).into_iter().flatten() {
                if let Some(named) = component_classes.get(component) {
                    classes.extend(named.iter().cloned());
                }
            }
        }
        if classes.is_empty() {
            classes.insert("Instance".to_owned());
        }
        attribution.entry(name).or_default().extend(classes);
    }

    InstanceSurface {
        attribution,
        component_classes,
        universal: universal_registrations(),
        read_only: crate::scripting::instances::tree_field_read_only_scopes(),
    }
}
