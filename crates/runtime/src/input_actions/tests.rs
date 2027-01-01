use glam::{Vec2, Vec3};

use super::*;
use crate::input::{ActionEventKind as E, InputEvent, InputState, KEYBOARD};

const DT: f32 = 1.0 / 60.0;

fn code(name: &str) -> u32 {
    crate::enums::enum_item_value("KeyCode", name).unwrap()
}

fn key(input: &mut InputState, name: &str, down: bool) {
    input.note(InputEvent {
        input_type: KEYBOARD,
        state: if down { 0 } else { 2 },
        key_code: code(name),
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    });
}

const ASSETS: &str = r#"{
    "actions": {
        "Jump": { "type": "Button" }, "Move": { "type": "Vector2" }, "Use": { "type": "Button" },
        "Charge": { "type": "Button" }, "Fire": { "type": "Button" }, "Sprint": { "type": "Button" },
        "Dash": { "type": "Button" }, "Menu": { "type": "Button" }, "Look": { "type": "Vector2" }
    },
    "contexts": {
        "Gameplay": {
            "priority": 0, "default": true, "cursor": "locked",
            "mappings": [
                { "action": "Jump", "input": "Key.Space", "triggers": ["Pressed"] },
                { "action": "Move", "input": "Key.W", "modifiers": [{ "Swizzle": "YXZ" }] },
                { "action": "Move", "input": "Key.S", "modifiers": [{ "Swizzle": "YXZ" }, "Negate"] },
                { "action": "Move", "input": "Key.D" },
                { "action": "Move", "input": "Key.A", "modifiers": ["Negate"] },
                { "action": "Use", "input": "Key.E", "triggers": [{ "Hold": 0.5 }] },
                { "action": "Charge", "input": "Key.F", "triggers": [{ "Tap": 0.2 }] },
                { "action": "Fire", "input": "Key.G", "triggers": [{ "Pulse": { "interval": 0.25, "limit": 3 } }] },
                { "action": "Sprint", "input": "Key.LeftShift" },
                { "action": "Dash", "input": "Key.Q", "triggers": [{ "Chord": "Sprint" }] },
                { "action": "Menu", "input": "Key.Escape", "triggers": ["Released"] },
                { "action": "Look", "input": "Mouse.Move", "modifiers": [{ "Scale": 0.5 }] }
            ]
        },
        "Vehicle": {
            "priority": 10, "consume": true, "cursor": "free",
            "mappings": [ { "action": "Use", "input": "Key.Space" } ]
        }
    }
}"#;

fn bindings() -> (InputBindings, InputState) {
    let mut bindings = InputBindings::default();
    bindings.set_assets(InputAssets::from_json(ASSETS, None, "t").unwrap());
    (bindings, InputState::default())
}

fn step(bindings: &mut InputBindings, input: &mut InputState) -> Vec<(String, E)> {
    input.begin_frame();
    let from = input.actions().events().end();
    bindings.step(input, DT);
    input
        .actions()
        .events()
        .since(from)
        .map(|event| (event.action.clone(), event.kind))
        .collect()
}

#[test]
fn strict_asset_load_qualifies_package_names() {
    let assets = InputAssets::from_json(ASSETS, Some("@me/kit"), "t").unwrap();
    assert!(assets.actions.contains_key("@me/kit:Jump"));
    let context = &assets.contexts["@me/kit:Gameplay"];
    assert_eq!(context.mappings[0].action, "@me/kit:Jump");
    assert_eq!(
        context.mappings[9].triggers,
        [Trigger::Chord("@me/kit:Sprint".into())]
    );
    assert!(assets.problems().is_empty());
    for (text, wanted) in [
        (
            r#"{ "actions": { "A": { "type": "Bool" } } }"#,
            "\"type\" is Button",
        ),
        (
            r#"{ "contexts": { "C": { "mappings": [{ "action": "A", "input": "Key.Nope" }] } } }"#,
            "not an input",
        ),
        (
            r#"{ "contexts": { "C": { "mappings": [{ "action": "A", "input": "Key.E", "triggers": ["Wiggle"] }] } } }"#,
            "not a trigger",
        ),
        (
            r#"{ "contexts": { "C": { "cursor": "spinning" } } }"#,
            "free, hidden or locked",
        ),
    ] {
        let error = InputAssets::from_json(text, None, "t").unwrap_err();
        assert!(error.contains(wanted), "{text}: {error}");
    }
    let lonely = InputAssets::from_json(
        r#"{ "contexts": { "C": { "mappings": [{ "action": "A", "input": "Key.E" }] } } }"#,
        None,
        "t",
    )
    .unwrap();
    assert_eq!(lonely.problems(), ["context C maps A, which no action is"]);
}

