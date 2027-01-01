use super::value::{get_bool, get_f32, get_i32, get_string, get_vector3};
use super::{PropMap, PropVal};
use crate::instance::{ClassId, PhysicsSettingsComponent};
use crate::place::{Component, Record};

pub(super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        World => Component::WorldSettings(crate::instance::WorldRecord {
            gravity: get_f32(p, "Gravity").unwrap_or(crate::world::DEFAULT_GRAVITY),
            touches_use_collision_groups: get_bool(p, "TouchesUseCollisionGroups").unwrap_or(false),
            streaming_enabled: get_bool(p, "StreamingEnabled").unwrap_or(false),
            streaming_min_radius: get_f32(p, "StreamingMinRadius").unwrap_or(20.0),
            streaming_target_radius: get_f32(p, "StreamingTargetRadius").unwrap_or(300.0),
            global_wind: get_vector3(p, "GlobalWind").unwrap_or([0.0; 3]),
            gravity_direction: get_vector3(p, "GravityDirection")
                .map(glam::Vec3::from_array)
                .filter(|direction| direction.is_finite() && direction.length_squared() > 1e-6)
                .map_or([0.0, -1.0, 0.0], |direction| {
                    direction.normalize().to_array()
                }),
        }),
        Physics => {
            let fresh = crate::instance::PhysicsSettingsComponent::default();
            let table = get_string(p, "CollisionGroups")
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
            let strings = |value: Option<&serde_json::Value>| -> Vec<String> {
                value
                    .and_then(|v| v.as_array())
                    .map(|list| {
                        list.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let collision_groups = strings(table.as_ref().and_then(|t| t.get("groups")));
            let apart: Vec<[String; 2]> = table
                .as_ref()
                .and_then(|t| t.get("apart"))
                .and_then(|v| v.as_array())
                .map(|pairs| {
                    pairs
                        .iter()
                        .filter_map(|pair| {
                            let pair = strings(Some(pair));
                            (pair.len() == 2).then(|| [pair[0].clone(), pair[1].clone()])
                        })
                        .collect()
                })
                .unwrap_or_default();
            Component::PhysicsSettings(crate::instance::PhysicsSettingsComponent {
                allow_sleep: get_bool(p, "AllowSleep").unwrap_or(fresh.allow_sleep),
                water_viscosity: get_f32(p, "WaterViscosity")
                    .map(|value| value.clamp(0.0, 100.0))
                    .unwrap_or(fresh.water_viscosity),
                groups_stamp: u64::from(!collision_groups.is_empty() || !apart.is_empty()),
                collision_groups,
                apart,
            })
        }
        Network => {
            let fallback = crate::instance::NetworkSettingsComponent::default();
            Component::NetworkSettings(crate::instance::NetworkSettingsComponent {
                default_transport: get_string(p, "DefaultTransport")
                    .and_then(|value| crate::instance::NetworkTransportChoice::from_key(&value))
                    .unwrap_or(fallback.default_transport),
                replication_rate: get_i32(p, "ReplicationRate")
                    .map(|value| value.clamp(1, 240) as u16)
                    .unwrap_or(fallback.replication_rate),
                max_players_default: get_i32(p, "MaxPlayersDefault")
                    .map(|value| value.clamp(1, 1024) as u16)
                    .unwrap_or(fallback.max_players_default),
                join_in_progress: get_bool(p, "JoinInProgress")
                    .unwrap_or(fallback.join_in_progress),
                connection_timeout: get_f32(p, "ConnectionTimeout")
                    .map(|value| value.clamp(1.0, 600.0))
                    .unwrap_or(fallback.connection_timeout),
                keepalive_interval: get_f32(p, "KeepaliveInterval")
                    .map(|value| value.clamp(0.05, 60.0))
                    .unwrap_or(fallback.keepalive_interval),
                default_bandwidth_budget: get_i32(p, "DefaultBandwidthBudget")
                    .map(|value| value.max(0) as u32)
                    .unwrap_or(fallback.default_bandwidth_budget),
            })
        }
        _ => unreachable!("class routed to the settings property codec"),
    }
}

pub(super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::WorldSettings(w) => {
            p.insert("Gravity", PropVal::Float(w.gravity));
            p.insert(
                "TouchesUseCollisionGroups",
                PropVal::Bool(w.touches_use_collision_groups),
            );
            p.insert("StreamingEnabled", PropVal::Bool(w.streaming_enabled));
            p.insert("StreamingMinRadius", PropVal::Float(w.streaming_min_radius));
            p.insert(
                "StreamingTargetRadius",
                PropVal::Float(w.streaming_target_radius),
            );
            p.insert("GlobalWind", PropVal::Vector3(w.global_wind));
            p.insert("GravityDirection", PropVal::Vector3(w.gravity_direction));
        }
        Component::PhysicsSettings(settings) => {
            let fresh = PhysicsSettingsComponent::default();
            if settings.allow_sleep != fresh.allow_sleep {
                p.insert("AllowSleep", PropVal::Bool(settings.allow_sleep));
            }
            if settings.water_viscosity != fresh.water_viscosity {
                p.insert("WaterViscosity", PropVal::Float(settings.water_viscosity));
            }
            if !settings.collision_groups.is_empty() || !settings.apart.is_empty() {
                let table = serde_json::json!({
                    "groups": settings.collision_groups,
                    "apart": settings.apart,
                });
                p.insert("CollisionGroups", PropVal::String(table.to_string()));
            }
        }
        Component::NetworkSettings(n) => {
            p.insert(
                "DefaultTransport",
                PropVal::String(n.default_transport.key().to_owned()),
            );
            p.insert(
                "ReplicationRate",
                PropVal::Int(i32::from(n.replication_rate)),
            );
            p.insert(
                "MaxPlayersDefault",
                PropVal::Int(i32::from(n.max_players_default)),
            );
            p.insert("JoinInProgress", PropVal::Bool(n.join_in_progress));
            p.insert("ConnectionTimeout", PropVal::Float(n.connection_timeout));
            p.insert("KeepaliveInterval", PropVal::Float(n.keepalive_interval));
            p.insert(
                "DefaultBandwidthBudget",
                PropVal::Int(n.default_bandwidth_budget.min(i32::MAX as u32) as i32),
            );
        }
        _ => unreachable!("component routed to the settings property codec"),
    }
}
