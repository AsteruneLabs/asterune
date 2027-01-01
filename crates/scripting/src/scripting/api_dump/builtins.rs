use super::types::{ApiDataType, ApiMember, ApiMemberKind, ApiParameter, ApiSource};
use crate::instance::object::ComponentKind;
use crate::scripting::objects::builtin::{DERIVED_MEMBERS, METHODS};

pub(super) fn builtin_types() -> Vec<ApiDataType> {
    ComponentKind::ALL
        .iter()
        .map(|&kind| ApiDataType {
            name: kind.name().to_owned(),
            constructors: Vec::new(),
            members: members(kind),
            operators: vec!["__eq".to_owned(), "__tostring".to_owned()],
        })
        .collect()
}

fn members(kind: ComponentKind) -> Vec<ApiMember> {
    let mut members = Vec::new();
    let mine = |owner: Option<ComponentKind>| owner.is_none_or(|owner| owner == kind);
    let derived = |field: &str| {
        DERIVED_MEMBERS
            .iter()
            .any(|&(owner, name, _, _)| mine(owner) && name == field)
    };
    for (name, ty) in crate::reflection::builtin_field_types(kind) {
        if derived(name) {
            continue;
        }
        let mut member = ApiMember::bare(name, ApiMemberKind::Property, ApiSource::Reflection);
        member.value_type = Some(ty);
        if let Some(field) = kind.info().field(name) {
            let unit = field.unit.suffix();
            member.summary = Some(if unit.is_empty() {
                field.doc.to_owned()
            } else {
                format!("{} ({unit})", field.doc)
            });
            member.category = Some(if field.basic { "Basic" } else { "Advanced" }.to_owned());
        }
        member.replicated = true;
        member.serialized = true;
        members.push(member);
    }
    for &(owner, name, ty, read_only) in DERIVED_MEMBERS {
        if mine(owner) {
            let mut member = ApiMember::bare(name, ApiMemberKind::Property, ApiSource::Probe);
            member.value_type = Some(ty.to_owned());
            member.read_only = read_only;
            members.push(member);
        }
    }
    let mut changed = ApiMember::bare("Changed", ApiMemberKind::Event, ApiSource::Probe);
    changed.read_only = true;
    changed.parameters = Some(vec![ApiParameter {
        name: Some("field".to_owned()),
        r#type: "string".to_owned(),
    }]);
    members.push(changed);
    for event in kind.info().events {
        let mut member = ApiMember::bare(event.name, ApiMemberKind::Event, ApiSource::Reflection);
        member.read_only = true;
        member.summary = Some(event.doc.to_owned());
        member.parameters = Some(
            event
                .args
                .iter()
                .map(|(name, ty)| ApiParameter {
                    name: Some((*name).to_owned()),
                    r#type: (*ty).to_owned(),
                })
                .collect(),
        );
        members.push(member);
    }
    for &(owner, name, parameters, returns) in METHODS {
        if mine(owner) {
            let mut member = ApiMember::bare(name, ApiMemberKind::Method, ApiSource::Probe);
            member.parameters = Some(
                parameters
                    .iter()
                    .map(|(name, ty)| ApiParameter {
                        name: Some((*name).to_owned()),
                        r#type: (*ty).to_owned(),
                    })
                    .collect(),
            );
            member.returns = Some(returns.unwrap_or("()").to_owned());
            members.push(member);
        }
    }
    members.sort_by(|a, b| a.name.cmp(&b.name));
    members
}