#[test]
fn keyboard_maps_movement_and_single_jump() {
    let (mut bindings, mut input) = bindings();
    key(&mut input, "W", true);
    key(&mut input, "D", true);
    key(&mut input, "Space", true);
    let events = step(&mut bindings, &mut input);
    assert_eq!(
        input.action("Move").unwrap().value.vector2(),
        Vec2::new(1.0, 1.0)
    );
    assert!(
        events.contains(&("Jump".into(), E::Started))
            && events.contains(&("Jump".into(), E::Triggered))
    );
    assert!(input.action("Jump").unwrap().triggered());
    let events = step(&mut bindings, &mut input);
    assert!(
        events.contains(&("Jump".into(), E::Completed)),
        "{events:?}"
    );
    assert!(
        events.contains(&("Move".into(), E::Triggered)),
        "a mapping with no trigger is Down"
    );
    key(&mut input, "W", false);
    key(&mut input, "S", true);
    step(&mut bindings, &mut input);
    assert_eq!(
        input.action("Move").unwrap().value.vector2(),
        Vec2::new(1.0, -1.0)
    );
    assert_eq!(bindings.cursor(), Some(Cursor::Locked));
}

#[test]
fn holds_taps_pulses_chords_and_releases() {
    let (mut bindings, mut input) = bindings();
    key(&mut input, "E", true);
    let events = step(&mut bindings, &mut input);
    assert!(
        events.contains(&("Use".into(), E::Started))
            && events.contains(&("Use".into(), E::Ongoing))
    );
    let mut triggered = 0;
    for _ in 0..40 {
        triggered += step(&mut bindings, &mut input)
            .iter()
            .filter(|(action, kind)| action == "Use" && *kind == E::Triggered)
            .count();
    }
    assert_eq!(triggered, 1, "a hold fires once");
    key(&mut input, "E", false);
    step(&mut bindings, &mut input);
    key(&mut input, "E", true);
    step(&mut bindings, &mut input);
    key(&mut input, "E", false);
    assert!(step(&mut bindings, &mut input).contains(&("Use".into(), E::Canceled)));

    key(&mut input, "F", true);
    step(&mut bindings, &mut input);
    key(&mut input, "F", false);
    assert!(step(&mut bindings, &mut input).contains(&("Charge".into(), E::Triggered)));

    key(&mut input, "G", true);
    let mut pulses = 0;
    for _ in 0..90 {
        pulses += step(&mut bindings, &mut input)
            .iter()
            .filter(|(action, kind)| action == "Fire" && *kind == E::Triggered)
            .count();
    }
    assert_eq!(pulses, 3);
    key(&mut input, "G", false);

    key(&mut input, "Q", true);
    step(&mut bindings, &mut input);
    assert!(!input.action("Dash").unwrap().triggered());
    key(&mut input, "LeftShift", true);
    step(&mut bindings, &mut input);
    assert!(input.action("Dash").unwrap().triggered());

    key(&mut input, "Escape", true);
    step(&mut bindings, &mut input);
    key(&mut input, "Escape", false);
    assert!(step(&mut bindings, &mut input).contains(&("Menu".into(), E::Triggered)));
}

