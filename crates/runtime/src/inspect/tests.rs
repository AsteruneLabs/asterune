use super::*;

fn round_trip(value: Variant) {
    let wire = variant_to_json(&value);
    let back = variant_from_json(&wire).unwrap_or_else(|| panic!("{wire} did not read back"));
    assert_eq!(back, value, "{wire}");
}

#[test]
fn input_values_round_trip() {
    round_trip(Variant::Nil);
    round_trip(Variant::Bool(true));
    round_trip(Variant::Int(-42));
    round_trip(Variant::Float(1.5));
    round_trip(Variant::Float(f64::INFINITY));
    round_trip(Variant::Float(f64::NEG_INFINITY));
    round_trip(Variant::String("hi".into()));
    round_trip(Variant::Vector2([1.0, 2.0]));
    round_trip(Variant::Vector3([1.0, 2.0, 3.0]));
    round_trip(Variant::Color([0.25, 0.5, 1.0]));
    round_trip(Variant::Transform(TransformValue {
        position: [1.0, 2.0, 3.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
    }));
    round_trip(Variant::UDim(UDimValue {
        scale: 0.5,
        offset: 12,
    }));
    round_trip(Variant::UDim2([
        UDimValue {
            scale: 0.5,
            offset: 12,
        },
        UDimValue {
            scale: 1.0,
            offset: -4,
        },
    ]));
    round_trip(Variant::Rect([0.0, 1.0, 2.0, 3.0]));
    round_trip(Variant::Ray {
        origin: [0.0, 1.0, 2.0],
        direction: [0.0, -1.0, 0.0],
    });
    let (enum_name, items) = crate::enums::enum_types().next().expect("an enum");
    round_trip(Variant::Enum(EnumValue {
        enum_name,
        value: items[0].1,
    }));
    round_trip(Variant::ContentId("asset://x".into()));
    round_trip(Variant::PhysicalProperties(
        crate::PhysicalProperties::custom(700.0, 0.3, 0.5, 1.0, 1.0),
    ));
    round_trip(Variant::NumberRange([1.0, 2.0]));
    round_trip(Variant::NumberSequence(vec![
        (0.0, 1.0, 0.0),
        (1.0, 0.0, 0.0),
    ]));
    round_trip(Variant::ColorSequence(vec![(0.0, [1.0, 0.0, 0.0])]));
    round_trip(Variant::Array(vec![Variant::Int(1), Variant::Bool(false)]));
    round_trip(Variant::Map(BTreeMap::from([(
        "a".to_owned(),
        Variant::Int(1),
    )])));
    round_trip(Variant::Instance(Some(7)));
    round_trip(Variant::Instance(None));
}

#[test]
fn unknown_enum_or_tag_is_rejected() {
    assert_eq!(
        variant_from_json(&json!({ "t": "Enum", "v": { "e": "NoSuchEnum", "v": 0 } })),
        None
    );
    assert_eq!(
        variant_from_json(&json!({ "t": "Quaternion", "v": 1 })),
        None
    );
}

#[test]
fn commands_round_trip() {
    let commands = [
        Command::Pause,
        Command::Resume,
        Command::Step { frames: 3 },
        Command::Speed(0.5),
        Command::Snapshot,
        Command::Live { rate: 4.0 },
        Command::Set {
            id: 9,
            values: vec![("Transparency".to_owned(), Variant::Float(0.5))],
        },
        Command::SetComponent {
            id: 9,
            component: "Health".to_owned(),
            field: "current".to_owned(),
            value: crate::instance::ecs::FieldValue::Float(42.0),
        },
        Command::SetAttribute {
            id: 9,
            name: "Squad".to_owned(),
            value: Some(Variant::String("Red".to_owned())),
        },
        Command::SetAttribute {
            id: 9,
            name: "Gone".to_owned(),
            value: None,
        },
        Command::SetTags {
            id: 9,
            tags: vec!["Enemy".to_owned(), "Boss".to_owned()],
        },
        Command::UnloadScene { handle: 3 },
        Command::ReloadScene { handle: 1 },
        Command::Watch { id: Some(4) },
        Command::Solo { id: Some(4) },
        Command::Solo { id: None },
        Command::ScrubCamera { time: Some(2.5) },
        Command::ScrubCamera { time: None },
    ];
    for command in commands {
        assert_eq!(parse(&command_json(&command)), Ok(command.clone()));
    }
}

#[test]
fn speed_and_steps_are_kept_in_range() {
    assert_eq!(
        parse(&json!({ "op": "speed", "value": 100.0 })),
        Ok(Command::Speed(SPEED_RANGE.1))
    );
    assert_eq!(
        parse(&json!({ "op": "step", "frames": 0 })),
        Ok(Command::Step { frames: 1 })
    );
    assert!(parse(&json!({ "op": "explode" })).is_err());
}

#[test]
fn only_control_lines_enter_queue() {
    take_commands();
    assert!(!receive("{\"devtools\":{}}"));
    assert!(receive("{\"inspect\":{\"op\":\"pause\"}}"));
    assert!(receive("{\"inspect\":{\"op\":\"nonsense\"}}"));
    assert_eq!(take_commands(), vec![Command::Pause]);
}

#[test]
fn live_snapshot_preserves_game_ids() {
    let mut world = crate::world::World::new();
    let id = world
        .create_instance(crate::instance::ClassId::Folder)
        .unwrap();
    world.instances_mut().set_name(id, "Live".into()).unwrap();
    let root = world.world_root_id();
    assert!(world.set_instance_parent(id, Some(root)));
    let snapshot = LiveSnapshot::of(&world, 42).unwrap();
    let back = LiveSnapshot::from_bytes(&snapshot.to_bytes()).unwrap();
    assert_eq!(back, snapshot);
    let arena = back.arena().unwrap();
    let node = arena.get(id).expect("the folder under its id");
    assert_eq!(node.name, "Live");
    assert_eq!(node.parent, Some(root));
    assert!(LiveSnapshot::from_bytes(b"nope").is_err());
    assert!(LiveSnapshot::from_bytes(&snapshot.to_bytes()[..20]).is_err());
}
