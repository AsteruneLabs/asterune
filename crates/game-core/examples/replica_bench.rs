use std::time::Instant;

use asterune_game_core::World;
use asterune_game_core::instance::ecs::FieldValue;
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceId, ScriptComponent};
use asterune_game_core::world::replica::ReplicaPublisher;
use asterune_game_protocol::ServerMessage;

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(|a, b| a.total_cmp(b));
    samples[samples.len() / 2]
}

fn main() {
    let mut args = std::env::args().skip(1);
    let parts: usize = args.next().and_then(|n| n.parse().ok()).unwrap_or(10_000);
    let changed: usize = args.next().and_then(|n| n.parse().ok()).unwrap_or(1_000);
    let rounds: usize = args.next().and_then(|n| n.parse().ok()).unwrap_or(101);
    let churn = args.next().as_deref() == Some("churn");

    let mut world = World::new();
    let storage = world.data_model.get_service(ClassId::Shared).unwrap();
    let definition = world.instances_mut().allocate(
        ClassId::ComponentDefinition,
        "Health",
        InstanceComponent::Script(ScriptComponent {
            source: "return Component.define({ Current = Component.number(100), Max = \
                     Component.number(100) })"
                .into(),
            disabled: false,
            ..Default::default()
        }),
    );
    world
        .instances_mut()
        .set_parent(definition, Some(storage))
        .unwrap();
    let world_root = world.world_root_id();
    let horde = world.create_instance(ClassId::Folder).unwrap();
    world.set_instance_parent(horde, Some(world_root));
    let mut model = horde;
    let ids: Vec<InstanceId> = (0..parts)
        .map(|index| {
            if index % 10 == 0 {
                model = world.create_instance(ClassId::Object).unwrap();
                world.set_instance_parent(model, Some(horde));
            }
            let id = world.spawn(asterune_game_core::world_api::Object::block());
            world.set_instance_parent(id, Some(model));
            id
        })
        .collect();
    world.instances_mut().sync_component_definitions();
    let key = world.instances().component_key("Health").unwrap();
    for &id in &ids {
        world.instances_mut().add_component(id, key, &[]).unwrap();
    }
    let mut publisher = ReplicaPublisher::new();
    publisher.set_content(&[definition]);
    publisher.join(&world, 1);
    let first = publisher.pass(&mut world);
    let first_bytes = asterune_game_protocol::encode(&ServerMessage::Components {
        delivery: 1,
        update: first.all,
    })
    .unwrap()
    .len();

    let mut pass_ms = Vec::with_capacity(rounds);
    let mut total_ms = Vec::with_capacity(rounds);
    let mut bytes = 0;
    let stride = (parts / changed.max(1)).max(1);
    for round in 0..rounds {
        if churn {
            let shot = world.spawn(asterune_game_core::world_api::Object::block());
            world.set_instance_parent(shot, Some(world_root));
            let _ = world.instances_mut().destroy(shot);
            world.instances_mut().drain_events();
        }
        for &id in ids.iter().step_by(stride).take(changed) {
            world
                .instances_mut()
                .set_component_field(id, key, 0, FieldValue::Float(round as f64 + 0.5))
                .unwrap();
        }
        let started = Instant::now();
        let output = publisher.pass(&mut world);
        let passed = started.elapsed();
        let payload = asterune_game_protocol::encode(&ServerMessage::Components {
            delivery: 1,
            update: output.all,
        })
        .unwrap();
        let total = started.elapsed();
        pass_ms.push(passed.as_secs_f64() * 1000.0);
        total_ms.push(total.as_secs_f64() * 1000.0);
        bytes = payload.len();
    }
    println!(
        "{}",
        serde_json::json!({
            "parts": parts,
            "models": parts.div_ceil(10),
            "churn": churn,
            "changed_fields": changed,
            "rounds": rounds,
            "join_snapshot_bytes": first_bytes,
            "pass_ms_median": median(pass_ms),
            "pass_and_encode_ms_median": median(total_ms),
            "bytes": bytes,
            "budget": { "bytes": 16 * 1024, "ms": 0.5 },
        })
    );
}
