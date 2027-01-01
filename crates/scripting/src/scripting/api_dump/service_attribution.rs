use std::collections::{BTreeMap, BTreeSet};

use crate::scripting::api_dump::source_scan::{
    balanced, class_guards, closure_parameter_names, fn_body, guard_helpers, impl_body,
    registrations,
};
use crate::scripting::api_dump::sources::SERVICE_SOURCES;

#[derive(Debug, Default)]
pub struct ServiceSurface {
    pub attribution: BTreeMap<String, BTreeSet<String>>,
    pub dynamic: BTreeMap<String, BTreeSet<String>>,
    pub parameter_names: BTreeMap<String, Vec<String>>,
}

impl ServiceSurface {
    pub fn services_for(&self, member: &str) -> Option<&BTreeSet<String>> {
        self.attribution.get(member).filter(|set| !set.is_empty())
    }
}

pub fn scan_service_surface() -> ServiceSurface {
    let texts: Vec<&str> = SERVICE_SOURCES.iter().map(|source| source.text).collect();
    let helpers = guard_helpers(&texts);

    let mut surface = ServiceSurface::default();

    for source in SERVICE_SOURCES {
        let bodies: Vec<&str> = match source.function {
            Some(function) => fn_body(source.text, function).into_iter().collect(),
            None => {
                let Some(impl_body) = impl_body(source.text, "LuaServiceObject") else {
                    continue;
                };
                ["add_fields", "add_methods"]
                    .iter()
                    .filter_map(|name| fn_body(impl_body, name))
                    .collect()
            }
        };

        for body in bodies {
            for registration in registrations(body) {
                let classes = class_guards(registration.extent, &helpers);
                if registration.names.is_empty() {
                    continue;
                }
                for name in &registration.names {
                    surface
                        .attribution
                        .entry(name.clone())
                        .or_default()
                        .extend(classes.iter().cloned());
                    if let Some(parameters) = closure_parameter_names(registration.extent) {
                        surface
                            .parameter_names
                            .entry(name.clone())
                            .or_insert(parameters);
                    }
                }
            }
        }

        if source.function.is_none() {
            surface.dynamic = scan_index_fallback(source.text);
        }
    }

    for family in crate::world_api::FAMILIES {
        if !on_shared_service_object(family) {
            continue;
        }
        for member in family.members {
            surface
                .attribution
                .entry(member.astra.to_owned())
                .or_default()
                .insert(family.class.to_owned());
        }
    }

    for category in crate::project_settings::categories() {
        surface
            .attribution
            .entry(category.to_owned())
            .or_default()
            .insert("Settings".to_owned());
    }

    surface
}

const SERVICES_WITH_THEIR_OWN_USERDATA: &[&str] =
    &["Players", "Time", "Settings", "Audio", "World"];

const REGISTERED_ELSEWHERE: &[&str] = &["asset_service.preload"];

fn on_shared_service_object(family: &asterune_api_meta::Family) -> bool {
    crate::instance::ClassId::from_name(family.class)
        .is_some_and(|class| crate::api::class_by_id(class).is_service())
        && !SERVICES_WITH_THEIR_OWN_USERDATA.contains(&family.class)
        && !REGISTERED_ELSEWHERE.contains(&family.name)
}

fn scan_index_fallback(text: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut dynamic: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    let Some(impl_body) = impl_body(text, "LuaServiceObject") else {
        return dynamic;
    };
    let Some(methods) = fn_body(impl_body, "add_methods") else {
        return dynamic;
    };
    let Some(fallback) = registrations(methods)
        .into_iter()
        .find(|registration| registration.extent.contains("MetaMethod::Index"))
    else {
        return dynamic;
    };

    let needle = "this.class == ClassId::";
    let mut from = 0usize;
    while let Some(hit) = fallback.extent[from..].find(needle) {
        let after = from + hit + needle.len();
        let rest = &fallback.extent[after..];
        let class: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let Some(brace) = rest.find('{') else { break };
        let Some(end) = balanced(rest, brace, b'{', b'}') else {
            break;
        };

        let entry = dynamic.entry(class.clone()).or_default();
        entry.extend(member_names(&rest[..brace]));
        entry.extend(member_names(&rest[brace..end]));
        entry.remove(&class);

        from = after + end;
    }

    dynamic
}

fn member_names(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut rest = text;
    while let Some(open) = rest.find('"') {
        let after = &rest[open + 1..];
        let Some(end) = after.find('"') else { break };
        let literal = &after[..end];
        let pascal_case = literal.starts_with(|c: char| c.is_ascii_uppercase())
            && literal.chars().all(|c| c.is_ascii_alphanumeric());
        if pascal_case {
            names.insert(literal.to_owned());
        }
        rest = &after[end + 1..];
    }
    names
}

pub fn scan_data_type_index_fallback(text: &str, rust_type: &str) -> BTreeSet<String> {
    let Some(body) = impl_body(text, rust_type) else {
        return BTreeSet::new();
    };
    let Some(methods) = fn_body(body, "add_methods") else {
        return BTreeSet::new();
    };
    let Some(index) = registrations(methods)
        .into_iter()
        .find(|registration| registration.extent.contains("MetaMethod::Index"))
    else {
        return BTreeSet::new();
    };
    let Some(arms) = index.extent.find("match key.as_str()") else {
        return BTreeSet::new();
    };
    member_names(&index.extent[arms..])
}
