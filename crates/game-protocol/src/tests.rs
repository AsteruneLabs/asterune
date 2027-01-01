use super::*;

#[test]
fn messages_round_trip() {
    let message = ClientMessage::Inputs {
        delivery: 0,
        object: 42,
        inputs: vec![TickInput {
            tick: 7,
            direction: [0, 0, 127],
            flags: 1,
            camera_yaw: 300,
            room_step: [250, -40],
            custom: vec![("Grapple".to_owned(), RemoteValue::Bool(true))],
        }],
    };
    assert_eq!(
        decode::<ClientMessage>(&encode(&message).unwrap()).unwrap(),
        message
    );
    let request = ConnectRequest {
        protocol_version: PROTOCOL_VERSION,
        capabilities: ProtocolCapabilities::CURRENT,
        join_token: "ada".to_owned(),
        join_payload: RemoteValue::Map(vec![(
            RemoteValue::text("party"),
            RemoteValue::text("blue"),
        )]),
        client_public_key: [0u8; HANDSHAKE_PUBLIC_KEY_BYTES],
        binding_session: None,
        binding_proof: None,
        local_blobs: None,
        blob_cache: false,
    };
    assert_eq!(
        decode::<ConnectRequest>(&encode(&request).unwrap()).unwrap(),
        request
    );
}

#[test]
fn component_update_round_trips() {
    let message = ServerMessage::Components {
        delivery: 2,
        update: ReplicaUpdate {
            declared: vec![ComponentDeclaration {
                index: 0,
                name: "Health".into(),
                fields: vec!["Current".into(), "Max".into()],
            }],
            instances: vec![InstanceShape {
                id: 40,
                class: "Folder".into(),
                name: "Zombies".into(),
                parent: 2,
            }],
            parents: vec![(41, 40)],
            destroyed: vec![39],
            changed: vec![ComponentChange {
                target: ReplicaTarget::Player(3),
                component: 0,
                added: false,
                mask: 0b01,
                values: vec![ComponentValue::Number(42.5)],
            }],
            removed: vec![ComponentRemoval {
                target: ReplicaTarget::Instance(9),
                component: 0,
            }],
            tags: vec![TagsChange {
                target: ReplicaTarget::Player(3),
                tags: vec!["Enemy".into()],
            }],
            attributes: vec![AttributesChange {
                target: ReplicaTarget::Instance(9),
                attributes: vec![
                    ("Speed".into(), Some("{\"t\":\"Float\",\"v\":2.0}".into())),
                    ("Old".into(), None),
                ],
            }],
        },
    };
    assert_eq!(
        decode::<ServerMessage>(&encode(&message).unwrap()).unwrap(),
        message
    );
}

