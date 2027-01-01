use std::collections::HashMap;

use asterune_game_core::World;
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceNode};
use asterune_game_protocol::RemoteQos;
use asterune_game_protocol::replication::SharedStringDictionary;

pub(super) fn remote_ancestor_chain(world: &World, id: u64) -> Vec<(u64, String, u64)> {
    let mut chain = Vec::new();
    let mut cursor = world.node(id).and_then(|node| node.parent);
    while let Some(current) = cursor {
        let Some(node) = world.node(current) else {
            break;
        };
        if world.data_model.is_service(node.id) {
            break;
        }
        let Some(parent) = node.parent else { break };
        chain.push((node.id, node.name.clone(), parent));
        cursor = Some(parent);
    }
    chain.reverse();
    chain
}

pub(super) fn remote_endpoint_state(world: &World) -> HashMap<u64, RemoteEndpointState> {
    world
        .instances()
        .iter()
        .filter_map(|node| {
            let class = match node.class {
                ClassId::RemoteEvent => 0,
                ClassId::RemoteFunction => 1,
                _ => return None,
            };
            if !instance_is_client_visible(world, node.id) {
                return None;
            }
            Some((
                node.id,
                RemoteEndpointState {
                    class,
                    name: node.name.clone(),
                    parent: node.parent,
                    qos: remote_qos(node),
                },
            ))
        })
        .collect()
}

pub(super) fn remote_qos(node: &InstanceNode) -> RemoteQos {
    let InstanceComponent::Remote(remote) = &node.component else {
        return RemoteQos::default();
    };
    RemoteQos {
        mode: remote.delivery_mode.wire(),
        lane: if remote.channel < asterune_game_protocol::MAX_REMOTE_CHANNEL + 1 {
            remote.channel
        } else {
            0
        },
        priority: remote.priority,
        rate_limit: remote.rate_limit,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RemoteEndpointState {
    pub(super) class: u8,
    pub(super) name: String,
    pub(super) parent: Option<u64>,
    pub(super) qos: RemoteQos,
}

pub(super) fn instance_is_client_visible(world: &World, id: u64) -> bool {
    let mut cursor = Some(id);
    while let Some(current) = cursor {
        let Some(node) = world.node(current) else {
            return false;
        };
        if matches!(node.class, ClassId::Shared | ClassId::World) {
            return true;
        }
        if node.class == ClassId::Server {
            return false;
        }
        cursor = node.parent;
    }
    false
}

pub(super) fn resolve_remote_value(
    dictionary: &mut SharedStringDictionary,
    value: &asterune_game_protocol::RemoteValue,
) -> std::result::Result<asterune_game_protocol::RemoteValue, &'static str> {
    use asterune_game_protocol::{RemoteValue, SharedString};
    Ok(match value {
        RemoteValue::String(value) => {
            let id = value.id;
            let resolved = dictionary.decode(value.clone())?;
            RemoteValue::String(SharedString {
                id,
                value: Some(resolved),
            })
        }
        RemoteValue::Array(values) => RemoteValue::Array(
            values
                .iter()
                .map(|value| resolve_remote_value(dictionary, value))
                .collect::<std::result::Result<_, _>>()?,
        ),
        RemoteValue::Map(entries) => RemoteValue::Map(
            entries
                .iter()
                .map(|(key, value)| {
                    Ok::<_, &'static str>((
                        resolve_remote_value(dictionary, key)?,
                        resolve_remote_value(dictionary, value)?,
                    ))
                })
                .collect::<std::result::Result<_, _>>()?,
        ),
        value => value.clone(),
    })
}

#[cfg(test)]
mod tests {
    use asterune_game_core::ScriptHost;

    use super::*;

    #[test]
    fn server_storage_remotes_hidden() {
        let world = asterune_game_core::WorldRef::new(World::new());
        let host = ScriptHost::new(world.clone(), "remote visibility").unwrap();
        host.run(
            r#"
            hidden = Instance.new("RemoteEvent", game:GetService("Server"))
            hidden.Name = "HiddenRemote"
            visible = Instance.new("RemoteEvent", game:GetService("Shared"))
            visible.Name = "VisibleRemote"
            "#,
            "remote-visibility",
        )
        .unwrap();
        let world = world.borrow();
        let endpoints = remote_endpoint_state(&world);
        let hidden = world
            .instances()
            .iter()
            .find(|node| node.name == "HiddenRemote")
            .unwrap();
        let visible = world
            .instances()
            .iter()
            .find(|node| node.name == "VisibleRemote")
            .unwrap();
        assert!(!endpoints.contains_key(&hidden.id));
        assert!(!instance_is_client_visible(&world, hidden.id));
        assert!(endpoints.contains_key(&visible.id));
        assert!(instance_is_client_visible(&world, visible.id));
    }
}
