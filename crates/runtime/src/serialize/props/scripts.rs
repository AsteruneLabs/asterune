use super::value::{get_bool, get_f64, get_string, get_u32};
use super::{PropMap, PropVal};
use crate::instance::ClassId;
use crate::place::{Component, Record};

pub(super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        RemoteEvent | RemoteFunction => Component::Remote(crate::instance::RemoteComponent {
            delivery_mode: get_string(p, "DeliveryMode")
                .and_then(|value| crate::instance::RemoteDeliveryMode::from_key(&value))
                .unwrap_or_default(),
            channel: get_f64(p, "Channel").unwrap_or(0.0).clamp(0.0, 255.0) as u8,
            priority: get_f64(p, "Priority").unwrap_or(0.0).clamp(-128.0, 127.0) as i8,
            rate_limit: get_f64(p, "RateLimit").unwrap_or(0.0).clamp(0.0, 65535.0) as u16,
        }),
        Script | ModuleScript | ComponentDefinition | System => {
            Component::Script(crate::instance::ScriptComponent {
                source: get_string(p, "Source").unwrap_or_default(),
                disabled: if matches!(class, ModuleScript | ComponentDefinition) {
                    false
                } else {
                    get_bool(p, "Disabled").unwrap_or(false)
                },
                runs_on: if class == Script {
                    get_u32(p, "RunsOn")
                        .filter(|value| *value <= u32::from(crate::side::RUNS_ON_CLIENT))
                        .unwrap_or(0) as u8
                } else {
                    0
                },
                starts_early: class == Script && get_bool(p, "StartsEarly").unwrap_or(false),
                cooked: (class == ComponentDefinition)
                    .then(|| get_string(p, "CookedSchema"))
                    .flatten(),
            })
        }
        ExecutionGroup => Component::ExecutionGroup(crate::instance::ExecutionGroupComponent {
            mode: match get_u32(p, "ExecutionMode").unwrap_or(0) {
                value @ (0 | 1) => value as u8,
                _ => 0,
            },
        }),
        _ => unreachable!("class routed to the scripts property codec"),
    }
}

pub(super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::Remote(v) => {
            p.insert(
                "DeliveryMode",
                PropVal::String(v.delivery_mode.key().to_owned()),
            );
            p.insert("Channel", PropVal::Int(i32::from(v.channel)));
            p.insert("Priority", PropVal::Int(i32::from(v.priority)));
            p.insert("RateLimit", PropVal::Int(i32::from(v.rate_limit)));
        }
        Component::Script(v) => {
            p.insert("Source", PropVal::String(v.source.clone()));
            if !matches!(
                record.class.as_str(),
                "ModuleScript" | "ComponentDefinition"
            ) {
                p.insert("Disabled", PropVal::Bool(v.disabled));
            }
            if record.class == "ComponentDefinition"
                && let Some(cooked) =
                    crate::instance::ecs::definition::cook(&v.source, v.cooked.as_deref())
            {
                p.insert("CookedSchema", PropVal::String(cooked));
            }
            if record.class == "Script" {
                p.insert("RunsOn", PropVal::Token(u32::from(v.runs_on)));
                p.insert("StartsEarly", PropVal::Bool(v.starts_early));
            }
        }
        Component::ExecutionGroup(v) => {
            p.insert("ExecutionMode", PropVal::Token(u32::from(v.mode)));
        }
        _ => unreachable!("component routed to the scripts property codec"),
    }
}