#[test]
fn packed_component_changes_round_trip() {
    let values = vec![
        ComponentValue::Bool(true),
        ComponentValue::Int(-7),
        ComponentValue::Number(1.25),
        ComponentValue::String("Grunt".into()),
        ComponentValue::Enum("Chase".into()),
        ComponentValue::Vector2([1.0, 2.0]),
        ComponentValue::Vector3([1.0, 2.0, 3.0]),
        ComponentValue::Color([0.5, 0.25, 1.0]),
        ComponentValue::UDim2 {
            x: (0.5, 4),
            y: (1.0, -2),
        },
        ComponentValue::Transform {
            position: [1.0, 2.0, 3.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
        },
        ComponentValue::Ref(None),
        ComponentValue::Ref(Some(ReplicaTarget::Instance(1 << 40))),
        ComponentValue::Ref(Some(ReplicaTarget::Player(-3))),
        ComponentValue::Ref(Some(ReplicaTarget::Player(8))),
    ];
    let changes = vec![
        ComponentChange {
            target: ReplicaTarget::Instance(900),
            component: 2,
            added: true,
            mask: (1 << values.len()) - 1,
            values: values.clone(),
        },
        ComponentChange {
            target: ReplicaTarget::Instance(12),
            component: 2,
            added: true,
            mask: (1 << values.len()) - 1,
            values,
        },
        ComponentChange {
            target: ReplicaTarget::Player(-4),
            component: 0,
            added: false,
            mask: 1,
            values: vec![ComponentValue::Number(3.0)],
        },
        ComponentChange {
            target: ReplicaTarget::Player(8),
            component: 0,
            added: false,
            mask: 1,
            values: vec![ComponentValue::Number(4.0)],
        },
        ComponentChange {
            target: ReplicaTarget::Instance(1 << 53),
            component: 0,
            added: false,
            mask: 1,
            values: vec![ComponentValue::Number(5.0)],
        },
    ];
    assert_eq!(
        components::packed::decode(&components::packed::encode(&changes)).unwrap(),
        changes
    );
    assert!(
        components::packed::decode(&[3, 1]).is_err(),
        "a truncated buffer is refused"
    );
}

#[test]
fn token_binding_halves_differ_and_bind_transport_key() {
    let key = [0x33; 32];
    let session = "550e8400-e29b-41d4-a716-446655440000";
    let token = "5d0f60c0-9218-4aa1-ac48-a3832c137fc2";
    let client_public_key = [0x11; HANDSHAKE_PUBLIC_KEY_BYTES];

    let proof = connect_binding_proof(&key, session, token, &client_public_key);
    let accept_key = accept_binding_key(&key, session, token, &client_public_key);
    assert_ne!(proof, accept_key);

    let other_key = [0x12; HANDSHAKE_PUBLIC_KEY_BYTES];
    assert_ne!(
        proof,
        connect_binding_proof(&key, session, token, &other_key)
    );
    assert_ne!(
        accept_key,
        accept_binding_key(&key, session, token, &other_key)
    );
    assert_ne!(
        proof,
        connect_binding_proof(&key, session, "another-token", &client_public_key)
    );
    assert_ne!(
        proof,
        connect_binding_proof(&key, "another-session", token, &client_public_key)
    );
}

#[test]
fn batches_fit_one_datagram() {
    let body = |id: u64| BodyMotion {
        body: id,
        topology: 1,
        epoch: 0,
        network_owner: None,
        transform: CompactTransform::from_parts(Vec3([id as f32, 2.0, 3.0]), Quat::IDENTITY),
        velocity: Vec3([1.0, 0.0, 0.0]),
        rot_velocity: Vec3::ZERO,
    };
    let motions: Vec<BodyMotion> = (0..1000).map(body).collect();
    let batched = batch_within_datagram(&motions);
    assert!(
        batched.batches.len() > 1,
        "1000 bodies do not fit one datagram"
    );
    assert!(batched.oversize.is_empty());
    assert_eq!(
        batched
            .batches
            .iter()
            .map(|batch| batch.len())
            .sum::<usize>(),
        motions.len(),
        "batching must not drop or duplicate a body"
    );
    for batch in &batched.batches {
        let message = ServerMessage::Physics {
            delivery: 1,
            server_tick: 1,
            bodies: batch.to_vec(),
        };
        let keys = SessionKeys::from_shared_secret(&[1u8; 32]);
        let record = SecureCodec::server(keys).encode(&message).unwrap();
        assert!(
            record.len() <= constants::MAX_FRAGMENT,
            "an unreliable datagram is never fragmented, so the record must fit what the \
             transport carries whole: {} bytes",
            record.len()
        );
    }
}

#[test]
fn prediction_traffic_is_below_character_reports() {
    use crate::{ClientMessage, ObjectState, ServerMessage, TickInput, Vec3, encoded_size};
    const CHARACTER_REPORTS: usize = 9140;
    let input = TickInput {
        tick: 1,
        direction: [0, 0, 127],
        flags: 0,
        camera_yaw: 0,
        room_step: [0; 2],
        custom: Vec::new(),
    };
    let inputs = ClientMessage::Inputs {
        delivery: 0,
        object: 1,
        inputs: vec![input; 6],
    };
    let state = ServerMessage::Predicted {
        delivery: 0,
        object: 1,
        state: ObjectState {
            tick: 1,
            position: Vec3([1.0, 2.0, 3.0]),
            velocity: [400, 0, 0],
            yaw: 0,
            flags: ObjectState::GROUNDED,
            state: 8,
            airtime: 0,
            fields: Vec::new(),
            custom: Vec::new(),
        },
    };
    let after = (encoded_size(&inputs) + encoded_size(&state)) * 30;
    assert!(
        after < CHARACTER_REPORTS,
        "{after} B/s, the reports were {CHARACTER_REPORTS} B/s"
    );
}

fn nested_arrays(levels: usize) -> Vec<u8> {
    let array = encode(&RemoteValue::Array(vec![RemoteValue::Nil])).unwrap();
    let nil = encode(&RemoteValue::Nil).unwrap();
    let opening = &array[..array.len() - nil.len()];
    let mut bytes = opening.repeat(levels);
    bytes.extend(nil);
    bytes
}

#[test]
fn decode_rejects_deeply_nested_remote_value() {
    assert!(decode::<RemoteValue>(&nested_arrays(16)).is_ok());
    let refused = std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| decode::<RemoteValue>(&nested_arrays(20_000)).is_err())
        .unwrap()
        .join()
        .unwrap();
    assert!(refused);
}