#[test]
fn priority_context_captures_cursor_and_text_box_captures_keys() {
    let (mut bindings, mut input) = bindings();
    assert!(bindings.add_context("Vehicle", &input, None));
    assert!(!bindings.add_context("Nope", &input, None));
    key(&mut input, "Space", true);
    step(&mut bindings, &mut input);
    assert!(input.action("Use").unwrap().triggered());
    assert!(
        !input.action("Jump").unwrap().held(),
        "the vehicle took Space"
    );
    assert_eq!(bindings.cursor(), Some(Cursor::Free));
    assert_eq!(bindings.active_contexts(), ["Vehicle", "Gameplay"]);
    bindings.remove_context("Vehicle");
    key(&mut input, "Space", false);
    step(&mut bindings, &mut input);
    bindings.set_keyboard_captured(true);
    key(&mut input, "W", true);
    step(&mut bindings, &mut input);
    assert_eq!(
        input.action("Move").unwrap().value.vector2(),
        Vec2::ZERO,
        "the text box has the keys"
    );
    bindings.set_keyboard_captured(false);
    step(&mut bindings, &mut input);
    assert_eq!(input.action("Move").unwrap().value.vector2(), Vec2::Y);
}

fn bench() -> (InputBindings, InputState) {
    let assets = r#"{
        "actions": {
            "Open": { "type": "Button" }, "Leave": { "type": "Button" }, "Let go": { "type": "Button" },
            "Tapped": { "type": "Button" }, "Kept": { "type": "Button" }, "Walk": { "type": "Button" },
            "Fast": { "type": "Button" }
        },
        "contexts": {
            "Gameplay": { "default": true, "mappings": [
                { "action": "Open", "input": "Key.E", "triggers": ["Pressed"] }
            ] },
            "Bench": { "priority": 10, "consume": true, "mappings": [
                { "action": "Leave", "input": "Key.E", "triggers": ["Pressed"] },
                { "action": "Let go", "input": "Key.E", "triggers": ["Released"] },
                { "action": "Tapped", "input": "Key.E", "triggers": [{ "Tap": 0.5 }] },
                { "action": "Kept", "input": "Key.E", "triggers": [{ "Hold": 0.05 }] },
                { "action": "Walk", "input": "Key.W" },
                { "action": "Fast", "input": "Key.W", "triggers": ["Down"] }
            ] }
        }
    }"#;
    let mut bindings = InputBindings::default();
    bindings.set_assets(InputAssets::from_json(assets, None, "t").unwrap());
    (bindings, InputState::default())
}

fn triggered(events: &[(String, E)]) -> Vec<&str> {
    events
        .iter()
        .filter(|(_, kind)| *kind == E::Triggered)
        .map(|(action, _)| action.as_str())
        .collect()
}

#[test]
fn held_key_does_not_press_new_context() {
    let (mut bindings, mut input) = bench();
    for _ in 0..2 {
        key(&mut input, "E", true);
        assert_eq!(triggered(&step(&mut bindings, &mut input)), ["Open"]);
        key(&mut input, "W", true);
        assert!(bindings.add_context("Bench", &input, None));
        for _ in 0..6 {
            assert_eq!(
                triggered(&step(&mut bindings, &mut input)),
                ["Fast", "Walk"],
                "what is held goes on; what waits for a press does not start"
            );
        }
        key(&mut input, "E", false);
        key(&mut input, "W", false);
        assert_eq!(triggered(&step(&mut bindings, &mut input)), [""; 0]);

        key(&mut input, "E", true);
        assert_eq!(triggered(&step(&mut bindings, &mut input)), ["Leave"]);
        assert!(bindings.remove_context("Bench"));
        for _ in 0..3 {
            assert_eq!(
                triggered(&step(&mut bindings, &mut input)),
                [""; 0],
                "the press that left does not open it again"
            );
        }
        key(&mut input, "E", false);
        step(&mut bindings, &mut input);
    }
}

