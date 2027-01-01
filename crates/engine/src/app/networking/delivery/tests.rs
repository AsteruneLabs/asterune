use super::*;

fn serial(value: u32) -> PlaceDelivery {
    PlaceDelivery::from_wire(value).unwrap()
}

fn chunk(delivery: u32, index: u16, count: u16, bytes: &[u8]) -> PlaceContentChunk {
    PlaceContentChunk {
        place_id: 42,
        place_key: "lobby".into(),
        delivery,
        chunk_index: index,
        chunk_count: count,
        arrival_data: None,
        arrival_spawn: None,
        from_place: None,
        session: None,
        places: Vec::new(),
        content_ids: Vec::new(),
        bytes: bytes.to_vec(),
        packages: None,
        natives_left_out: Vec::new(),
    }
}

fn numbered(number: u32) -> Update {
    Update::Entities(number.to_le_bytes().to_vec())
}

fn ack(update: Update) -> u32 {
    let Update::Entities(bytes) = update else {
        panic!("expected a numbered update")
    };
    u32::from_le_bytes(bytes.try_into().unwrap())
}

#[test]
fn pending_updates_keep_state_lane_order_across_kinds() {
    let mut staging = Staging::default();
    for update in [
        numbered(1),
        Update::Instances(InstanceBatch {
            updates: Vec::new(),
            records: Vec::new(),
            bytes: Vec::new(),
            local_bytes: None,
        }),
        Update::Terrain(vec![7]),
        Update::Components(ReplicaUpdate::default()),
        numbered(2),
    ] {
        assert!(staging.receive(1, update).is_none());
    }
    let mut ready = staging.enter(serial(1)).into_iter();
    assert_eq!(ack(ready.next().unwrap()), 1);
    assert!(matches!(ready.next(), Some(Update::Instances(_))));
    assert!(matches!(ready.next(), Some(Update::Terrain(bytes)) if bytes == [7]));
    assert!(matches!(ready.next(), Some(Update::Components(_))));
    assert_eq!(ack(ready.next().unwrap()), 2);
    assert!(ready.next().is_none());
}

#[test]
fn delivery_id_controls_update_order() {
    let mut staging = Staging::default();
    assert_eq!(ack(staging.receive(0, numbered(10)).unwrap()), 10);
    assert!(staging.receive(1, numbered(11)).is_none());
    assert!(staging.receive(3, numbered(13)).is_none());
    assert!(staging.receive(2, numbered(12)).is_none());
    assert_eq!(
        staging
            .enter(serial(2))
            .into_iter()
            .map(ack)
            .collect::<Vec<_>>(),
        [12]
    );
    assert!(staging.receive(1, numbered(99)).is_none());
    assert_eq!(ack(staging.receive(2, numbered(22)).unwrap()), 22);
    assert_eq!(ack(staging.receive(0, numbered(20)).unwrap()), 20);
    assert_eq!(
        staging
            .enter(serial(3))
            .into_iter()
            .map(ack)
            .collect::<Vec<_>>(),
        [13]
    );
    assert!(staging.pending.is_empty());
}

#[test]
fn delivery_wraparound_preserves_update_order() {
    let mut staging = Staging::default();
    staging.enter(serial(u32::MAX));
    assert!(staging.receive(1, numbered(1)).is_none());
    assert!(staging.receive(u32::MAX - 1, numbered(99)).is_none());
    assert_eq!(
        staging
            .enter(serial(1))
            .into_iter()
            .map(ack)
            .collect::<Vec<_>>(),
        [1]
    );
    assert!(staging.receive(u32::MAX, numbered(99)).is_none());
    assert!(staging.pending.is_empty());
}

#[test]
fn assembly_waits_for_last_chunk_and_keeps_first_metadata() {
    let mut staging = Staging::default();
    let mut first = chunk(5, 0, 3, b"one");
    first.arrival_data = Some("arrival".into());
    first.arrival_spawn = Some("Entrance".into());
    first.from_place = Some("previous".into());
    first.session = Some("session-code".into());
    first.content_ids = vec![4, 8];
    assert!(staging.push_place(first).unwrap().is_none());
    assert!(
        staging
            .push_place(chunk(5, 1, 3, b"two"))
            .unwrap()
            .is_none()
    );
    let complete = staging
        .push_place(chunk(5, 2, 3, b"three"))
        .unwrap()
        .unwrap();
    assert_eq!(complete.delivery, serial(5));
    assert_eq!(complete.content.bytes, b"onetwothree");
    assert_eq!(complete.content.content_ids, [4, 8]);
    assert_eq!(complete.content.arrival_data.as_deref(), Some("arrival"));
    assert_eq!(complete.content.arrival_spawn.as_deref(), Some("Entrance"));
    assert_eq!(complete.content.from_place.as_deref(), Some("previous"));
    assert_eq!(complete.content.session.as_deref(), Some("session-code"));
    assert!(staging.incoming.is_none());
    assert_eq!(
        staging.entered, None,
        "assembly does not commit a world change"
    );
}

