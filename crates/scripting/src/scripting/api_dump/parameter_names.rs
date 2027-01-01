use std::collections::BTreeMap;

use crate::scripting::api_dump::source_scan::{closure_parameter_names, fn_body, registrations};
use crate::scripting::api_dump::sources::{SERVICE_SOURCES, SOURCES, registry_bodies};

pub type ParameterNames = BTreeMap<(String, String), Vec<String>>;

pub fn scan_parameter_names() -> ParameterNames {
    let mut names = ParameterNames::new();

    for source in SOURCES {
        for type_name in source.types {
            for registry in ["add_fields", "add_methods"] {
                for body in registry_bodies(source, type_name, registry) {
                    collect(&mut names, type_name, body);
                }
            }
        }
    }

    for source in SERVICE_SOURCES {
        let Some(function) = source.function else {
            continue;
        };
        let Some(body) = fn_body(source.text, function) else {
            continue;
        };
        collect(&mut names, "LuaServiceObject", body);
    }

    names
}

fn collect(names: &mut ParameterNames, type_name: &str, body: &str) {
    for registration in registrations(body) {
        let Some(parameters) = closure_parameter_names(registration.extent) else {
            continue;
        };
        for member in registration.names {
            names
                .entry((type_name.to_owned(), member))
                .or_insert_with(|| parameters.clone());
        }
    }
}

pub fn reconcile(
    names: &ParameterNames,
    type_name: &str,
    member: &str,
    type_count: usize,
) -> Option<Vec<String>> {
    let found = names.get(&(type_name.to_owned(), member.to_owned()))?;
    (found.len() == type_count).then(|| found.clone())
}