#[test]
fn context_receives_new_key_presses_after_activation() {
    let (mut bindings, mut input) = bench();
    assert!(bindings.add_context("Bench", &input, None));
    key(&mut input, "E", true);
    assert_eq!(triggered(&step(&mut bindings, &mut input)), ["Leave"]);
    assert!(bindings.add_context("Bench", &input, None));
    key(&mut input, "E", false);
    assert_eq!(
        triggered(&step(&mut bindings, &mut input)),
        ["Let go", "Tapped"]
    );
}

#[test]
fn text_box_close_suppresses_held_key_press() {
    let (mut bindings, mut input) = bench();
    bindings.set_keyboard_captured(true);
    key(&mut input, "E", true);
    step(&mut bindings, &mut input);
    bindings.set_keyboard_captured(false);
    assert_eq!(triggered(&step(&mut bindings, &mut input)), [""; 0]);
    key(&mut input, "E", false);
    step(&mut bindings, &mut input);
    key(&mut input, "E", true);
    assert_eq!(triggered(&step(&mut bindings, &mut input)), ["Open"]);
}

#[test]
fn modifiers_shape_value() {
    let mut runtime = MappingRuntime::default();
    let dead_zone = [Modifier::DeadZone {
        lower: 0.2,
        upper: 1.0,
        radial: true,
    }];
    assert_eq!(
        apply_modifiers(Vec3::new(0.1, 0.0, 0.0), &dead_zone, &mut runtime, DT),
        Vec3::ZERO
    );
    let half = apply_modifiers(Vec3::new(0.6, 0.0, 0.0), &dead_zone, &mut runtime, DT);
    assert!((half.x - 0.5).abs() < 1e-5);
    let curved = apply_modifiers(
        Vec3::new(-0.5, 0.0, 0.0),
        &[Modifier::Curve(2.0)],
        &mut runtime,
        DT,
    );
    assert!((curved.x + 0.25).abs() < 1e-5, "the sign is kept");
    let smoothed = apply_modifiers(Vec3::X, &[Modifier::Smoothing(0.1)], &mut runtime, DT);
    assert!(smoothed.x > 0.0 && smoothed.x < 1.0);
    assert_eq!(
        InputSource::parse("Gamepad.LeftStick").unwrap().name(),
        "Gamepad.LeftStick"
    );
    assert_eq!(InputSource::parse("Key.Space").unwrap().name(), "Key.Space");
    assert!(
        InputSource::parse("Mouse.Move").is_some() && InputSource::parse("Elbow.Left").is_none()
    );
}