#[test]
fn replacement_transfer_preserves_future_updates() {
    let mut staging = Staging::default();
    staging.receive(4, numbered(4));
    staging.receive(5, numbered(5));
    staging.receive(6, numbered(6));
    staging.push_place(chunk(4, 0, 2, b"old")).unwrap();
    staging.push_place(chunk(5, 0, 2, b"new")).unwrap();
    assert!(
        staging
            .push_place(chunk(4, 1, 2, b"tail"))
            .unwrap()
            .is_none()
    );
    assert!(
        staging
            .push_place(chunk(4, 0, 2, b"restart"))
            .unwrap()
            .is_none()
    );
    staging.receive(4, numbered(99));
    let complete = staging
        .push_place(chunk(5, 1, 2, b"tail"))
        .unwrap()
        .unwrap();
    assert_eq!(complete.content.bytes, b"newtail");
    assert_eq!(
        staging
            .enter(serial(5))
            .into_iter()
            .map(ack)
            .collect::<Vec<_>>(),
        [5]
    );
    assert!(
        staging
            .push_place(chunk(5, 0, 1, b"duplicate"))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        staging
            .enter(serial(6))
            .into_iter()
            .map(ack)
            .collect::<Vec<_>>(),
        [6]
    );
}

#[test]
fn invalid_chunks_release_staged_content() {
    let cases = [
        chunk(5, 0, 0, b"bad count"),
        chunk(5, 3, 3, b"outside range"),
        chunk(5, 2, 3, b"missing chunk"),
        chunk(5, 1, 2, b"changed count"),
        chunk(5, 0, 3, b"duplicate first"),
        chunk(6, 1, 3, b"future tail without head"),
        {
            let mut c = chunk(5, 1, 3, b"bad id");
            c.place_id += 1;
            c
        },
        {
            let mut c = chunk(5, 1, 3, b"bad key");
            c.place_key = "other".into();
            c
        },
        chunk(0, 1, 3, b"unscoped place"),
    ];
    for malformed in cases {
        let mut staging = Staging::default();
        staging.receive(5, numbered(5));
        staging.push_place(chunk(5, 0, 3, b"first")).unwrap();
        assert!(staging.push_place(malformed).is_err());
        assert!(staging.incoming.is_none());
        assert!(staging.pending.is_empty());
    }
    assert!(
        Staging::default()
            .push_place(chunk(1, 1, 2, b"no head"))
            .is_err()
    );
}

#[test]
fn place_size_limit_applies_to_entire_transfer() {
    let mut staging = Staging::default();
    let mut first = chunk(1, 0, 2, b"");
    first.bytes = vec![0; MAX_PLACE_BYTES];
    assert!(staging.push_place(first).unwrap().is_none());
    let error = staging.push_place(chunk(1, 1, 2, b"overflow")).unwrap_err();
    assert!(error.contains("larger"));
    assert!(staging.incoming.is_none());
}

#[test]
fn completed_transfer_preserves_client_instance_ids() {
    use asterune_game_core::datamodel::RuntimeContext;
    use asterune_game_core::{World, serialize};
    let world = World::new();
    let bytes = serialize::save_astx(world.instances()).unwrap();
    let ids = serialize::instance_ids(world.instances());
    let mut staging = Staging::default();
    let middle = bytes.len() / 2;
    let mut first = chunk(1, 0, 2, &bytes[..middle]);
    first.content_ids = ids.clone();
    staging.push_place(first).unwrap();
    let complete = staging
        .push_place(chunk(1, 1, 2, &bytes[middle..]))
        .unwrap()
        .unwrap();
    let arena =
        serialize::load_astx_numbered(&complete.content.bytes, &complete.content.content_ids)
            .unwrap();
    assert_eq!(serialize::instance_ids(&arena), ids);
    World::from_instance_arena(RuntimeContext::Client, arena).unwrap();
    staging.enter(complete.delivery);
    assert_eq!(ack(staging.receive(1, numbered(1)).unwrap()), 1);
}

#[test]
fn physics_waits_for_place_and_rejects_prior_deliveries() {
    let mut staging = Staging::default();
    assert_eq!(staging.current(), 0);
    staging.enter(serial(1));
    assert!(
        staging
            .receive(2, Update::Physics(48, Vec::new()))
            .is_none()
    );
    assert_eq!(staging.current(), 1);
    let pending = staging.enter(serial(2));
    assert!(matches!(pending.as_slice(), [Update::Physics(48, _)]));
    assert_eq!(staging.current(), 2);
    assert!(
        staging
            .receive(1, Update::Physics(98, Vec::new()))
            .is_none()
    );
    assert!(
        staging
            .receive(1, Update::Simulation(Default::default()))
            .is_none()
    );
    assert!(staging.enter(serial(3)).is_empty());
}
