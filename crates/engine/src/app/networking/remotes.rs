use crate::app::state::EngineState;
use asterune_game_core::World;
use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_game_protocol::{
    ClientMessage, RemoteEndpointSnapshot, RemoteInvocation, replication::SharedStringDictionary,
};

impl EngineState {
    pub(super) fn begin_remote_function(&mut self, invocation: RemoteInvocation) {
        let started = if self
            .net_sync
            .schema
            .as_ref()
            .is_some_and(|schema| schema.event_name(invocation.event_id) == Some("OnClientInvoke"))
        {
            invocation
                .arguments
                .iter()
                .map(|value| self.net_sync.shared_strings.decode_value(value))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(str::to_owned)
                .and_then(|arguments| {
                    self.script
                        .as_ref()
                        .ok_or_else(|| "client Scripts is unavailable".to_owned())
                        .map(|script| {
                            script.begin_remote_invocation(invocation.instance_id, None, &arguments)
                        })
                })
        } else {
            Err("RemoteFunction event is not in the negotiated schema".into())
        };
        match started {
            Ok(host_call) => {
                self.net_sync
                    .inbound_invocations
                    .insert(host_call, invocation.call_id);
            }
            Err(error) => {
                if let Some(network) = &self.network {
                    network.send(ClientMessage::RemoteFunctionResult {
                        call_id: invocation.call_id,
                        result: Err(error),
                    });
                }
            }
        }
    }

    pub(super) fn apply_remote_endpoint(&mut self, remote: RemoteEndpointSnapshot) {
        let mut world = self.world.borrow_mut();
        insert_endpoint(&mut world, &mut self.net_sync.shared_strings, remote);
    }
}

fn insert_endpoint(
    world: &mut World,
    strings: &mut SharedStringDictionary,
    remote: RemoteEndpointSnapshot,
) {
    let Ok(name) = strings.decode(remote.name) else {
        return;
    };
    let class = match remote.class {
        0 => ClassId::RemoteEvent,
        1 => ClassId::RemoteFunction,
        _ => return,
    };
    for ancestor in &remote.ancestors {
        let Ok(name) = strings.decode(ancestor.name.clone()) else {
            continue;
        };
        if world.in_engine_interface(ancestor.id) || world.in_engine_interface(ancestor.parent) {
            continue;
        }
        if world.node(ancestor.id).is_none()
            && world
                .instances_mut()
                .insert_with_id(ancestor.id, ClassId::Folder, name, InstanceComponent::None)
                .is_err()
        {
            continue;
        }
        if world.node(ancestor.parent).is_some() {
            let _ = world
                .instances_mut()
                .set_parent(ancestor.id, Some(ancestor.parent));
        }
    }
    if [Some(remote.id), remote.parent]
        .into_iter()
        .flatten()
        .any(|id| world.in_engine_interface(id))
    {
        return;
    }
    let component = InstanceComponent::Remote(Default::default());
    if world.node(remote.id).is_none()
        && world
            .instances_mut()
            .insert_with_id(remote.id, class, name, component)
            .is_err()
    {
        return;
    }
    if remote
        .parent
        .is_none_or(|parent| world.node(parent).is_some())
    {
        let _ = world.instances_mut().set_parent(remote.id, remote.parent);
    }
}

#[cfg(all(test, feature = "astra"))]
mod tests {
    use super::*;
    use asterune_game_core::datamodel::RuntimeContext;
    use asterune_game_core::reflection::Variant;
    use asterune_game_core::{ScriptHost, WorldRef};
    use asterune_game_protocol::{RemoteAncestor, RemoteValue};

    #[test]
    fn server_made_remote_event_reaches_client_script() {
        let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
        let shared = world.borrow().data_model.get_service(ClassId::Shared);
        let shared = shared.unwrap();
        let mut server_strings = SharedStringDictionary::default();
        let (folder, event) = (900_001, 900_002);
        let remote = RemoteEndpointSnapshot {
            id: event,
            class: 0,
            name: server_strings.encode("Scored"),
            parent: Some(folder),
            qos: Default::default(),
            ancestors: vec![RemoteAncestor {
                id: folder,
                name: server_strings.encode("Events"),
                parent: shared,
            }],
        };
        insert_endpoint(
            &mut world.borrow_mut(),
            &mut SharedStringDictionary::default(),
            remote,
        );

        let host = ScriptHost::new_client(world.clone(), "remotes").unwrap();
        host.run_internal(
            r#"
            local scored = game:GetService("Shared").Events.Scored
            scored.OnClientEvent:Connect(function(points)
                game:GetService("World"):SetAttribute("Points", points)
            end)
            "#,
            "listen",
        )
        .unwrap();
        host.fire_remote_client_event(event, &[RemoteValue::Number(7.5)])
            .unwrap();
        let world = world.borrow();
        let heard = world.instances().attribute(world.world_root_id(), "Points");
        assert_eq!(heard, Some(&Variant::Float(7.5)));
    }
}