#[test]
fn per_device_rebindings_round_trip() {
    let (mut bindings, mut input) = bindings();
    assert!(
        bindings
            .rebind("Jump", InputSource::parse("Key.F").unwrap())
            .is_ok()
    );
    assert!(
        bindings
            .rebind("Jump", InputSource::parse("Gamepad.ButtonY").unwrap())
            .is_err(),
        "no pad mapping of Jump"
    );
    assert!(
        bindings
            .rebind("Fly", InputSource::parse("Key.F").unwrap())
            .is_err()
    );
    key(&mut input, "Space", true);
    step(&mut bindings, &mut input);
    assert!(
        !input.action("Jump").unwrap().held(),
        "Space no longer jumps"
    );
    key(&mut input, "Space", false);
    key(&mut input, "F", true);
    step(&mut bindings, &mut input);
    assert!(
        input.action("Jump").unwrap().triggered(),
        "F does, with its Pressed trigger"
    );
    let slot = bindings
        .bindings()
        .into_iter()
        .find(|slot| slot.binding == "Jump")
        .unwrap();
    assert_eq!(
        (slot.source.name(), slot.default.name()),
        ("Key.F".into(), "Key.Space".into())
    );

    let text = user_bindings_to_json(bindings.user_bindings());
    assert_eq!(text, r#"{"Jump":{"keyboard":"Key.F"}}"#);
    assert_eq!(&user_bindings_from_json(&text), bindings.user_bindings());
    assert!(
        user_bindings_from_json(r#"{"Jump":{"keyboard":"Gamepad.ButtonA","elbow":"Key.F"}}"#)
            .is_empty()
    );

    bindings
        .rebind("Jump", InputSource::parse("Key.Space").unwrap())
        .unwrap();
    assert!(bindings.user_bindings().is_empty(), "the game's again");
    bindings
        .rebind("Use", InputSource::parse("Key.R").unwrap())
        .unwrap();
    bindings.set_assets(InputAssets::from_json(ASSETS, None, "t").unwrap());
    assert_eq!(
        bindings
            .bindings()
            .into_iter()
            .find(|slot| slot.binding == "Use")
            .unwrap()
            .source
            .name(),
        "Key.R"
    );
    bindings.reset_bindings(None);
    assert!(bindings.user_bindings().is_empty());
}

#[test]
fn motion_does_not_rebind_to_key() {
    let (mut bindings, mut input) = bindings();
    assert!(
        bindings
            .bindings()
            .iter()
            .all(|slot| slot.binding != "Look"),
        "the mouse's look is not offered"
    );
    assert!(
        bindings
            .rebind("Look", InputSource::parse("Key.D").unwrap())
            .is_err()
    );
    assert!(
        bindings.rebind("Jump", InputSource::MouseMove).is_err(),
        "nor is a motion a key's stand-in"
    );
    bindings.set_user_bindings(user_bindings_from_json(r#"{"Look":{"keyboard":"Key.D"}}"#));
    step(&mut bindings, &mut input);
    input.record(InputRecord::Input {
        event: InputEvent {
            input_type: crate::enums::USER_INPUT_TYPE_MOUSE_MOVEMENT,
            state: 1,
            key_code: 0,
            position: Vec3::ZERO,
            delta: Vec3::new(10.0, 4.0, 0.0),
        },
        processed: false,
    });
    step(&mut bindings, &mut input);
    assert_eq!(
        input.action("Look").unwrap().value.vector2(),
        Vec2::new(5.0, 2.0),
        "the mouse still turns"
    );

    assert!(user_bindings_from_json(r#"{"Jump":{"keyboard":"Mouse.Move"}}"#).is_empty());
    let mut kept = UserBindings::new();
    kept.entry("Jump".to_owned())
        .or_default()
        .insert(Device::KeyboardMouse, InputSource::MouseMove);
    bindings.set_user_bindings(kept);
    key(&mut input, "Space", true);
    step(&mut bindings, &mut input);
    assert!(input.action("Jump").unwrap().held(), "Space still jumps");
}

#[test]
fn glyphs_follow_device_and_pad() {
    let assets = InputAssets::from_json(
        r#"{ "actions": { "Jump": { "type": "Button" }, "Move": { "type": "Vector2" } },
             "contexts": { "Game": { "default": true, "mappings": [
                 { "action": "Jump", "input": "Key.Space" },
                 { "action": "Jump", "input": "Gamepad.ButtonA" },
                 { "action": "Move", "name": "Forward", "input": "Key.W" },
                 { "action": "Move", "name": "Back", "input": "Key.S" } ] } } }"#,
        None,
        "t",
    )
    .unwrap();
    let mut bindings = InputBindings::default();
    bindings.set_assets(assets);
    let glyph = |device, family| bindings.glyph("Jump", device, family).unwrap();
    assert_eq!(glyph(Device::KeyboardMouse, PadFamily::Xbox).text, "Space");
    assert_eq!(
        glyph(Device::KeyboardMouse, PadFamily::Xbox).image,
        "asterune://icon/glyph/key"
    );
    assert_eq!(glyph(Device::Gamepad, PadFamily::Xbox).text, "A");
    assert_eq!(glyph(Device::Gamepad, PadFamily::PlayStation).text, "Cross");
    assert_eq!(
        glyph(Device::Gamepad, PadFamily::PlayStation).image,
        "asterune://icon/glyph/playstation/cross"
    );
    assert_eq!(
        glyph(Device::Gamepad, PadFamily::Switch).text,
        "B",
        "Nintendo's south button"
    );
    assert_eq!(
        bindings
            .glyph("Move", Device::Gamepad, PadFamily::Xbox)
            .unwrap()
            .text,
        "W",
        "no pad mapping: the keyboard's"
    );
    assert!(
        bindings
            .glyph("Fly", Device::Gamepad, PadFamily::Xbox)
            .is_none()
    );
    assert_eq!(
        PadFamily::of_name("Sony Interactive Entertainment DualSense Wireless Controller"),
        PadFamily::PlayStation
    );
    assert_eq!(
        PadFamily::of_name("Nintendo Switch Pro Controller"),
        PadFamily::Switch
    );
    assert_eq!(
        PadFamily::of_name("Xbox Wireless Controller"),
        PadFamily::Xbox
    );
    assert_eq!(PadFamily::of_name("8BitDo SN30"), PadFamily::Generic);

    bindings
        .rebind("Back", InputSource::parse("Key.X").unwrap())
        .unwrap();
    let slots = bindings.bindings();
    let source = |binding: &str| {
        slots
            .iter()
            .find(|slot| slot.binding == binding)
            .unwrap()
            .source
            .name()
    };
    assert_eq!(
        (source("Forward"), source("Back")),
        ("Key.W".into(), "Key.X".into())
    );
}

#[test]
fn vr_and_touch_sources_and_layouts_read() {
    for name in [
        "VR.LeftTrigger",
        "VR.RightGrip",
        "VR.LeftStickPress",
        "VR.RightAim",
        "VR.Head",
        "Touch.Stick",
        "Touch.Button",
    ] {
        assert_eq!(InputSource::parse(name).unwrap().name(), name);
    }
    assert!(
        InputSource::parse("VR.MiddleTrigger").is_none()
            && InputSource::parse("VR.LeftElbow").is_none()
    );
    assert_eq!(
        InputSource::parse("VR.RightTrigger").unwrap().device(),
        Device::Vr
    );
    assert_eq!(
        InputSource::parse("Touch.Button").unwrap().device(),
        Device::Touch
    );
    let assets = InputAssets::from_json(
        r#"{ "actions": { "Move": { "type": "Vector2" }, "Jump": { "type": "Button" } },
             "contexts": { "Touch": { "mappings": [
                 { "action": "Move", "input": "Touch.Stick" },
                 { "action": "Jump", "input": "Touch.Button", "layout": { "offset": [-60, -70], "image": "asterune://icon/jump" } } ] } } }"#,
        None,
        "t",
    )
    .unwrap();
    let mappings = &assets.contexts["Touch"].mappings;
    let stick = mappings[0].layout.as_ref().unwrap();
    assert_eq!(
        (stick.anchor, stick.zone, stick.label.as_str()),
        (Vec2::new(0.0, 1.0), TouchZone::Left, "Move")
    );
    let button = mappings[1].layout.as_ref().unwrap();
    assert_eq!(
        (button.anchor, button.offset, button.zone),
        (
            Vec2::new(1.0, 1.0),
            Vec2::new(-60.0, -70.0),
            TouchZone::Right
        )
    );
    assert_eq!(button.image.as_deref(), Some("asterune://icon/jump"));
    assert!(mappings.iter().all(|mapping| mapping.layout.is_some()));
    let error = InputAssets::from_json(
        r#"{ "contexts": { "C": { "mappings": [{ "action": "A", "input": "Touch.Stick", "layout": { "zone": "middle" } }] } } }"#,
        None,
        "t",
    )
    .unwrap_err();
    assert!(error.contains("left or right"), "{error}");
}
