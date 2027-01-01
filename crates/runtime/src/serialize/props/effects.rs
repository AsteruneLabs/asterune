use super::value::{get_bool, get_i32, get_string};
use super::{PropMap, PropVal};
use crate::instance::ClassId;
use crate::place::{Component, Record};

pub(super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        SurfaceShader | ParticleOperator | GuiShader => {
            let fresh = crate::instance::ShaderSourceComponent::for_class(class);
            Component::ShaderSource(
                crate::instance::ShaderSourceComponent {
                    source: get_string(p, "Source").unwrap_or(fresh.source),
                }
                .sanitized(),
            )
        }
        ShaderEffect => {
            let fresh = crate::instance::ShaderEffectComponent::default();
            Component::ShaderEffect(
                crate::instance::ShaderEffectComponent {
                    enabled: get_bool(p, "Enabled").unwrap_or(true),
                    priority: get_i32(p, "Priority").unwrap_or(0),
                    source: get_string(p, "Source").unwrap_or(fresh.source),
                    params: get_string(p, "Parameters")
                        .and_then(|json| serde_json::from_str(&json).ok())
                        .unwrap_or(fresh.params),
                }
                .sanitized(),
            )
        }
        _ => unreachable!("class routed to the effects property codec"),
    }
}

pub(super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::ShaderSource(v) => {
            p.insert("Source", PropVal::String(v.source.clone()));
        }
        Component::ShaderEffect(v) => {
            p.insert("Enabled", PropVal::Bool(v.enabled));
            p.insert("Priority", PropVal::Int(v.priority));
            p.insert("Source", PropVal::String(v.source.clone()));
            if let Ok(json) = serde_json::to_string(&v.params) {
                p.insert("Parameters", PropVal::String(json));
            }
        }
        _ => unreachable!("component routed to the effects property codec"),
    }
}
