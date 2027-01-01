use glam::Vec3;

use crate::WorldRef;
use crate::instance::{ClassId, InstanceEventKind};
use crate::schedule::{Frame as ScheduleFrame, Role, ScriptRuntime, ScriptSystem};
use crate::scripting::ScriptHost;
use crate::world::World;
use crate::world_api::*;

fn read_object(
    world: &World,
    id: crate::instance::InstanceId,
) -> Result<ObjectRef<'_>, WorldError> {
    let scene = WorldRead::new(world);
    scene.object(scene.handle::<Object>(id)?)
}

fn world_root(world: &World) -> Handle<Instance> {
    WorldRead::new(world)
        .service(ClassId::World)
        .expect("a World service")
}

#[test]
fn every_class_is_listed() {
    let mut seen: Vec<usize> = ClassId::ALL.iter().map(|class| *class as usize).collect();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), ClassId::ALL.len());
    assert_eq!(
        seen.last().copied(),
        Some(ClassId::ALL.len() - 1),
        "a ClassId is missing from ALL"
    );
}

#[test]
fn handles_are_typed_and_resolve_only_while_alive_in_scene() {
    let mut world = World::new();
    let root = world_root(&world);
    let mut scene = WorldEdit::new(&mut world);
    let part = scene.spawn(Object::block(), root).unwrap();
    assert!(scene.object(part).is_ok());
    let as_object: Handle<Object> = scene.read().handle(part.id()).unwrap();
    assert_eq!(as_object.upcast::<Instance>(), part.upcast::<Instance>());
    assert_eq!(
        scene.read().handle::<Folder>(part.id()),
        Err(WorldError::WrongClass {
            expected: "Folder",
            found: "Object",
            id: part.id()
        })
    );
    let other = World::new();
    assert_eq!(
        WorldRead::new(&other).object(part).err(),
        Some(WorldError::OtherScene)
    );
    scene.instance_mut(part).unwrap().destroy().unwrap();
    assert!(matches!(scene.object(part), Err(WorldError::Gone { .. })));
    assert!(matches!(
        scene.object_mut(part).err(),
        Some(WorldError::Gone { .. })
    ));
}

#[test]
fn edits_validate_and_are_journaled() {
    let mut world = World::new();
    let root = world_root(&world);
    let mut scene = WorldEdit::new(&mut world);
    let part = scene.spawn(Object::block(), root).unwrap();
    scene.world().instances_mut().drain_events();
    let mut edit = scene.object_mut(part).unwrap();
    edit.set_transform(Transform::new(
        Vec3::new(1.0, 2.0, 3.0),
        Quat::from_rotation_y(0.5),
    ))
    .unwrap();
    assert_eq!(
        edit.set_position(Vec3::NAN),
        Err(WorldError::Invalid {
            property: "Position",
            reason: "must be finite".into()
        })
    );
    scene
        .component_mut::<Geometry>(part)
        .unwrap()
        .set_size(Vec3::new(0.0, 4.0, 4.0))
        .unwrap();
    let mut look = scene.component_mut::<Renderable>(part).unwrap();
    look.set_transparency(3.0).unwrap();
    look.set_color(Color::from_rgb(255, 0, 0)).unwrap();
    assert_eq!(
        scene.object(part).unwrap().position(),
        Vec3::new(1.0, 2.0, 3.0)
    );
    assert_eq!(
        scene.component::<Geometry>(part).unwrap().size.x,
        crate::world::MIN_SIZE,
        "sizes are clamped as Astra's are"
    );
    let look = scene.component::<Renderable>(part).unwrap();
    assert_eq!(look.transparency, 1.0);
    assert_eq!(look.color3(), Color::from_rgb(255, 0, 0));
    let changed: Vec<String> = scene
        .world()
        .instances_mut()
        .drain_events()
        .into_iter()
        .filter_map(|event| match event.kind {
            InstanceEventKind::Changed(name) if event.target == part.id() => {
                Some(name.into_owned())
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        changed,
        [
            "Transform",
            "Geometry.Size",
            "Renderable.Transparency",
            "Renderable.Color"
        ]
    );
}

#[test]
fn astra_and_rust_share_property_setters() {
    let journal = |world: &mut World| -> Vec<String> {
        world
            .instances_mut()
            .drain_events()
            .into_iter()
            .filter_map(|event| match event.kind {
                InstanceEventKind::Changed(name) => Some(name.into_owned()),
                _ => None,
            })
            .collect()
    };

    let astra = WorldRef::new(World::new());
    let host = ScriptHost::new(astra.clone(), "SceneParity").unwrap();
    run_checked(
        &host,
        "local p = Object.block() p.Name = 'P' p.Parent = world",
        "setup",
    );
    journal(&mut astra.borrow_mut());
    run_checked(
        &host,
        "local p = world.P \
         p.Transform = Transform.new(1, 2, 3) * Transform.Angles(0, 0.5, 0) \
         p:GetComponent(Geometry).Size = Vector3.new(0, 4, 4) p:GetComponent(Renderable).Transparency = 3 p:RemoveComponent(RigidBody)",
        "edit",
    );
    let astra_changes = journal(&mut astra.borrow_mut());

    let mut native = World::new();
    let root = world_root(&native);
    let mut scene = WorldEdit::new(&mut native);
    let part = scene.spawn(Object::block(), root).unwrap();
    scene
        .instance_mut(part)
        .unwrap()
        .set_name("P".into())
        .unwrap();
    journal(scene.world());
    scene
        .object_mut(part)
        .unwrap()
        .set_transform(
            Transform::from_position(Vec3::new(1.0, 2.0, 3.0)) * Transform::rotation_y(0.5),
        )
        .unwrap();
    scene
        .component_mut::<Geometry>(part)
        .unwrap()
        .set_size(Vec3::new(0.0, 4.0, 4.0))
        .unwrap();
    scene
        .component_mut::<Renderable>(part)
        .unwrap()
        .set_transparency(3.0)
        .unwrap();
    scene
        .object_mut(part)
        .unwrap()
        .remove_component::<RigidBody>()
        .unwrap();
    let native_changes = journal(scene.world());
    assert_eq!(native_changes, astra_changes);

    let astra = astra.borrow();
    let astra_id = astra
        .instances()
        .iter()
        .find(|node| node.name == "P")
        .unwrap()
        .id;
    let (from_astra, from_rust) = (
        astra.object(astra_id).unwrap(),
        native.object(part.id()).unwrap(),
    );
    let (at_astra, at_rust) = (
        astra.world_pose(astra_id).unwrap(),
        native.world_pose(part.id()).unwrap(),
    );
    assert!(at_astra.position.abs_diff_eq(at_rust.position, 1e-5));
    assert!(at_astra.rotation.abs_diff_eq(at_rust.rotation, 1e-5));
    assert_eq!(from_astra.size(), from_rust.size());
    assert_eq!(
        from_astra.renderable.as_ref().unwrap().transparency,
        from_rust.renderable.as_ref().unwrap().transparency
    );
    assert_eq!(from_astra.body.is_none(), from_rust.body.is_none());
}

#[test]
fn rust_and_astra_reject_same_parent() {
    let mut world = World::new();
    let root = world_root(&world);
    let mut scene = WorldEdit::new(&mut world);
    let outer = scene.spawn(Object::block(), root).unwrap();
    let inner = scene.spawn(Object::block(), outer).unwrap();
    let moved = scene
        .instance_mut(outer)
        .unwrap()
        .set_parent(Some(inner.upcast()));
    assert_eq!(
        moved,
        Err(WorldError::Refused {
            operation: "set Parent",
            reason: "an Instance cannot be made a descendant of itself".into()
        })
    );
}

#[test]
fn transform_composes_like_astra() {
    let a = Transform::from_position(Vec3::new(0.0, 0.0, 5.0))
        * Transform::rotation_y(std::f32::consts::FRAC_PI_2);
    let point = a * Vec3::new(0.0, 0.0, -1.0);
    assert!(
        point.abs_diff_eq(Vec3::new(-1.0, 0.0, 5.0), 1e-5),
        "{point}"
    );
    let back = a.inverse() * a;
    assert!(back.position.abs_diff_eq(Vec3::ZERO, 1e-5));
    assert!(a.look_vector().abs_diff_eq(Vec3::new(-1.0, 0.0, 0.0), 1e-5));
}

fn oracle() -> serde_json::Value {
    let frozen = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/oracle/astra-api.json"
    ))
    .expect("the frozen oracle")
    .replace("Color3", "Color")
    .replace("CFrame", "Transform")
    .replace("\"cframe\"", "\"transform\"");
    let mut oracle: serde_json::Value = serde_json::from_str(&frozen).unwrap();
    retype_objects(&mut oracle);
    oracle
}

const REPLACED_BY_OBJECT: &[&str] = &[
    "BasePart",
    "Part",
    "Model",
    "Attachment",
    "SpawnLocation",
    "Seat",
    "VehicleSeat",
    "PVInstance",
    "WedgePart",
    "CornerWedgePart",
    "TrussPart",
    "GeometryPart",
];

fn retype_objects(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                if matches!(key.as_str(), "type" | "valueType" | "returns")
                    && let serde_json::Value::String(text) = item
                {
                    *text = retype(text).replace("Enum.PartType", "Enum.Shape");
                } else {
                    retype_objects(item);
                }
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(retype_objects),
        _ => {}
    }
}

fn retype(text: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if REPLACED_BY_OBJECT.contains(&word.as_str()) {
            out.push_str("Object");
        } else {
            out.push_str(word);
        }
        word.clear();
    };
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            word.push(ch);
        } else {
            flush(&mut word, &mut out);
            out.push(ch);
        }
    }
    flush(&mut word, &mut out);
    out
}

fn oracle_class(oracle: &serde_json::Value, name: &str) -> serde_json::Value {
    let name = match name {
        "Weld" => "WeldConstraint",
        "Environment" => "Lighting",
        "Movement" => "CharacterController",
        name => name,
    };
    oracle["classes"]
        .as_array()
        .unwrap()
        .iter()
        .chain(oracle["dataTypes"].as_array().unwrap())
        .find(|class| class["name"] == name)
        .unwrap_or_else(|| panic!("{name} is in the oracle"))
        .clone()
}

fn oracle_member(class: &serde_json::Value, name: &str) -> Option<serde_json::Value> {
    let name = match name {
        "Object0" => "Part0",
        "Object1" => "Part1",
        "Root" => "RootPart",
        "Seat" if class["name"] == "Character" => "SeatPart",
        "WalkToTarget" => "WalkToPart",
        "LockedToObject" => "LockedToPart",
        "GetObjectsInObject" => "GetPartsInPart",
        "AreTouchingOthers" => "ArePartsTouchingOthers",
        "MaxResults" => "MaxParts",
        "GetBuiltInEnabled" => "GetCoreGuiEnabled",
        "SetBuiltInEnabled" => "SetCoreGuiEnabled",
        "ServerId" => "JobId",
        "RecenterUserHead" => "RecenterUserHeadTransform",
        name => name,
    };
    class["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|member| member["name"] == name)
        .map(|member| {
            serde_json::from_str(&member.to_string().replace("PlaceInfo", "Scene"))
                .expect("the oracle's member reads back")
        })
}

const REVIEWED_WRITABILITY: &[&str] = &[
    "VideoFrame.Resolution",
    "Graphics.QualityLevel",
    "Graphics.AntiAliasing",
];

const REVIEWED_VALUE_TYPES: &[&str] = &[];

const REVIEWED_SIGNATURES: &[&str] = &[
    "UI.SetBuiltInEnabled",
    "BasePart.MakeEditable",
    "TranslationTable.Get",
    "TranslationTable.Keys",
    "TranslationTable.Locales",
    "Instance.IsA",
    "Instance.HasTag",
    "Instance.GetChildren",
    "Instance.GetDescendants",
    "Instance.GetAttributes",
    "Instance.GetTags",
    "Instance.GetDebugId",
];

const REFILED_AS_EVENTS: &[&str] = &["TextBox.Pressed", "TextBox.Released"];

const REVIEWED_SIGNAL_ARGS: &[&str] = &[
    "GuiButton.Pressed",
    "GuiButton.Released",
    "Character.Seated",
    "Prompts.PromptShown",
    "Prompts.PromptHidden",
    "Prompts.PromptButtonHoldBegan",
    "Prompts.PromptButtonHoldEnded",
    "Prompts.PromptTriggered",
    "Prompts.PromptTriggerEnded",
];

const ADDED_AFTER_THE_ORACLE: &[&str] = &[
    "Explosion.Tumble",
    "Explosion.MaxSpin",
    "Graphics.RenderScale",
    "Graphics.FrameCap",
    "Graphics.VSync",
    "Instance.IsDestroyed",
    "Prompts.GetShown",
    "Pose.Scale",
    "GuiObject.Skew",
    "ParticleEmitter.Mesh",
    "ParticleEmitter.CastShadow",
    "Light.VolumetricIntensity",
    "MaterialVariant.DiffuseRoughness",
    "Graphics.Shadows",
    "Graphics.AmbientOcclusion",
    "Graphics.IndirectLight",
    "Graphics.GlobalIllumination",
    "Graphics.VolumetricFog",
    "Graphics.Glow",
    "Graphics.MsaaSamples",
    "Graphics.VSyncMode",
    "Graphics.Upscaler",
    "Replication.GetSimulationSettings",
    "Replication.SetSimulationSettings",
    "Beam.Curve",
    "Http.Stream",
    "Http.WebSocket",
    "Input.DeviceJoined",
    "Player.Device",
    "Player.Control",
    "Player.View",
    "Player.Controlled",
    "Player.Viewed",
    "Player.Focus",
    "Player.ControlChanged",
    "Player.ViewChanged",
    "Player.PlayEmote",
    "Player.EmoteRequested",
    "Camera.ChannelMask",
    "Camera.DefaultBlendTime",
    "Camera.DefaultBlendStyle",
    "Camera.LiveRig",
    "Camera.GenerateImpulse",
    "Audio.Listener",
    "Player.Camera",
    "Movement.Mode",
    "Movement.FaceCamera",
    "Movement.ModeChanged",
    "Movement.Intent",
    "Movement.Launch",
    "Movement.Dash",
    "Movement.Knockback",
    "Movement.AddMove",
    "Movement.CancelMove",
    "Movement.MoveEnded",
    "Movement.MoveTo",
    "Movement.Follow",
    "Movement.GoalEnded",
    "Movement.Mass",
    "Movement.PushStrength",
    "Movement.StandAt",
    "Object.GetStandTransform",
    "Scenes.MainChanged",
    "Player.GetJoinPayload",
    "Players.Joining",
    "Players.GetPlayerFromBody",
    "Chat.Bubble",
    "Chat.GetBubbleAnchor",
    "Prompts.Card",
    "GuiObject.Focusable",
    "GuiObject.FocusOrder",
    "GuiObject.FocusScope",
    "GuiObject.ArrowKeys",
    "GuiObject.ShowFocusRing",
    "GuiObject.FocusRing",
    "GuiObject.NextFocusLeft",
    "GuiObject.NextFocusRight",
    "GuiObject.NextFocusUp",
    "GuiObject.NextFocusDown",
    "GuiObject.ActiveDescendant",
    "GuiObject.AccessibleName",
    "GuiObject.AccessibleDescription",
    "GuiObject.AccessibleRole",
    "GuiObject.AccessibleHidden",
    "GuiObject.AccessibleChecked",
    "GuiObject.AccessibleExpanded",
    "GuiObject.AccessibleSelected",
    "GuiObject.AccessibleValue",
    "GuiObject.AccessibleMin",
    "GuiObject.AccessibleMax",
    "GuiObject.AccessibleText",
    "GuiObject.AccessibleCaret",
    "GuiObject.Focused",
    "GuiObject.FocusLost",
    "GuiObject.ContextRequested",
    "GuiObject.LinkActivated",
    "Text.GetRichTextSize",
    "UI.FocusedObject",
    "UI.FocusVisible",
    "UI.ScreenReaderActive",
    "UI.KeyboardNavigation",
    "UI.FocusRingColor",
    "UI.FocusRingThickness",
    "UI.FocusFirst",
    "UI.Announce",
    "Assets.GetTextureGraphOutput",
    "Materials.GetCredits",
    "Materials.HasPictures",
    "Renderable.MaterialAsset",
    "MaterialVariant.MaterialAsset",
    "World.SampleWater",
];

const RETYPED_SIGNATURES: &[&str] = &["World.AreTouchingOthers"];

#[test]
fn direct_api_families_match_frozen_oracle() {
    use crate::world_api::*;

    let oracle = oracle();
    for (family, concrete) in [
        (&ANIMATION_ASSET, "Animation"),
        (&ANIMATION_GRAPH_DATA, "AnimationGraph"),
        (&ANIMATION_SERVICE_CLIPS, "Animations"),
        (&ANIMATION_SERVICE_QUERIES, "Animations"),
        (&ASSET_SERVICE_CONTENT, "Assets"),
        (&ASSET_SERVICE_PRELOAD, "Assets"),
        (&ASSET_SERVICE_QUERIES, "Assets"),
        (&BILLBOARD_GUI_LAYER, "BillboardGui"),
        (&CAMERA_CONTROL, "Camera"),
        (&CAMERA_SIGNALS, "Camera"),
        (&CHAT_BUBBLES, "Chat"),
        (&COMPONENT_SERVICE_DEFINITIONS, "Components"),
        (&DATA_MODEL_IDENTITY, "DataModel"),
        (&DECAL_FACE, "Decal"),
        (&EXPLOSION_BLAST, "Explosion"),
        (&EXPLOSION_SIGNALS, "Explosion"),
        (&EXPLOSION_SPIN, "Explosion"),
        (&GRAPHICS_SERVICE_QUALITY, "Graphics"),
        (&GUI_BASE2D_GEOMETRY, "Frame"),
        (&GUI_BUTTON_ACTIVATION, "TextButton"),
        (&GUI_BUTTON_BEHAVIOR, "TextButton"),
        (&GUI_BUTTON_PRESS, "TextButton"),
        (&GUI_OBJECT_BEHAVIOR, "Frame"),
        (&GUI_OBJECT_FRAME, "Frame"),
        (&GUI_OBJECT_INPUT, "Frame"),
        (&GUI_OBJECT_FOCUS, "Frame"),
        (&GUI_OBJECT_FOCUS_SIGNALS, "Frame"),
        (&GUI_OBJECT_LINKS, "TextLabel"),
        (&GUI_OBJECT_STATE, "Frame"),
        (&GUI_OBJECT_TEXT_LAYOUT, "TextLabel"),
        (&GUI_OBJECT_TYPOGRAPHY, "TextLabel"),
        (&HTTP_SERVICE_HELPERS, "Http"),
        (&HTTP_SERVICE_QUERIES, "Http"),
        (&HTTP_SERVICE_REQUESTS, "Http"),
        (&INPUT_SERVICE_VIEW, "Input"),
        (&INSTANCE_QUERIES, "Folder"),
        (&KEYFRAME_MARKER_VALUE, "KeyframeMarker"),
        (&KEYFRAME_POSES, "Keyframe"),
        (&KEYFRAME_QUERIES, "Keyframe"),
        (&KEYFRAME_SEQUENCE_CLIP, "KeyframeSequence"),
        (&KEYFRAME_SEQUENCE_QUERIES, "KeyframeSequence"),
        (&LIGHTING_EXPOSURE, "Environment"),
        (&LIGHTING_QUERIES, "Environment"),
        (&LOCALIZATION_SERVICE_LOCALE, "Localization"),
        (&MATERIAL_SERVICE_LIBRARY, "Materials"),
        (&MOTOR6D_JOINT, "Motor6D"),
        (&MOVEMENT_SIMULATION, "Movement"),
        (&MOVEMENT_SIMULATION_QUERIES, "Movement"),
        (&NETWORK_SERVICE_JOINING, "Network"),
        (&NETWORK_SERVICE_LISTENING, "Network"),
        (&NETWORK_SERVICE_TRAFFIC, "Network"),
        (&PARTICLE_EMITTER_BURSTS, "ParticleEmitter"),
        (&PATHFINDING_LINK_ENDS, "PathfindingLink"),
        (&PATHFINDING_SERVICE_PATHS, "Navigation"),
        (&PHYSICS_SERVICE_GROUPS, "Physics"),
        (&PHYSICS_SERVICE_QUERIES, "Physics"),
        (&PLACE_SERVICE_LISTING, "Scenes"),
        (&PLACE_SERVICE_MOVES, "Scenes"),
        (&PLAYERS_ACTIONS, "Players"),
        (&PLAYERS_ROSTER, "Players"),
        (&PLAYERS_SIGNALS, "Players"),
        (&PLAYER_ACCOUNT, "Player"),
        (&PLAYER_ACTIONS, "Player"),
        (&PLAYER_CHAT, "Player"),
        (&PLAYER_CONTROLS, "Player"),
        (&PLAYER_IDENTITY, "Player"),
        (&PLAYER_MOUSE_POINTER, "PlayerMouse"),
        (&PLAYER_MOUSE_SETTINGS, "PlayerMouse"),
        (&PLAYER_MOUSE_SIGNALS, "PlayerMouse"),
        (&PLAYER_NOTICES, "Player"),
        (&PLAYER_QUERIES, "Player"),
        (&PLAYER_SOCIAL, "Player"),
        (&POSE_KEY, "Pose"),
        (&POSE_QUERIES, "Pose"),
        (&PROXIMITY_PROMPT_SERVICE_OPTIONS, "Prompts"),
        (&PROXIMITY_PROMPT_SERVICE_SHOWN, "Prompts"),
        (&PROXIMITY_PROMPT_SERVICE_SIGNALS, "Prompts"),
        (&REMOTE_EVENT_FIRING, "RemoteEvent"),
        (&REMOTE_EVENT_QUERIES, "RemoteEvent"),
        (&REMOTE_EVENT_TRANSPORT, "RemoteEvent"),
        (&REMOTE_FUNCTION_QUERIES, "RemoteFunction"),
        (&REMOTE_FUNCTION_TRANSPORT, "RemoteFunction"),
        (&REPLICATION_SERVICE_QUERIES, "Replication"),
        (&REPLICATION_SERVICE_RULES, "Replication"),
        (&RETARGET_PROFILE_DATA, "RetargetProfile"),
        (&SCENE_FRAME_DRAWING, "SceneFrame"),
        (&SCENE_FRAME_VIEW, "SceneFrame"),
        (&SCROLLING_FRAME_CANVAS, "ScrollingFrame"),
        (&SHADER_EFFECT_PASS, "ShaderEffect"),
        (&SHADER_EFFECT_STATE, "ShaderEffect"),
        (&SOUND_GROUP_MIX, "SoundGroup"),
        (&SOUND_PCM, "Sound"),
        (&SOUND_ROUTING, "Sound"),
        (&SOUND_SERVICE_LISTENER, "Audio"),
        (&SOUND_SERVICE_LISTENING, "Audio"),
        (&SOUND_SERVICE_MIX, "Audio"),
        (&SOUND_STATE, "Sound"),
        (&STATS_ITEM_QUERIES, "StatsItem"),
        (&STATS_ITEM_VALUE, "StatsItem"),
        (&STATS_MEMORY, "Stats"),
        (&STATS_REPORTS, "Stats"),
        (&STORAGE_SERVICE_STORES, "Storage"),
        (&SURFACE_GUI_SURFACE, "SurfaceGui"),
        (&TAG_SERVICE_INDEX, "Tags"),
        (&TEXT_BOX_EDITING, "TextBox"),
        (&TEXT_BOX_PRESS, "TextBox"),
        (&TEXT_BOX_SELECTION, "TextBox"),
        (&TEXT_SERVICE_METRICS, "Text"),
        (&TRANSLATION_TABLE_ENTRIES, "TranslationTable"),
        (&TRANSLATION_TABLE_LOOKUP, "TranslationTable"),
        (&TWEEN_SERVICE_MATH, "Tweens"),
        (&TWEEN_SERVICE_TWEENS, "Tweens"),
        (&VIDEO_FRAME_CONTROL, "VideoFrame"),
        (&VIDEO_FRAME_SIGNALS, "VideoFrame"),
        (&WORLD_CLOCK, "World"),
        (&WORLD_ENVIRONMENT, "World"),
        (&WORLD_QUERIES, "World"),
    ] {
        compare_with_oracle(&oracle, family, concrete);
    }
}

fn agrees_with_the_oracle(family: &asterune_api_meta::Family, concrete: &str) {
    compare_with_oracle(&oracle(), family, concrete);
}

fn compare_with_oracle(
    oracle: &serde_json::Value,
    family: &asterune_api_meta::Family,
    concrete: &str,
) {
    let (class, concrete) = (
        oracle_class(oracle, family.class),
        oracle_class(oracle, concrete),
    );
    for declared in family.members {
        if let asterune_api_meta::Kind::Event { params } = declared.kind {
            if ADDED_AFTER_THE_ORACLE.contains(&declared.id) {
                continue;
            }
            let frozen = oracle_member(&class, declared.astra)
                .or_else(|| oracle_member(&concrete, declared.astra))
                .unwrap_or_else(|| panic!("{} is not in the oracle", declared.id));
            if REFILED_AS_EVENTS.contains(&declared.id) {
                assert_eq!(frozen["kind"], "property", "{}", declared.id);
                continue;
            }
            assert_eq!(frozen["kind"], "event", "{}", declared.id);
            if REVIEWED_SIGNAL_ARGS.contains(&declared.id) {
                continue;
            }
            let frozen_params: Vec<(String, String)> = frozen["parameters"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|param| {
                    (
                        param["name"].as_str().unwrap_or_default().to_owned(),
                        param["type"].as_str().unwrap_or_default().to_owned(),
                    )
                })
                .collect();
            let declared_params: Vec<(String, String)> = params
                .iter()
                .map(|param| (param.name.to_owned(), param.ty.to_owned()))
                .collect();
            assert_eq!(frozen_params, declared_params, "{}", declared.id);
            assert!(
                !declared.docs.is_empty(),
                "{} has documentation",
                declared.id
            );
            continue;
        }
        if ADDED_AFTER_THE_ORACLE.contains(&declared.id) {
            assert!(
                !declared.docs.is_empty(),
                "{} has documentation",
                declared.id
            );
            continue;
        }
        if let asterune_api_meta::Kind::Method {
            params, returns, ..
        } = declared.kind
        {
            let frozen = oracle_member(&class, declared.astra)
                .or_else(|| oracle_member(&concrete, declared.astra))
                .unwrap_or_else(|| panic!("{} is not in the oracle", declared.id));
            assert_eq!(frozen["kind"], "method", "{}", declared.id);
            let frozen_params: Vec<(String, String)> = frozen["parameters"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|param| {
                    (
                        param["name"].as_str().unwrap_or_default().to_owned(),
                        param["type"].as_str().unwrap_or_default().to_owned(),
                    )
                })
                .collect();
            let declared_params: Vec<(String, String)> = params
                .iter()
                .map(|param| (param.name.to_owned(), param.ty.to_owned()))
                .collect();
            if RETYPED_SIGNATURES.contains(&declared.id) {
                assert_eq!(
                    frozen_params.len(),
                    declared_params.len(),
                    "{}",
                    declared.id
                );
            } else if REVIEWED_SIGNATURES.contains(&declared.id) {
                let types = |params: &[(String, String)]| -> Vec<String> {
                    params.iter().map(|(_, ty)| ty.clone()).collect()
                };
                assert_eq!(
                    types(&frozen_params),
                    types(&declared_params),
                    "{}",
                    declared.id
                );
            } else {
                assert_eq!(frozen_params, declared_params, "{}", declared.id);
                assert_eq!(
                    frozen["returns"],
                    returns.unwrap_or("()"),
                    "{}",
                    declared.id
                );
            }
            assert_eq!(
                frozen["threadSafety"],
                crate::api::thread_safety(
                    family.class,
                    declared.astra,
                    crate::api::MemberKind::Method
                )
                .name(),
                "{}",
                declared.id
            );
            assert!(
                !declared.docs.is_empty(),
                "{} has documentation",
                declared.id
            );
            continue;
        }
        let asterune_api_meta::Kind::Property {
            value_type,
            writable,
            replicated,
            ..
        } = declared.kind
        else {
            unreachable!()
        };
        if ADDED_AFTER_THE_ORACLE.contains(&declared.id) {
            continue;
        }
        let frozen = oracle_member(&class, declared.astra)
            .or_else(|| oracle_member(&concrete, declared.astra))
            .unwrap_or_else(|| panic!("{} is not in the oracle", declared.id));
        assert_eq!(frozen["kind"], "property", "{}", declared.id);
        if !REVIEWED_VALUE_TYPES.contains(&declared.id) {
            assert_eq!(frozen["valueType"], value_type, "{}", declared.id);
        }
        if !REVIEWED_WRITABILITY.contains(&declared.id) {
            assert_eq!(frozen["readOnly"], !writable, "{}", declared.id);
        }
        if let Some(saved) = oracle_member(&concrete, declared.astra)
            .filter(|member| member["sources"].to_string().contains("reflection"))
        {
            assert_eq!(saved["replicated"], replicated, "{}", declared.id);
        }
        assert_eq!(declared.id, format!("{}.{}", family.class, declared.astra));
        assert!(
            !declared.docs.is_empty(),
            "{} has documentation",
            declared.id
        );
    }
}

#[test]
fn animation_track_matches_frozen_oracle() {
    let family = crate::world_api::ANIMATION_TRACK;
    assert_eq!(family.class, "AnimationTrack");
    agrees_with_the_oracle(&family, "AnimationTrack");
    for name in ["Name", "TimePosition", "Looped", "Priority"] {
        assert!(family.member(name).is_some(), "{name} is declared");
    }
}

fn character_track(world: &WorldRef, host: &ScriptHost) -> crate::animation::player::TrackId {
    world
        .borrow_mut()
        .add_player_with_body(7, "alice", Vec3::ZERO);
    run_checked(
        host,
        "local h = game:GetService('Players'):GetPlayers()[1].Controlled:GetComponent(Animator) \
         local a = Instance.new('Animation') a.Parent = workspace \
         _G.track = h:LoadAnimation(a) _G.track:Play()",
        "track",
    );
    let world = world.borrow();
    let (id, _) = world
        .animations()
        .active_tracks()
        .next()
        .expect("the track Astra plays");
    id
}

#[test]
fn animation_track_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    character_track(&world, &host);
    let names: Vec<String> = crate::world_api::ANIMATION_TRACK
        .members
        .iter()
        .map(|member| format!("{:?}", member.astra))
        .collect();
    run_checked(
        &host,
        &format!(
            "local t = _G.track \
             for _, name in ipairs({{{}}}) do local value = t[name] t[name] = value assert(t[name] == value, name) end \
             assert(not pcall(function() t.Priority = Enum.Material.Plastic end), 'only a priority')",
            names.join(", ")
        ),
        "surface",
    );
}

#[test]
fn track_settings_match_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Track").unwrap();
    let id = character_track(&world, &host);
    run_checked(
        &host,
        "_G.track.Priority = Enum.AnimationPriority.Action2 _G.track.TimePosition = -4",
        "astra",
    );
    {
        let world = world.borrow();
        let track = TrackRef::of(&world, id).unwrap();
        assert_eq!(track.priority(), AnimationPriority::Action2);
        assert_eq!(track.time_position(), 0.0, "clamped as Rust's write is");
    }
    {
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let mut track = scene.track_mut(id).unwrap();
        track.set_looped(true).unwrap();
        track.set_name("Wave".into()).unwrap();
        track.set_priority(AnimationPriority::Core).unwrap();
    }
    run_checked(
        &host,
        "assert(_G.track.Looped == true) assert(_G.track.Name == 'Wave') \
         assert(_G.track.Priority == Enum.AnimationPriority.Core)",
        "rust",
    );
}

#[test]
fn gui_object_style_matches_frozen_oracle() {
    let family = crate::world_api::GUI_OBJECT_STYLE;
    assert_eq!(family.class, "GuiObject");
    agrees_with_the_oracle(&family, "Frame");
    agrees_with_the_oracle(&family, "TextLabel");
    for name in [
        "AnchorPoint",
        "BackgroundColor",
        "BackgroundTransparency",
        "ZIndex",
        "LayoutOrder",
        "CornerRadius",
        "BorderSizePixel",
    ] {
        assert!(family.member(name).is_some(), "{name} is declared");
    }
}

#[test]
fn gui_object_style_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    let names: Vec<String> = crate::world_api::GUI_OBJECT_STYLE
        .members
        .iter()
        .map(|member| format!("{:?}", member.astra))
        .collect();
    run_checked(
        &host,
        &format!(
            "local f = Instance.new('Frame') local t = Instance.new('TextLabel') t.Parent = f \
             local folder = Instance.new('Folder') \
             for _, name in ipairs({{{}}}) do \
               for _, g in ipairs({{f, t}}) do local value = g[name] g[name] = value assert(g[name] == value, name) end \
               assert(not pcall(function() return folder[name] end), name .. ' is no Folder member') \
             end \
             f.BackgroundTransparency = 0.25 assert(f.BackgroundTransparency == 0.25)",
            names.join(", ")
        ),
        "surface",
    );
}

#[test]
fn gui_style_writes_match_across_runtimes() {
    let journal = |world: &mut World| -> Vec<String> {
        world
            .instances_mut()
            .drain_events()
            .into_iter()
            .filter_map(|event| match event.kind {
                InstanceEventKind::Changed(name) => Some(name.into_owned()),
                _ => None,
            })
            .collect()
    };
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Style").unwrap();
    run_checked(
        &host,
        "local f = Instance.new('Frame') f.Name = 'F' f.Parent = game:GetService('Shared') _G.f = f",
        "setup",
    );
    journal(&mut world.borrow_mut());
    run_checked(
        &host,
        "_G.f.ZIndex = 500 _G.f.BorderSizePixel = -3 _G.f.AnchorPoint = Vector2.new(2, 0.5) \
         assert(not pcall(function() _G.f.BackgroundTransparency = 0/0 end))",
        "astra",
    );
    let astra_changes = journal(&mut world.borrow_mut());
    let frame = {
        let world = world.borrow();
        let read = WorldRead::new(&world);
        let shared = read.service(ClassId::Shared).unwrap();
        let id = world
            .instances()
            .find_first_child(shared.id(), "F", false)
            .expect("the frame");
        let gui = GuiRef::of(&world, id).unwrap();
        assert_eq!(gui.z_index(), 100, "clamped");
        assert_eq!(gui.border_size_pixel(), 0);
        assert_eq!(gui.anchor_point(), glam::Vec2::new(1.0, 0.5));
        id
    };
    {
        let mut world = world.borrow_mut();
        let mut edit = GuiMut::unchecked(&mut world, frame);
        edit.set_z_index(500).unwrap();
        edit.set_border_size_pixel(-3).unwrap();
        edit.set_anchor_point(glam::Vec2::new(2.0, 0.5)).unwrap();
        assert!(edit.set_background_transparency(f32::NAN).is_err());
        edit.set_background_color(Color::new(0.25, 0.5, 2.0))
            .unwrap();
    }
    let mut rust_changes = journal(&mut world.borrow_mut());
    assert_eq!(rust_changes.pop().as_deref(), Some("BackgroundColor"));
    assert_eq!(rust_changes, astra_changes);
    run_checked(
        &host,
        "local c = _G.f.BackgroundColor assert(c.R == 0.25 and c.G == 0.5 and c.B == 1)",
        "read",
    );
}

#[test]
fn world_dispatches_remote_events() {
    use asterune_game_protocol::RemoteValue;
    let mut world = World::new();
    let shared = WorldRead::new(&world).service(ClassId::Shared).unwrap();
    let mut scene = WorldEdit::new(&mut world);
    let remote: Handle<RemoteEvent> = scene.create(shared).unwrap();
    scene
        .fire_server(remote, vec![RemoteValue::Bool(true)])
        .unwrap();
    scene.fire_client(remote, 7, Vec::new()).unwrap();
    let sent = world.drain_remote_messages();
    assert_eq!(sent.len(), 2);
    assert!(sent[0].to_server && sent[0].player_id.is_none());
    assert!(!sent[1].to_server && sent[1].player_id == Some(7));

    world.receive_remote_event(remote.id(), Some(7), vec![RemoteValue::Number(3.0)]);
    let (events, cursor) = WorldRead::new(&world).remote_events_since(0);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].player, Some(7));
    assert!(
        WorldRead::new(&world)
            .remote_events_since(cursor)
            .0
            .is_empty()
    );
}

#[test]
fn offline_game_receives_local_remotes() {
    use asterune_game_protocol::RemoteValue;
    let mut world = World::new();
    let shared = WorldRead::new(&world).service(ClassId::Shared).unwrap();
    let (remote, function, call) = {
        let mut scene = WorldEdit::new(&mut world);
        let remote: Handle<RemoteEvent> = scene.create(shared).unwrap();
        let function: Handle<crate::world_api::RemoteFunction> = scene.create(shared).unwrap();
        scene.answer_invocations(function);
        scene
            .fire_server(remote, vec![RemoteValue::text("hello")])
            .unwrap();
        scene
            .fire_all_clients(remote, vec![RemoteValue::from(2.0)])
            .unwrap();
        scene.fire_client(remote, 9, Vec::new()).unwrap();
        let call = scene.invoke_server(function, vec![RemoteValue::from(20.0)]);
        (remote, function, call)
    };
    world.deliver_local_remotes(Some(1));
    let (events, _) = WorldRead::new(&world).remote_events_since(0);
    let heard: Vec<_> = events
        .iter()
        .map(|event| (event.remote, event.player))
        .collect();
    assert_eq!(
        heard,
        [(remote.id(), Some(1)), (remote.id(), None)],
        "player 9's is nobody's here"
    );
    assert_eq!(events[0].arguments[0].as_str(), Some("hello"));
    let (calls, _) = WorldRead::new(&world).invocations_since(0);
    assert_eq!(calls.len(), 1);
    assert_eq!((calls[0].remote, calls[0].player), (function.id(), Some(1)));
    let doubled = calls[0].arguments[0].as_number().unwrap() * 2.0;
    WorldEdit::new(&mut world).answer(calls[0].call, Ok(vec![RemoteValue::from(doubled)]));
    world.deliver_local_remotes(Some(1));
    let (results, _) = WorldRead::new(&world).invocation_results_since(0);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].call, call, "the caller's own call ID");
    assert_eq!(results[0].result, Ok(vec![RemoteValue::Number(40.0)]));
    assert!(
        world.drain_remote_messages().is_empty(),
        "nothing is left for a host"
    );
}

#[test]
fn screen_gui_layer_matches_frozen_oracle() {
    let family = crate::world_api::SCREEN_GUI_LAYER;
    assert_eq!(family.class, "ScreenGui");
    agrees_with_the_oracle(&family, "ScreenGui");
    for name in ["DisplayOrder", "IgnoreGuiInset"] {
        assert!(family.member(name).is_some(), "{name} is declared");
    }
}

#[test]
fn screen_gui_layer_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    let names: Vec<String> = crate::world_api::SCREEN_GUI_LAYER
        .members
        .iter()
        .map(|member| format!("{:?}", member.astra))
        .collect();
    run_checked(
        &host,
        &format!(
            "local g = Instance.new('ScreenGui') local b = Instance.new('BillboardGui') \
             for _, name in ipairs({{{}}}) do local value = g[name] g[name] = value assert(g[name] == value, name) \
             assert(not pcall(function() return b[name] end), name .. ' is not a BillboardGui member') end \
             g.DisplayOrder = 7 assert(g.DisplayOrder == 7)",
            names.join(", ")
        ),
        "surface",
    );
}

#[test]
fn screen_gui_layer_writes_match_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Layer").unwrap();
    run_checked(
        &host,
        "local g = Instance.new('ScreenGui') g.Name = 'G' g.Parent = game:GetService('Shared') \
         g.DisplayOrder = 4 g.IgnoreGuiInset = true",
        "astra",
    );
    let id = {
        let world = world.borrow();
        let shared = WorldRead::new(&world).service(ClassId::Shared).unwrap();
        let id = world
            .instances()
            .find_first_child(shared.id(), "G", false)
            .unwrap();
        let layer = ScreenGuiRef::of(&world, id).unwrap();
        assert_eq!(layer.display_order(), 4);
        assert!(layer.ignore_gui_inset());
        id
    };
    ScreenGuiMut::unchecked(&mut world.borrow_mut(), id)
        .set_display_order(9)
        .unwrap();
    run_checked(
        &host,
        "assert(game:GetService('Shared').G.DisplayOrder == 9)",
        "read",
    );
    let folder = {
        let mut world = world.borrow_mut();
        let shared = WorldRead::new(&world).service(ClassId::Shared).unwrap();
        let mut scene = WorldEdit::new(&mut world);
        let folder: Handle<Folder> = scene.create(shared).unwrap();
        folder.id()
    };
    assert!(
        ScreenGuiMut::unchecked(&mut world.borrow_mut(), folder)
            .set_display_order(1)
            .is_err()
    );
}

#[test]
fn gui_object_layout_matches_frozen_oracle() {
    let family = crate::world_api::GUI_OBJECT_LAYOUT;
    assert_eq!(family.class, "GuiObject");
    agrees_with_the_oracle(&family, "Frame");
    agrees_with_the_oracle(&family, "TextButton");
    for name in ["Size", "Position", "Visible", "Active"] {
        assert!(family.member(name).is_some(), "{name} is declared");
    }
}

#[test]
fn gui_object_layout_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    let names: Vec<String> = crate::world_api::GUI_OBJECT_LAYOUT
        .members
        .iter()
        .map(|member| format!("{:?}", member.astra))
        .collect();
    run_checked(
        &host,
        &format!(
            "local f = Instance.new('Frame') local b = Instance.new('TextButton') \
             for _, name in ipairs({{{}}}) do \
               for _, g in ipairs({{f, b}}) do local value = g[name] g[name] = value assert(g[name] == value, name) end \
             end \
             f.Size = UDim2.new(0.5, 10, 0, 20) assert(f.Size == UDim2.new(0.5, 10, 0, 20)) \
             local billboard = Instance.new('BillboardGui') \
             billboard.Size = UDim2.new(0, 100, 0, 50) assert(billboard.Size == UDim2.new(0, 100, 0, 50)) \
             billboard.Active = true assert(billboard.Active == true) \
             assert(not pcall(function() return Instance.new('Folder').Size end), 'no Folder member')",
            names.join(", ")
        ),
        "surface",
    );
}

#[test]
fn sound_playback_matches_frozen_oracle() {
    let family = crate::world_api::SOUND_PLAYBACK;
    assert_eq!(family.class, "Sound");
    agrees_with_the_oracle(&family, "Sound");
    for name in ["Asset", "Volume", "PlaybackSpeed", "Looped"] {
        assert!(family.member(name).is_some(), "{name} is declared");
    }
}

#[test]
fn sound_playback_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    let names: Vec<String> = crate::world_api::SOUND_PLAYBACK
        .members
        .iter()
        .map(|member| format!("{:?}", member.astra))
        .collect();
    run_checked(
        &host,
        &format!(
            "local s = Instance.new('Sound') \
             for _, name in ipairs({{{}}}) do local value = s[name] s[name] = value assert(s[name] == value, name) end \
             s.Volume = 0.25 assert(s.Volume == 0.25) s.Looped = true assert(s.Looped) \
             assert(not pcall(function() s.Volume = 0/0 end), 'not finite') \
             local g = Instance.new('SoundGroup') g.Volume = 0.5 assert(g.Volume == 0.5) \
             assert(not pcall(function() return Instance.new('Folder').Volume end))",
            names.join(", ")
        ),
        "surface",
    );
}

#[test]
fn tween_plays_without_vm() {
    use crate::schedule::{Frame, FrameHost, HostSystem, Role, run_frame};
    struct Bare(WorldRef);
    impl FrameHost for Bare {
        fn scripts(&self) -> Option<&dyn crate::schedule::ScriptRuntime> {
            None
        }
        fn world(&self) -> &WorldRef {
            &self.0
        }
        fn run(&mut self, _: HostSystem, _: &mut Frame) {}
    }
    let world = WorldRef::new(World::new());
    let part = {
        let mut world = world.borrow_mut();
        let root = world_root(&world);
        let mut scene = WorldEdit::new(&mut world);
        let part = scene.spawn(Object::block().anchored(), root).unwrap();
        scene
            .tween(
                part,
                TweenInfo {
                    time: 1.0,
                    style: "Linear",
                    ..TweenInfo::default()
                },
                vec![("Renderable.Transparency", TweenValue::Number(1.0))],
            )
            .unwrap();
        part
    };
    let mut host = Bare(world.clone());
    let frame = |host: &mut Bare| {
        let mut frame = Frame::new(0.1, Role::Solo)
            .with_world_step(0.1, crate::world::SimulationAuthority::Standalone);
        run_frame(host, &mut frame);
    };
    for _ in 0..5 {
        frame(&mut host);
    }
    let halfway = world
        .borrow()
        .object(part.id())
        .unwrap()
        .renderable
        .as_ref()
        .unwrap()
        .transparency;
    assert!((halfway - 0.5).abs() < 0.11, "half way: {halfway}");
    let mut completed = false;
    let mut cursor = 0;
    for _ in 0..8 {
        frame(&mut host);
        let world = world.borrow();
        let (events, next) = WorldRead::new(&world).tween_events_since(cursor);
        cursor = next;
        completed |= events
            .iter()
            .any(|event| event.state == PlaybackState::Completed);
    }
    assert_eq!(
        world
            .borrow()
            .object(part.id())
            .unwrap()
            .renderable
            .as_ref()
            .unwrap()
            .transparency,
        1.0
    );
    assert!(completed, "its completion is reported");
    assert_eq!(world.borrow().active_tween_count(), 0, "and it is freed");
}

fn bare_frames(world: &WorldRef, frames: usize) {
    use crate::schedule::{Frame, FrameHost, HostSystem, Role, run_frame};
    struct Bare(WorldRef);
    impl FrameHost for Bare {
        fn scripts(&self) -> Option<&dyn crate::schedule::ScriptRuntime> {
            None
        }
        fn world(&self) -> &WorldRef {
            &self.0
        }
        fn run(&mut self, _: HostSystem, _: &mut Frame) {}
    }
    let mut host = Bare(world.clone());
    for _ in 0..frames {
        let mut frame = Frame::new(1.0 / 60.0, Role::Solo)
            .with_world_step(1.0 / 60.0, crate::world::SimulationAuthority::Standalone);
        run_frame(&mut host, &mut frame);
    }
}

#[cfg(feature = "navigation")]
#[test]
fn pathfinding_works_without_vm() {
    let world = WorldRef::new(World::new());
    let path = {
        let mut world = world.borrow_mut();
        let root = world_root(&world);
        let mut scene = WorldEdit::new(&mut world);
        scene
            .spawn(
                Object::block()
                    .anchored()
                    .size(Vec3::new(60.0, 1.0, 60.0))
                    .at(Vec3::new(0.0, -0.5, 0.0)),
                root,
            )
            .unwrap();
        let path = scene.create_path(NavAgent::default());
        scene
            .compute_path(path, Vec3::new(-10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0))
            .unwrap();
        path
    };
    let mut status = None;
    let mut cursor = 0;
    for _ in 0..600 {
        bare_frames(&world, 1);
        let world = world.borrow();
        let (events, next) = WorldRead::new(&world).path_events_since(cursor);
        cursor = next;
        status = status.or(events.iter().find_map(|event| match event.kind {
            PathEventKind::Completed { status, .. } if event.path == path => Some(status),
            _ => None,
        }));
        if status.is_some() {
            break;
        }
        drop(world);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(status, Some(NavStatus::Success));
    let world = world.borrow();
    let scene = WorldRead::new(&world);
    let found = scene.path(path).unwrap();
    assert_eq!(found.status, NavStatus::Success);
    assert!(found.waypoints.len() >= 2);
    assert_eq!(
        world.path_request_count(),
        0,
        "a Rust request is freed when it ends"
    );
}

#[test]
#[cfg(feature = "terrain")]
fn terrain_edit_runs_without_vm() {
    use crate::instance::terrain::TerrainMaterial;
    let world = WorldRef::new(World::new());
    let job = {
        let mut world = world.borrow_mut();
        let terrain = world.terrain_id().expect("a world has its terrain");
        let mut scene = WorldEdit::new(&mut world);
        scene.edit_terrain_async(
            terrain,
            std::sync::Arc::new(|field, _| {
                let half = glam::IVec2::splat(64);
                asterune_game_core::terrain::landscape::flat(
                    field,
                    -half,
                    half,
                    3.0,
                    TerrainMaterial::GRASS,
                );
            }),
        )
    };
    let mut ended = None;
    let mut cursor = 0;
    for _ in 0..600 {
        bare_frames(&world, 1);
        let world = world.borrow();
        let (events, next) = WorldRead::new(&world).terrain_job_events_since(cursor);
        cursor = next;
        ended = ended.or(events.into_iter().find(|event| event.job == job));
        if ended.is_some() {
            break;
        }
    }
    let ended = ended.expect("the job ends");
    assert_eq!(ended.status, TerrainJobStatus::Done);
    let world = world.borrow();
    assert!(world.terrain_job(job).is_none(), "and is freed");
    let height = WorldRead::new(&world)
        .terrain()
        .unwrap()
        .get_height(5.0, 5.0);
    assert_eq!(height.unwrap(), Some(3.0));
}

#[test]
fn content_preloads_without_vm() {
    let mut world = World::new();
    let ids = vec!["asset://images/one.png".to_owned()];
    let batch = WorldEdit::new(&mut world)
        .preload_content(&ids)
        .unwrap()
        .expect("nothing is cached yet");
    assert!(
        WorldEdit::new(&mut world)
            .preload_content(&["https://example.test/a.png".to_owned()])
            .is_err(),
        "only the game's own assets"
    );
    assert_eq!(
        WorldEdit::new(&mut world).asset_status("asset://images/one.png"),
        AssetStatus::Loading
    );
    let requests = world.drain_content_requests();
    assert_eq!(requests.len(), 1);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize(24, 0);
    world.complete_content_request(
        &requests[0],
        Ok(crate::session::ContentResponse {
            bytes: png.clone(),
            content_type: Some("image/png".to_owned()),
        }),
    );
    let (events, _) = WorldRead::new(&world).content_events_since(0);
    assert_eq!(events, vec![ContentPreloaded { batch }]);
    let mut scene = WorldEdit::new(&mut world);
    assert_eq!(
        scene.asset_status("asset://images/one.png"),
        AssetStatus::Loaded
    );
    assert_eq!(
        scene
            .cached_content("asset://images/one.png")
            .unwrap()
            .bytes,
        png
    );
    assert_eq!(
        scene.preload_content(&ids).unwrap(),
        None,
        "cached: no wait"
    );
}

#[test]
fn collider_contact_fields_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = Object.block() p.Parent = world \
         local collider, look = p:GetComponent(Collider), p:GetComponent(Renderable) \
         for _, name in ipairs({'CanQuery', 'CanTouch'}) do \
             assert(collider[name] == true, name) collider[name] = false assert(collider[name] == false, name) \
         end \
         look.CastShadow = false assert(look.CastShadow == false) \
         collider.Massless = true assert(collider.Massless == true and look.CastShadow == false) \
         local changed = 0 collider:GetPropertyChangedSignal('CanTouch'):Connect(function() changed += 1 end) \
         collider.CanTouch = true collider.CanTouch = true \
         _G.changed = changed",
        "surface",
    );
}

#[test]
fn collider_writes_are_journaled_from_rust() {
    let world = WorldRef::new(World::new());
    let part = {
        let mut world = world.borrow_mut();
        let root = world_root(&world);
        WorldEdit::new(&mut world)
            .spawn(Object::block(), root)
            .unwrap()
    };
    let before = world.borrow().instances().global_mutation_revision();
    {
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        scene
            .component_mut::<Collider>(part)
            .unwrap()
            .set_can_touch(false)
            .unwrap();
    }
    let after_rust = world.borrow().instances().global_mutation_revision();
    assert!(after_rust > before, "the Rust write is journaled");
    let world_ref = world.borrow();
    assert!(
        !WorldRead::new(&world_ref)
            .component::<Collider>(part)
            .unwrap()
            .can_touch
    );
}

#[test]
fn gui_object_text_matches_frozen_oracle() {
    let family = crate::world_api::GUI_OBJECT_TEXT;
    for concrete in ["TextLabel", "TextButton", "TextBox"] {
        agrees_with_the_oracle(&family, concrete);
    }
    for name in ["Text", "TextSize", "TextColor"] {
        assert!(family.member(name).is_some(), "{name} is declared");
    }
}

#[test]
fn gui_object_text_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "for _, class in ipairs({'TextLabel', 'TextButton', 'TextBox'}) do \
             local t = Instance.new(class) \
             t.Text = 'hello' assert(t.Text == 'hello', class) \
             t.TextSize = 20 assert(t.TextSize == 20, class) \
             t.TextColor = Color.new(1, 0, 0) assert(t.TextColor == Color.new(1, 0, 0), class) \
             local ok, err = pcall(function() t.TextSize = 0/0 end) \
             assert(not ok and tostring(err):find('TextSize expects a number'), tostring(err)) \
             local changed = 0 t:GetPropertyChangedSignal('Text'):Connect(function() changed += 1 end) \
             t.Text = 'x' t.Text = 'x' task.wait() \
         end \
         assert(not pcall(function() return Instance.new('Frame').TextSize end), 'a Frame has no TextSize')",
        "surface",
    );
}

#[test]
fn gui_object_image_matches_frozen_oracle() {
    let family = crate::world_api::GUI_OBJECT_IMAGE;
    for concrete in ["ImageLabel", "ImageButton"] {
        agrees_with_the_oracle(&family, concrete);
    }
    for name in ["Image", "ImageColor"] {
        assert!(family.member(name).is_some(), "{name} is declared");
    }
}

#[test]
fn gui_object_image_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "for _, class in ipairs({'ImageLabel', 'ImageButton'}) do \
             local i = Instance.new(class) \
             i.Image = 'asset://images/a.png' assert(i.Image == 'asset://images/a.png', class) \
             i.ImageColor = Color.new(0, 1, 0) assert(i.ImageColor == Color.new(0, 1, 0), class) \
         end \
         local frame = Instance.new('Frame') \
         local child = Instance.new('Folder') child.Name = 'Image' child.Parent = frame \
         assert(frame.Image == child, 'a child named Image') \
         local holder = Instance.new('Folder') \
         local size = Instance.new('Folder') size.Name = 'TextSize' size.Parent = holder \
         assert(holder.TextSize == size, 'a child named TextSize')",
        "surface",
    );
}

#[test]
fn screen_gui_toggle_matches_frozen_oracle() {
    let family = crate::world_api::SCREEN_GUI_TOGGLE;
    assert_eq!(family.class, "ScreenGui");
    agrees_with_the_oracle(&family, "ScreenGui");
    for name in ["Enabled"] {
        assert!(family.member(name).is_some(), "{name} is declared");
    }
}

#[test]
fn screen_gui_toggle_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local g = Instance.new('ScreenGui') \
         assert(g.Enabled == true) \
         g.Enabled = false \
         assert(g.Enabled == false) \
         assert(not pcall(function() return g.ResetOnSpawn end), 'nothing respawns a screen') \
         local fired = 0 g:GetPropertyChangedSignal('Enabled'):Connect(function() fired += 1 end) \
         g.Enabled = true \
         local b = Instance.new('BillboardGui') b.Enabled = false assert(b.Enabled == false) \
         local p = Object.block() \
         local l = Instance.new('PointLight') l.Parent = p l.Enabled = false assert(l.Enabled == false) \
         local e = Instance.new('ParticleEmitter') e.Enabled = false assert(e.Enabled == false)",
        "surface",
    );
}

#[test]
fn camera_view_matches_frozen_oracle() {
    let family = crate::world_api::CAMERA_VIEW;
    assert_eq!(family.class, "Camera");
    agrees_with_the_oracle(&family, "Camera");
    for name in ["Focus", "FieldOfView", "HeadLocked", "ViewDistance"] {
        assert!(family.member(name).is_some(), "{name} is declared");
    }
}

#[test]
fn camera_view_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local c = Instance.new('Camera') c.Parent = world \
         c.FieldOfView = 500 assert(c.FieldOfView == 120) c.FieldOfView = 60 assert(c.FieldOfView == 60) \
         c.HeadLocked = false assert(c.HeadLocked == false) \
         c.Focus = Transform.new(1, 2, 3) assert(c.Focus.Position == Vector3.new(1, 2, 3)) \
         local ok, err = pcall(function() c.ViewDistance = 0/0 end) \
         assert(not ok and tostring(err):find('ViewDistance must be a finite number of metres'), tostring(err)) \
         c.ViewDistance = 300 assert(c.ViewDistance == 300) \
         c.Name = 'Cam'",
        "surface",
    );
    let mut world = world.borrow_mut();
    let camera = world
        .instances()
        .iter()
        .find(|node| node.name == "Cam")
        .map(|node| node.id)
        .unwrap();
    let camera: Handle<Camera> = WorldRead::new(&world).handle(camera).unwrap();
    let mut scene = WorldEdit::new(&mut world);
    scene
        .camera_mut(camera)
        .unwrap()
        .set_field_of_view(0.0)
        .unwrap();
    assert_eq!(scene.camera(camera).unwrap().field_of_view(), 1.0);
    assert!(
        scene
            .camera_mut(camera)
            .unwrap()
            .set_view_distance(f32::NAN)
            .is_err()
    );
}

#[test]
fn saved_properties_resolve_by_name() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = Object.block() p.Parent = world \
         local l = Instance.new('PointLight') l.Name = 'Lamp' l.Parent = p \
         _G.changed = 0 l:GetPropertyChangedSignal('Brightness'):Connect(function() _G.changed += 1 end)",
        "make",
    );
    {
        let mut world = world.borrow_mut();
        let lamp = world
            .instances()
            .iter()
            .find(|node| node.name == "Lamp")
            .map(|node| node.id)
            .unwrap();
        let lamp: Handle<Instance> = WorldRead::new(&world).handle(lamp).unwrap();
        let mut scene = WorldEdit::new(&mut world);
        scene
            .set_property(lamp, "Brightness", Variant::Float(3.5))
            .unwrap();
        assert_eq!(
            scene.property(lamp, "Brightness").unwrap(),
            Variant::Float(3.5)
        );
        assert!(
            scene
                .set_property(lamp, "Brightness", Variant::String("bright".into()))
                .is_err(),
            "the type is checked"
        );
        assert!(
            scene
                .set_property(lamp, "NoSuchThing", Variant::Bool(true))
                .is_err()
        );
    }
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        "local l = world:FindFirstChild('Lamp', true) assert(l.Brightness == 3.5, l.Brightness) \
         assert(_G.changed == 1, _G.changed)",
        "read",
    );
}

#[test]
fn geometry_and_renderable_accept_rust_and_astra_enums() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = Object.block() p.Name = 'Ball' p.Parent = world \
         p:GetComponent(Renderable).Material = Enum.Material.Glow assert(p:GetComponent(Renderable).Material == Enum.Material.Glow) \
         p:GetComponent(Renderable).Material = 'Grass' assert(p:GetComponent(Renderable).Material == Enum.Material.Grass) \
         p:GetComponent(Geometry).Size = Vector3.new(1, 2, 3) p:GetComponent(Geometry).Shape = Enum.Shape.Ball \
         assert(p:GetComponent(Geometry).Shape == Enum.Shape.Ball and p:GetComponent(Geometry).Size == Vector3.new(1, 2, 3), 'an uneven ball is an ellipsoid') \
         assert(not pcall(function() p:GetComponent(Renderable).Material = Enum.Shape.Ball end)) \
         assert(not pcall(function() p:GetComponent(Geometry).Shape = 'Teapot' end), 'not a PartType')",
        "surface",
    );
    let mut world = world.borrow_mut();
    let ball = world
        .instances()
        .iter()
        .find(|node| node.name == "Ball")
        .map(|node| node.id)
        .unwrap();
    let mut scene = WorldEdit::new(&mut world);
    let ball: Handle<Object> = scene.read().handle(ball).unwrap();
    scene
        .component_mut::<Renderable>(ball)
        .unwrap()
        .set_material(crate::world_api::Material::named("Wood").unwrap())
        .unwrap();
    assert_eq!(
        scene
            .component::<Renderable>(ball)
            .unwrap()
            .material_kind()
            .name(),
        "Wood"
    );
    let root = scene.world_root();
    let wedge = scene.spawn(Object::wedge(), root).unwrap();
    scene
        .component_mut::<Geometry>(wedge)
        .unwrap()
        .set_shape(Shape::Ball)
        .unwrap();
    let geometry = scene.component::<Geometry>(wedge).unwrap();
    assert_eq!(geometry.shape(), Some(Shape::Ball));
    let wedge_size = crate::world_api::Geometry::default().size;
    assert_eq!(geometry.size, wedge_size, "a shape change keeps the size");
}

#[test]
fn lighting_environment_matches_frozen_oracle() {
    let family = crate::world_api::LIGHTING_ENVIRONMENT;
    assert_eq!(family.class, "Environment");
    agrees_with_the_oracle(&family, "Environment");
    for name in [
        "Brightness",
        "Ambient",
        "OutdoorAmbient",
        "FogColor",
        "FogStart",
        "FogEnd",
        "ClockTime",
        "GeographicLatitude",
        "GlobalShadows",
        "Outlines",
    ] {
        assert!(family.member(name).is_some(), "{name} is declared");
    }
}

#[test]
fn lighting_environment_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local L = world.Environment or Instance.new('Environment', world) \
         L.ClockTime = 30 assert(L.ClockTime == 24) L.ClockTime = 14 assert(L.ClockTime == 14) \
         L.Brightness = 0/0 assert(L.Brightness == L.Brightness, 'NaN is ignored') \
         L.Brightness = 2 assert(L.Brightness == 2) \
         L.Ambient = Color.new(2, 0, 0) assert(L.Ambient == Color.new(1, 0, 0)) \
         L.FogEnd = 500 assert(L.FogEnd == 500) L.GlobalShadows = true assert(L.GlobalShadows == true)",
        "surface",
    );
    {
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let environment = scene.active_environment().expect("the script made one");
        scene
            .environment_mut(environment)
            .unwrap()
            .set_clock_time(6.5)
            .unwrap();
        assert_eq!(
            scene.read().environment(environment).unwrap().brightness(),
            2.0
        );
    }
    run_checked(
        &host,
        "assert((world.Environment or Instance.new('Environment', world)).ClockTime == 6.5)",
        "read",
    );
}

#[test]
fn player_settings_match_frozen_oracle() {
    let family = crate::world_api::PLAYER_SETTINGS;
    assert_eq!(family.class, "Player");
    agrees_with_the_oracle(&family, "Player");
    assert!(
        family.member("DisplayName").is_some(),
        "DisplayName is declared"
    );
}

#[test]
fn player_settings_match_api_registry() {
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_standing(7, "alice", Vec3::ZERO);
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = game:GetService('Players'):GetPlayers()[1] \
         p.DisplayName = 'Alice' assert(p.DisplayName == 'Alice')",
        "surface",
    );
    let mut world = world.borrow_mut();
    let mut scene = WorldEdit::new(&mut world);
    scene
        .player_mut(7)
        .unwrap()
        .set_display_name("A.".into())
        .unwrap();
    assert_eq!(scene.player(7).unwrap().display_name(), "A.");
    assert!(scene.player(8).is_err(), "no such player");
}

#[test]
fn gravity_is_project_setting() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local physics = game:GetService('Settings').Physics \
         physics.Gravity = 5000 assert(physics.Gravity == 1000) physics.Gravity = 20 assert(physics.Gravity == 20) \
         physics.GravityDirection = Vector3.new(0, -2, 0)",
        "surface",
    );
    let world = world.borrow();
    assert_eq!(world.gravity, 20.0);
    assert_eq!(world.gravity_direction, Vec3::NEG_Y, "kept a unit vector");
}

#[test]
fn sound_spatial_matches_frozen_oracle() {
    let family = crate::world_api::SOUND_SPATIAL;
    assert_eq!(family.class, "Sound");
    agrees_with_the_oracle(&family, "Sound");
    for name in [
        "PlaybackPosition",
        "RolloffMinDistance",
        "RolloffMaxDistance",
    ] {
        assert!(family.member(name).is_some(), "{name} is declared");
    }
}

#[test]
fn sound_spatial_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local s = Instance.new('Sound') s.Parent = world \
         s.RolloffMaxDistance = 10 s.RolloffMinDistance = 20 \
         assert(s.RolloffMinDistance == 20 and s.RolloffMaxDistance == 20, 'the max follows') \
         assert(not pcall(function() s.RolloffMinDistance = 0/0 end), 'not finite') \
         s.PlaybackPosition = 1.5 assert(s.PlaybackPosition == 1.5) \
         local v = Instance.new('VideoFrame') v.RolloffMinDistance = 8 assert(v.RolloffMinDistance == 8)",
        "surface",
    );
}

#[test]
fn face_instance_look_matches_frozen_oracle() {
    let family = crate::world_api::FACE_INSTANCE_LOOK;
    for concrete in ["Decal"] {
        agrees_with_the_oracle(&family, concrete);
    }
    for name in ["Texture", "Transparency"] {
        assert!(family.member(name).is_some(), "{name} is declared");
    }
}

#[test]
fn face_instance_look_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local part = Object.block() part.Parent = world \
         local d = Instance.new('Decal') d.Parent = part \
         d.Texture = 'asset://images/a.png' assert(d.Texture == 'asset://images/a.png') \
         d.Transparency = 3 assert(d.Transparency == 1) \
         d.MetersPerTileU = 2 assert(d.MetersPerTileU == 2) \
         local b = Instance.new('Beam') b.Texture = 'asset://images/b.png' assert(b.Texture == 'asset://images/b.png')",
        "surface",
    );
}

#[test]
fn light_output_matches_frozen_oracle() {
    let family = crate::world_api::LIGHT_OUTPUT;
    for concrete in ["PointLight", "SpotLight", "SurfaceLight"] {
        agrees_with_the_oracle(&family, concrete);
    }
    for name in ["Brightness", "Range", "Color", "Shadows"] {
        assert!(family.member(name).is_some(), "{name} is declared");
    }
}

#[test]
fn light_output_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local part = Object.block() part.Parent = world \
         for _, class in ipairs({'PointLight', 'SpotLight', 'SurfaceLight'}) do \
             local l = Instance.new(class) l.Parent = part \
             l.Brightness = 3 assert(l.Brightness == 3, class) l.Brightness = -1 assert(l.Brightness == 0, class) \
             l.Range = 12 assert(l.Range == 12, class) \
             l.Color = Color.new(1, 0, 0) assert(l.Color == Color.new(1, 0, 0), class) \
             l.Shadows = true assert(l.Shadows == true, class) \
         end \
         local s = Instance.new('SpotLight') s.Angle = 45 assert(s.Angle == 45) \
         local c = world.Environment or Instance.new('Environment', world):AddComponent(ColorCorrection) c.Brightness = 0.25 assert(c.Brightness == 0.25) \
         local e = Instance.new('ParticleEmitter') e.Rate = 7 assert(e.Rate == 7)",
        "surface",
    );
}

#[test]
fn explosion_blast_matches_frozen_oracle() {
    let family = crate::world_api::EXPLOSION_BLAST;
    assert_eq!(family.class, "Explosion");
    agrees_with_the_oracle(&family, "Explosion");
}

#[test]
fn explosion_blast_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local e = Instance.new('Explosion') \
         e.BlastRadius = 500 assert(e.BlastRadius == 100) e.BlastRadius = 4 assert(e.BlastRadius == 4) \
         e.BlastPressure = -1 assert(e.BlastPressure == 0) \
         e.DestroyJointRadiusPercent = 2 assert(e.DestroyJointRadiusPercent == 1)",
        "surface",
    );
}

#[cfg(feature = "navigation")]
#[test]
fn every_declared_family_is_listed() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../runtime/src/world_api");
    let mut declared = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let text = std::fs::read_to_string(entry.unwrap().path()).unwrap_or_default();
        for line in text.lines() {
            let trimmed = line.trim_start();
            if let Some(rest) = line.split("family = \"").nth(1)
                && !trimmed.starts_with("//")
            {
                declared.insert(rest.split('"').next().unwrap().to_owned());
            }
        }
    }
    let listed: std::collections::BTreeSet<String> = crate::world_api::FAMILIES
        .iter()
        .map(|family| family.name.to_owned())
        .collect();
    assert_eq!(
        listed.len(),
        crate::world_api::FAMILIES.len(),
        "listed once each"
    );
    assert_eq!(declared, listed);
}

fn family_instance(family: &asterune_api_meta::Family) -> String {
    match family.name {
        "base_part.placement"
        | "base_part.contact"
        | "base_part.surface"
        | "base_part.physics"
        | "base_part.mass"
        | "base_part.look"
        | "base_part.collision"
        | "base_part.frame"
        | "base_part.mesh" => {
            "(function() local p = Object.block() p.Parent = world return p end)()".into()
        }
        "base_part.geometry" => "(function() local p = Object.block() p.Parent = world \
             return p:MakeEditable() end)()"
            .into(),
        "animation.track" => "(function() local a = Instance.new('Animation') \
             local h = game:GetService('Players'):GetPlayers()[1].Controlled:GetComponent(Animator) \
             return h:LoadAnimation(a) end)()"
            .into(),
        "player.settings" | "player.identity" | "player.profile" | "player.controls"
        | "player.account" => {
            "game:GetService('Players'):GetPlayers()[1]".into()
        }
        "lighting.environment" | "lighting.exposure" | "lighting.queries" => {
            "(world.Environment or Instance.new('Environment', world))".into()
        }
        "time.step" | "time.state" => "game:GetService('Time')".into(),
        "players.roster" => "game:GetService('Players')".into(),
        "input_service.view" => "game:GetService('Input')".into(),
        "network_service.traffic"
        | "network_service.listening"
        | "network_service.joining"
        | "network_service.session" => "game:GetService('Network')".into(),
        "world.environment" | "world.clock" | "world.ground" => "world".into(),
        "gui_object.layout"
        | "gui_object.style"
        | "gui_object.behavior"
        | "gui_object.frame"
        | "gui_object.focus"
        | "gui_object.state"
        | "gui_base2d.geometry" => "Instance.new('Frame')".into(),
        "gui_object.text" | "gui_object.typography" | "gui_object.text_layout" => {
            "Instance.new('TextLabel')".into()
        }
        "gui_button.behavior" => "Instance.new('TextButton')".into(),
        "gui_object.image" => "Instance.new('ImageLabel')".into(),
        "light.output" => {
            "(function() local p = Object.block() p.Parent = world \
             local l = Instance.new('PointLight') l.Parent = p return l end)()"
                .into()
        }
        "light.emission" => {
            "(function() local p = Object.block() p.Parent = world \
             local l = Instance.new('SpotLight') l.Parent = p return l end)()"
                .into()
        }
        "face_instance.look" => "(function() local p = Object.block() p.Parent = world \
             local d = Instance.new('Decal') d.Parent = p return d end)()"
            .into(),
        "spawn_location.spawning" => "Instance.new('SpawnLocation')".into(),
        "constraint.base" | "constraint.state" => "Instance.new('HingeConstraint')".into(),
        "sound_effect.base" => "Instance.new('EchoSoundEffect')".into(),
        "bevel_mesh.edges" => "Instance.new('BlockMesh')".into(),
        "proximity_prompt_service.options" => "game:GetService('Prompts')".into(),
        "network_settings.session" | "network_settings.queries" => {
            "game:GetService('Network')".into()
        }
        "sound_service.mix" | "sound_service.listener" => "game:GetService('Audio')".into(),
        "data_model.identity" => "game".into(),
        "instance.identity" | "instance.queries" | "instance.edits" | "instance.signals" => {
            "(function() local f = Instance.new('Folder') f.Parent = world \
             Instance.new('Folder').Parent = f return f end)()"
                .into()
        }
        "gui_service.selection"
        | "gui_service.screen"
        | "gui_service.queries"
        | "gui_service.core"
        | "gui_service.signals" => "game:GetService('UI')".into(),
        "model.look" => "(function() local m = Instance.new('Object') m.Parent = world \
             local p = Object.block() p.Parent = m return m end)()"
            .into(),
        "data_model_mesh.shape" => "Instance.new('SpecialMesh')".into(),
        "terrain.water" | "terrain.extent" => "world.Terrain".into(),
        "vr_service.state" | "vr_service.settings" => "game:GetService('VR')".into(),
        "input_service.devices" => "game:GetService('Input')".into(),
        "graphics_service.quality" => "game:GetService('Graphics')".into(),
        "http_service.helpers" => "game:GetService('Http')".into(),
        "rig_control.base" | "rig_control.chain" | "rig_control.target" => {
            "Instance.new('IKControl')".into()
        }
        _ if matches!(family.class, "Character" | "Movement" | "Health") => format!(
            "(function() local o = Object.block() o.Parent = world return o:AddComponent({}) end)()",
            family.class
        ),
        _ => format!(
            "(function() local ok, service = pcall(function() return game:GetService('{0}') end) \
             if ok and service then return service end return Instance.new('{0}') end)()",
            family.class
        ),
    }
}

const REFUSED_AT_RUN_TIME: &[&str] = &[
    "Character.Jump",
    "Graphics.QualityLevel",
    "Graphics.AntiAliasing",
    "Graphics.VSync",
    "Graphics.FrameCap",
    "Graphics.RenderScale",
    "Graphics.Shadows",
    "Graphics.AmbientOcclusion",
    "Graphics.IndirectLight",
    "Graphics.GlobalIllumination",
    "Graphics.VolumetricFog",
    "Graphics.Glow",
    "Graphics.MsaaSamples",
    "Graphics.VSyncMode",
    "Graphics.Upscaler",
];

#[test]
fn family_properties_round_trip() {
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_with_body(7, "alice", Vec3::ZERO);
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    for family in crate::world_api::FAMILIES {
        if family.name == "physics_settings.sleep"
            || family.name.starts_with("player_mouse.")
            || family.name.starts_with("network_server.")
            || family.name.starts_with("network_client.")
        {
            continue;
        }
        if !family
            .members
            .iter()
            .any(|member| matches!(member.kind, asterune_api_meta::Kind::Property { .. }))
        {
            continue;
        }
        let names: Vec<String> = family
            .members
            .iter()
            .filter_map(|member| match member.kind {
                asterune_api_meta::Kind::Property { value_type, .. }
                    if value_type.starts_with('{')
                        || matches!(
                            value_type,
                            "Translator"
                                | "Scene"
                                | "Scene?"
                                | "PlaceSession"
                                | "MovementIntent"
                                | "any"
                        ) =>
                {
                    None
                }
                asterune_api_meta::Kind::Property { writable, .. } => {
                    let writable = writable
                        && !REFUSED_AT_RUN_TIME
                            .contains(&format!("{}.{}", family.class, member.astra).as_str());
                    Some(format!("{{{:?}, {writable}}}", member.astra))
                }
                asterune_api_meta::Kind::Method { .. } | asterune_api_meta::Kind::Event { .. } => {
                    None
                }
            })
            .collect();
        run_checked(
            &host,
            &format!(
                "local target = {} \
                 for _, entry in ipairs({{{}}}) do \
                     local name, writable = entry[1], entry[2] \
                     local value = target[name] \
                     if writable then \
                         target[name] = value \
                         value = target[name] \
                         target[name] = value \
                     end \
                     assert(target[name] == value, name) \
                 end",
                family_instance(family),
                names.join(", ")
            ),
            family.name,
        );
    }
}

#[test]
fn billboard_gui_placement_matches_frozen_oracle() {
    let family = crate::world_api::BILLBOARD_GUI_PLACEMENT;
    assert_eq!(family.class, "BillboardGui");
    agrees_with_the_oracle(&family, "BillboardGui");
}

fn run_checked(host: &ScriptHost, source: &str, chunk: &str) {
    host.run(source, chunk).unwrap();
    assert_no_script_errors(host, chunk);
}

fn run_internal_checked(host: &ScriptHost, source: &str, chunk: &str) {
    host.run_internal(source, chunk).unwrap();
    assert_no_script_errors(host, chunk);
}

fn assert_no_script_errors(host: &ScriptHost, chunk: &str) {
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == crate::scripting::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{chunk}: {}", errors.join("\n"));
}

#[test]
fn group_pivot_matches_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local m = Instance.new('Object') m.Name = 'Crate' m.Parent = world \
         local p = Object.block() p.Name = 'Box' p.Position = Vector3.new(1, 2, 3) p.Parent = m \
         m:PivotTo(Transform.new(10, 0, 0)) \
         assert((m.Position - Vector3.new(10, 0, 0)).Magnitude < 1e-4) \
         assert((p.Position - Vector3.new(11, 2, 3)).Magnitude < 1e-4, 'the body moved with it') \
         assert(select('#', m:PivotTo(Transform.new(10, 0, 0))) == 0, 'returns nothing') \
         assert(not pcall(function() Instance.new('Folder'):PivotTo(Transform.new()) end)) \
         local empty = Instance.new('Object') empty:PivotTo(Transform.new(0, 1, 0)) \
         assert(empty.Position == Vector3.new(0, 1, 0), 'an empty Object pivots too')",
        "pivot",
    );
    let mut world = world.borrow_mut();
    let find = |world: &World, name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .map(|node| node.id)
            .unwrap()
    };
    let (id, boxed) = (find(&world, "Crate"), find(&world, "Box"));
    let group: Handle<Object> = WorldRead::new(&world).handle(id).unwrap();
    let mut scene = WorldEdit::new(&mut world);
    scene
        .object_mut(group)
        .unwrap()
        .pivot_to(crate::world_api::Transform {
            position: Vec3::new(0.0, 5.0, 0.0),
            rotation: glam::Quat::IDENTITY,
        })
        .unwrap();
    assert!((scene.object(group).unwrap().position() - Vec3::new(0.0, 5.0, 0.0)).length() < 1e-4);
    let boxed = world.world_pose(boxed).unwrap().position;
    assert!(
        (boxed - Vec3::new(1.0, 7.0, 3.0)).length() < 1e-4,
        "{boxed}"
    );
}

#[test]
fn preloading_yields_in_astra_and_waits_in_rust() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local part = Object.block() part.Parent = world \
         local decal = Instance.new('Decal') decal.Texture = 'asset://images/one.png' decal.Parent = part \
         _G.got = {} \
         task.spawn(function() \
             game:GetService('Assets'):Preload({decal, 'asset://images/one.png'}, function(id, status) \
                 table.insert(_G.got, id .. '=' .. status.Name) \
             end) \
             _G.done = true \
         end) \
         assert(not _G.done, 'it waits for the batch')",
        "preload",
    );
    let requests = world.borrow_mut().drain_content_requests();
    assert_eq!(
        requests.len(),
        1,
        "the decal's texture and the ID are one asset"
    );
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize(24, 0);
    world.borrow_mut().complete_content_request(
        &requests[0],
        Ok(crate::session::ContentResponse {
            bytes: png,
            content_type: Some("image/png".to_owned()),
        }),
    );
    host.resume_content_preloads();
    run_checked(
        &host,
        "assert(_G.done) assert(#_G.got == 1 and _G.got[1] == 'asset://images/one.png=Loaded', table.concat(_G.got, ','))",
        "heard",
    );
    let mut world = world.borrow_mut();
    let waits = WorldEdit::new(&mut world)
        .assets_mut()
        .preload(vec![crate::world_api::ContentItem::Id(
            "asset://images/one.png".into(),
        )])
        .unwrap();
    assert_eq!(waits.value, ["asset://images/one.png"]);
    assert_eq!(waits.until, None);
    let waits = WorldEdit::new(&mut world)
        .assets_mut()
        .preload(vec![crate::world_api::ContentItem::Id(
            "asset://images/two.png".into(),
        )])
        .unwrap();
    assert_eq!(
        waits.until.map(|wait| wait.kind),
        Some(crate::world_api::WaitKind::ContentBatch)
    );
}

#[test]
fn preload_waits_for_meshes_without_pictures() {
    let mut world = World::new();
    let block = world.spawn(crate::world_api::Object::block());
    let mesh = world.spawn(crate::world_api::Object::block());
    let object = world.instances_mut().object_mut(mesh).unwrap();
    object.geometry.as_mut().unwrap().source = crate::instance::object::GeometrySource::Mesh(
        Box::new(crate::instance::GeometryComponent::from_shape(
            crate::instance::object::Shape::Block,
            Vec3::ONE,
        )),
    );
    let mut preload = |id| {
        crate::world_api::WorldEdit::new(&mut world)
            .assets_mut()
            .preload(vec![crate::world_api::ContentItem::Instance(id)])
            .unwrap()
    };
    assert!(preload(block).until.is_none(), "nothing to make ready");
    let batch = preload(mesh).until.expect("the mesh is to be made").id;
    let requests = world.drain_picture_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].objects, [mesh]);
    world.complete_picture_request(&requests[0], Vec::new());
    assert!(
        world
            .content_events()
            .since(0)
            .any(|end| end.batch == batch)
    );
}

#[test]
fn preload_includes_imported_model_textures() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Model").unwrap();
    run_checked(
        &host,
        "local model = Instance.new('Folder') model.Name = 'Model' model.Parent = world \
         local piece = Object.block() piece.Name = 'Piece' piece.Parent = model",
        "model",
    );
    {
        let mut world = world.borrow_mut();
        let piece = world.instances().iter().find(|node| node.name == "Piece");
        let piece = piece.unwrap().id;
        let object = world.instances_mut().object_mut(piece).unwrap();
        object.renderable.as_mut().unwrap().surface =
            Some(Box::new(crate::instance::SurfaceAppearanceComponent {
                color_map: "asset://Images/imported/paint.png".to_owned(),
                normal_map: "asset://Images/imported/bumps.png".to_owned(),
                ..Default::default()
            }));
    }
    run_checked(
        &host,
        "_G.got = {} \
         task.spawn(function() \
             game:GetService('Assets'):Preload({ world.Model }, function(id, status) \
                 _G.got[id] = status.Name \
             end) \
             _G.done = true \
         end) \
         assert(not _G.done, 'it waits for the pictures')",
        "preload",
    );
    let requests = world.borrow_mut().drain_picture_requests();
    assert_eq!(requests.len(), 1);
    assert!(
        world.borrow_mut().drain_content_requests().is_empty(),
        "a renderer reads them itself"
    );
    world.borrow_mut().complete_picture_request(
        &requests[0],
        vec![(
            "asset://Images/imported/bumps.png".to_owned(),
            "not found".to_owned(),
        )],
    );
    host.resume_content_preloads();
    run_checked(
        &host,
        "assert(_G.done) \
         assert(_G.got['asset://Images/imported/paint.png'] == 'Loaded') \
         assert(_G.got['asset://Images/imported/bumps.png'] == 'Failed')",
        "heard",
    );
}

#[test]
fn instance_valued_members_from_either_language() {
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_standing(7, "alice", Vec3::ZERO);
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local m = Instance.new('Object') m.Name = 'Cart' m.Parent = world \
         local p = Object.block() p.Name = 'Base' p.Parent = m \
         local rig = m:AddComponent(Animator) \
         assert(rig.SkeletonRoot == nil, 'unset') \
         rig.SkeletonRoot = p \
         assert(rig.SkeletonRoot == p, 'set') \
         assert(not pcall(function() rig.SkeletonRoot = Instance.new('Folder') end), 'folder refused') \
         rig.SkeletonRoot = nil assert(rig.SkeletonRoot == nil, 'cleared') rig.SkeletonRoot = p",
        "references",
    );
    let world = world.borrow();
    let read = WorldRead::new(&world);
    let cart = world
        .instances()
        .iter()
        .find(|node| node.name == "Cart")
        .unwrap()
        .id;
    let cart: Handle<Object> = read.handle(cart).unwrap();
    let base = read
        .component::<Animator>(cart)
        .unwrap()
        .skeleton_root
        .expect("set from Astra");
    assert_eq!(world.node(base).unwrap().name, "Base");
}

#[test]
fn body_physics_from_either_language() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = Object.block() p.Name = 'Crate' p.Parent = world \
         local body = p:GetComponent(RigidBody) \
         body.LinearVelocity = Vector3.new(1, 2, 3) \
         assert(body.LinearVelocity == Vector3.new(1, 2, 3), 'velocity') \
         assert(not pcall(function() body.LinearVelocity = Vector3.new(0/0, 0, 0) end), 'nan refused') \
         body.GravityScale = 0.5 assert(body.GravityScale == 0.5, 'gravity') \
         assert(body.Mass > 0, 'mass ' .. tostring(body.Mass)) \
         assert(select('#', body:ApplyImpulse(Vector3.new(0, 10, 0))) == 0, 'impulse returns nothing') \
         assert(not pcall(function() body:ApplyImpulse(Vector3.new(0/0, 0, 0)) end), 'nan impulse refused') \
         assert(typeof(body:GetVelocityAtPosition(p.Position)) == 'Vector3', 'velocity at')",
        "physics",
    );
    let mut world = world.borrow_mut();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Crate")
        .unwrap()
        .id;
    let part: Handle<Object> = WorldRead::new(&world).handle(id).unwrap();
    let mut scene = WorldEdit::new(&mut world);
    let body = scene.component::<RigidBody>(part).unwrap();
    assert_eq!(body.linear_velocity, Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(body.gravity_scale, 0.5);
    let mut edit = scene.component_mut::<RigidBody>(part).unwrap();
    assert!(edit.set_angular_velocity(Vec3::splat(f32::NAN)).is_err());
    edit.set_angular_velocity(Vec3::Y).unwrap();
    edit.apply_impulse(Vec3::X).unwrap();
    assert!(edit.get().resolved_mass() > 0.0);
}

#[test]
fn text_layout_from_either_language() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local label = Instance.new('TextLabel') label.Name = 'Story' label.Parent = world \
         label.TextWrapped = true assert(label.TextWrapped) \
         label.LineHeight = 9 assert(label.LineHeight == 3, 'clamped') \
         label.LetterSpacing = 2 assert(label.LetterSpacing == 2) \
         label.MaxVisibleGraphemes = -5 assert(label.MaxVisibleGraphemes == -1) \
         label.MaxVisibleGraphemes = 12 \
         assert(not pcall(function() return Instance.new('Frame').TextWrapped end))",
        "text",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Story")
        .unwrap()
        .id;
    let gui = crate::world_api::GuiRef::of(&world, id).unwrap();
    assert!(gui.text_wrapped());
    assert_eq!(gui.max_visible_graphemes(), 12);
}

#[test]
fn sound_control_state_and_signals_match_frozen_oracle() {
    for family in [
        crate::world_api::SOUND_CONTROL,
        crate::world_api::SOUND_STATE,
        crate::world_api::SOUND_SIGNALS,
    ] {
        assert_eq!(family.class, "Sound");
        agrees_with_the_oracle(&family, "Sound");
    }
}

#[test]
fn rust_and_astra_share_sound_playback() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local s = Instance.new('Sound') s.Asset = 'asset://beep' s.Looped = true s.Parent = workspace \
         _G.sound = s _G.heard = {} \
         for _, name in ipairs({'Played', 'Paused', 'Stopped', 'Ended', 'DidLoop'}) do \
           s[name]:Connect(function(id, n) table.insert(_G.heard, name .. ':' .. id .. (n and (':' .. n) or '')) end) \
         end \
         assert(select('#', s:Play()) == 0) assert(s.Playing) \
         s:Pause() assert(not s.Playing) s:Resume() assert(s.Playing) s:Stop() assert(not s.Playing) \
         assert(not pcall(function() s.Playing = true end), 'read-only') \
         assert(not pcall(function() s:PlayAt(0/0) end), 'finite') \
         s:PlayAt(5) assert(s.Playing) \
         assert(table.concat(_G.heard, ',') == 'Played:asset://beep,Paused:asset://beep,Played:asset://beep,Stopped:asset://beep', table.concat(_G.heard, ',')) \
         assert(not pcall(function() Instance.new('Folder'):Play() end), 'folder') \
         local v = Instance.new('VideoFrame') v:Play() assert(v.Playing) v:Pause() assert(not v.Playing)",
        "astra",
    );
    let id = {
        let world = world.borrow();
        world
            .instances()
            .component_ids(crate::instance::ComponentClass::Sound)
            .first()
            .copied()
            .unwrap()
    };
    {
        let mut world = world.borrow_mut();
        if let Some(crate::instance::InstanceComponent::Sound(sound)) =
            world.node_mut(id).map(|node| &mut node.component)
        {
            sound.sound_length = 1.0;
        }
        let handle = WorldRead::new(&world)
            .handle::<crate::world_api::Sound>(id)
            .unwrap();
        let mut edit = WorldEdit::new(&mut world);
        let mut sound = edit.sound_mut(handle).unwrap();
        sound.play().unwrap();
        assert!(sound.get().is_playing());
    }
    ScriptRuntime::run_script_system(
        &host,
        ScriptSystem::Sounds,
        &mut ScheduleFrame::new(1.5, Role::Solo),
    );
    ScriptRuntime::run_script_system(
        &host,
        ScriptSystem::Sounds,
        &mut ScheduleFrame::new(1.0, Role::Solo),
    );
    run_checked(
        &host,
        "local h = table.concat(_G.heard, ',') \
         assert(h:find('Played:asset://beep,DidLoop:asset://beep:1,DidLoop:asset://beep:2$'), h)",
        "heard",
    );
    let world = world.borrow();
    let (events, _) = WorldRead::new(&world).sound_events_since(0);
    let loops: Vec<u32> = events
        .iter()
        .filter_map(|event| crate::world_api::SoundRef::did_loop(event).map(|(_, loops)| loops))
        .collect();
    assert_eq!(loops, [1, 2]);
    let played = events
        .iter()
        .filter(|event| crate::world_api::SoundRef::played(event).is_some())
        .count();
    assert_eq!(played, 3, "Play, Resume and Rust's play (PlayAt is silent)");
}

#[test]
fn settings_registry_matches_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local settings = game:GetService('Settings') \
         settings:Set('Physics.Gravity', 5000) assert(settings:Get('physics.gravity') == 1000, 'clamped') \
         assert(settings.Physics.Gravity == 1000, 'the category agrees') \
         local ok, err = pcall(function() settings:Get('no.such') end) \
         assert(not ok and tostring(err):find('no setting is named no.such'), tostring(err))",
        "surface",
    );
    let world = world.borrow();
    let scene = WorldRead::new(&world);
    assert_eq!(
        scene.setting("Physics.Gravity").unwrap(),
        crate::reflection::Variant::Float(1000.0)
    );
}

#[test]
fn player_list_includes_all_player_names() {
    let mut world = World::new();
    world.add_player_standing(3, "Bea", Vec3::ZERO);
    world.add_player_standing(1, "Avi", Vec3::new(4.0, 0.0, 0.0));
    let read = WorldRead::new(&world);
    assert_eq!(read.players(), [1, 3], "smallest first");
    assert_eq!(read.player_name(1).as_deref(), Some("Avi"));
    assert_eq!(read.player_name(2), None);
}

#[test]
fn touches_and_prompts_work_without_vm() {
    use crate::input::InputEvent;
    use crate::schedule::{Frame, FrameHost, HostSystem, Role, run_frame};
    struct Bare(WorldRef);
    impl FrameHost for Bare {
        fn scripts(&self) -> Option<&dyn crate::schedule::ScriptRuntime> {
            None
        }
        fn world(&self) -> &WorldRef {
            &self.0
        }
        fn run(&mut self, _: HostSystem, _: &mut Frame) {}
    }
    let world = WorldRef::new(World::new());
    let prompt = {
        let mut world = world.borrow_mut();
        world.add_player_standing(1, "Avi", Vec3::new(0.0, 3.0, 2.0));
        world.set_local_player_id(Some(1));
        let root = world_root(&world);
        let mut scene = WorldEdit::new(&mut world);
        let panel = scene
            .spawn(
                Object::block().anchored().at(Vec3::new(0.0, 3.0, 6.0)),
                root,
            )
            .unwrap();
        {
            let mut object = scene.object_mut(panel).unwrap();
            let mut prompt = object.add_component::<ProximityPrompt>().unwrap();
            prompt.set_hold_duration(0.5).unwrap();
            prompt.set_max_activation_distance(10.0).unwrap();
            prompt.set_requires_line_of_sight(false).unwrap();
            prompt.set_action_text("Open".into()).unwrap();
        }
        panel
    };
    let mut host = Bare(world.clone());
    let frame = |host: &mut Bare| {
        let mut frame = Frame::new(0.1, Role::Solo)
            .with_world_step(0.1, crate::world::SimulationAuthority::Standalone);
        run_frame(host, &mut frame);
    };
    frame(&mut host);
    frame(&mut host);
    let (events, cursor) = WorldRead::new(&world.borrow()).prompt_events_since(0);
    assert!(
        events.iter().any(|event| matches!(
            event,
            PromptEvent::Shown { prompt: shown, player: 1, .. } if *shown == prompt.id()
        )),
        "shown to the player in reach: {events:?}"
    );
    assert_eq!(WorldRead::new(&world.borrow()).shown_prompts(), [prompt]);
    assert_eq!(
        WorldRead::new(&world.borrow())
            .object(prompt)
            .unwrap()
            .component::<ProximityPrompt>()
            .unwrap()
            .keyboard_key(),
        "E"
    );

    let e = crate::enums::KEY_CODES
        .iter()
        .find(|(name, _)| *name == "E")
        .unwrap()
        .1;
    world.borrow_mut().dispatch_input(
        InputEvent {
            input_type: 8,
            state: 0,
            key_code: e,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        },
        false,
    );
    assert_eq!(
        WorldRead::new(&world.borrow())
            .object(prompt)
            .unwrap()
            .component::<ProximityPrompt>()
            .unwrap()
            .hold()
            .map(|(player, _)| player),
        Some(PlayerId(1))
    );
    frame(&mut host);
    let (events, cursor) = WorldRead::new(&world.borrow()).prompt_events_since(cursor);
    assert_eq!(
        events,
        [PromptEvent::HoldBegan {
            prompt: prompt.id(),
            player: 1
        }]
    );
    let (mut cursor, mut events) = (cursor, Vec::new());
    for _ in 0..8 {
        frame(&mut host);
        let (more, next) = WorldRead::new(&world.borrow()).prompt_events_since(cursor);
        events.extend(more);
        cursor = next;
    }
    assert!(
        events.contains(&PromptEvent::Triggered {
            prompt: prompt.id(),
            player: 1
        }),
        "the hold lasted: {events:?}"
    );
}

#[test]
fn clicks_are_read_by_cursor() {
    let mut world = World::new();
    world.record_click(42, 7);
    let (clicks, cursor) = WorldRead::new(&world).click_events_since(0);
    assert_eq!(
        clicks,
        [ClickEvent {
            object: 42,
            player_id: 7,
            kind: crate::world_api::ClickKind::Click,
        }]
    );
    assert!(
        WorldRead::new(&world)
            .click_events_since(cursor)
            .0
            .is_empty()
    );
}

#[test]
fn click_reaches_distant_target_within_range() {
    let mut world = World::new();
    let ball = world.spawn(
        Object::ball(12.0)
            .anchored()
            .at(Vec3::new(0.0, 0.0, -100.0)),
    );
    let handle = WorldRead::new(&world).handle::<Object>(ball).unwrap();
    WorldEdit::new(&mut world)
        .object_mut(handle)
        .unwrap()
        .add_component::<Clickable>()
        .unwrap()
        .set_max_activation_distance(95.0)
        .unwrap();
    assert_eq!(
        world.click_along(1, Vec3::ZERO, Vec3::NEG_Z),
        Some((ball, Some(ball)))
    );
    assert_eq!(
        world.click_along(1, Vec3::new(0.0, 0.0, 2.0), Vec3::NEG_Z),
        Some((ball, None))
    );
    assert_eq!(world.click_along(1, Vec3::ZERO, Vec3::Z), None);
}

#[test]
fn click_hover_records_each_change_once() {
    use crate::world_api::ClickKind::{HoverEnter, HoverLeave};
    let mut world = World::new();
    world.add_player(7, "Player");
    assert!(world.set_click_hover(7, Some(1)));
    assert!(!world.set_click_hover(7, Some(1)));
    assert!(world.set_click_hover(8, Some(1)));
    assert!(world.set_click_hover(7, Some(2)));
    world.remove_player(7);
    let (events, _) = WorldRead::new(&world).click_events_since(0);
    let seen: Vec<_> = events
        .iter()
        .map(|event| (event.player_id, event.object, event.kind))
        .collect();
    assert_eq!(
        seen,
        [
            (7, 1, HoverEnter),
            (8, 1, HoverEnter),
            (7, 1, HoverLeave),
            (7, 2, HoverEnter),
            (7, 2, HoverLeave),
        ]
    );
}

fn make_clickable(world: &mut World, id: u64) {
    let handle = WorldRead::new(world).handle::<Object>(id).unwrap();
    WorldEdit::new(world)
        .object_mut(handle)
        .unwrap()
        .add_component::<Clickable>()
        .unwrap()
        .set_max_activation_distance(1000.0)
        .unwrap();
}

#[test]
fn click_passes_only_unseen_sensors_and_water() {
    use crate::instance::object::Recipe;
    let between = Vec3::new(0.0, 0.0, -10.0);
    let clicked = |between: Option<ObjectSpec>, hears: bool| {
        let mut world = World::new();
        let button = world.spawn(Object::block().anchored().at(Vec3::new(0.0, 0.0, -30.0)));
        make_clickable(&mut world, button);
        let between = between.map(|object| world.spawn(object));
        if hears {
            make_clickable(&mut world, between.unwrap());
        }
        let (_, heard) = world.click_along(1, Vec3::ZERO, Vec3::NEG_Z).unwrap();
        heard == Some(button)
    };
    let zone = || Object::recipe(Recipe::TriggerZone).at(between);
    let sensor = || Collider {
        sensor: true,
        ..Collider::default()
    };
    assert!(clicked(None, false));
    assert!(clicked(Some(zone()), false));
    assert!(clicked(Some(zone().size(Vec3::splat(60.0))), false));
    let water = Object::recipe(Recipe::WaterVolume).at(between);
    assert!(clicked(Some(water), false));

    assert!(!clicked(Some(zone()), true), "it hears the click itself");
    let hologram = Object::block().anchored().with(sensor()).at(between);
    assert!(!clicked(Some(hologram.clone()), false), "it is seen");
    assert!(clicked(Some(hologram.transparency(1.0)), false));
    let wall = Object::recipe(Recipe::InvisibleWall).at(between);
    assert!(!clicked(Some(wall), false), "it is solid");
}

#[test]
fn driver_clicks_controls_inside_vehicle_only() {
    let mut world = World::new();
    world.add_player(1, "Driver");
    world.add_player(2, "Bystander");
    let sign = world.spawn(
        Object::block()
            .anchored()
            .size(Vec3::new(20.0, 20.0, 1.0))
            .at(Vec3::new(0.0, 0.0, -30.0)),
    );
    let mut scene = WorldEdit::new(&mut world);
    let root = scene.world_root();
    let car = scene
        .spawn(
            Object::block().anchored().size(Vec3::new(8.0, 2.0, 2.0)),
            root,
        )
        .unwrap();
    let horn = scene
        .spawn(Object::block().anchored().at(Vec3::new(3.0, 0.0, 2.0)), car)
        .unwrap();
    let (car, horn) = (car.id(), horn.id());
    make_clickable(&mut world, car);
    make_clickable(&mut world, horn);
    world.control(1, Some(car)).unwrap();
    let clicked = |player, x| {
        let from = Vec3::new(x, 0.0, 20.0);
        world.click_along(player, from, Vec3::NEG_Z).unwrap()
    };
    assert_eq!(clicked(1, 3.0), (horn, Some(horn)));
    assert_eq!(clicked(2, 3.0), (horn, Some(horn)));
    assert_eq!(clicked(1, -3.0), (sign, None));
    assert_eq!(clicked(2, -3.0), (car, Some(car)));
}

#[test]
fn click_ignores_local_player_body() {
    let mut world = World::new();
    world.add_player_with_body(1, "Player", Vec3::ZERO).unwrap();
    let at = world.player_body_position(1).unwrap();
    let button = world.spawn(
        Object::block()
            .anchored()
            .size(Vec3::splat(4.0))
            .at(at + Vec3::new(0.0, 0.0, -10.0)),
    );
    let from = at + Vec3::new(0.0, 0.0, 10.0);
    let clicked = |player| {
        world
            .click_along(player, from, Vec3::NEG_Z)
            .map(|(object, _)| object)
    };
    assert_eq!(clicked(1), Some(button));
    assert_eq!(clicked(2), world.body_child(1, "Torso"));
}

#[test]
fn custom_component_supports_read_and_write() {
    use crate::native::App;
    fn install(app: &mut App) -> crate::native::Result {
        app.define_component(
            ComponentDef::new("Vitality")
                .field(FieldDef::number("Current", 100.0).min(0.0))
                .field(FieldDef::number("Max", 100.0))
                .on(["Object"]),
        );
        Ok(())
    }
    let mut world = World::new();
    world
        .install_game(crate::native::Role::Solo, &[], install)
        .unwrap();
    let mut scene = WorldEdit::new(&mut world);
    let root = scene.world_root();
    let crate_ = scene.spawn(Object::block(), root).unwrap();
    assert!(!scene.read().has_component(crate_, "Vitality"));
    assert!(
        scene
            .add_component(crate_, "Vitality", &[("Max", FieldValue::Float(150.0))])
            .unwrap()
    );
    assert!(scene.read().has_component(crate_, "Vitality"));
    assert_eq!(
        scene
            .read()
            .component_field(crate_, "Vitality", "Max")
            .unwrap(),
        FieldValue::Float(150.0)
    );
    scene
        .set_component_field(crate_, "Vitality", "Current", FieldValue::Float(-20.0))
        .unwrap();
    assert_eq!(
        scene
            .read()
            .component_field(crate_, "Vitality", "Current")
            .unwrap(),
        FieldValue::Float(0.0),
        "clamped to its minimum"
    );
    assert_eq!(scene.read().with_component("Vitality").len(), 1);
    assert_eq!(scene.read().components_of(crate_), ["Vitality"]);
    assert!(
        scene.add_component(crate_, "Mana", &[]).is_err(),
        "an undefined component is refused"
    );
    assert!(scene.remove_component(crate_, "Vitality").unwrap());
    assert!(scene.read().with_component("Vitality").is_empty());
}

#[test]
#[cfg(feature = "terrain")]
fn particle_bursts_match_across_runtimes() {
    use crate::instance::ParticleComponent;
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = Object.block() p.Parent = world \
         local e = Instance.new('ParticleEmitter') e.Name = 'Sparks' e.Parent = p \
         e:Emit(5) e:Clear() \
         assert(not pcall(function() p:Emit(1) end), 'a part has no Emit') \
         world.Terrain:Clear()",
        "astra",
    );
    let emitter = {
        let world = world.borrow();
        let id = world
            .instances()
            .iter()
            .find(|node| node.name == "Sparks")
            .unwrap()
            .id;
        Handle::<Instance>::new(world.scene_id(), id)
    };
    let mut world = world.borrow_mut();
    let mut scene = WorldEdit::new(&mut world);
    scene.emitter_mut(emitter).unwrap().emit(None).unwrap();
    scene.emitter_mut(emitter).unwrap().clear().unwrap();
    let id = emitter.id();
    let particle = world
        .instances()
        .component::<ParticleComponent>(id)
        .unwrap();
    assert_eq!(particle.emit_request, 21);
    assert_eq!(particle.clear_request, 2);
}

#[test]
fn clones_attributes_and_tags_match_across_runtimes() {
    use crate::reflection::Variant;
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local crate = Instance.new('Object') crate.Name = 'Crate' crate.Parent = world \
         local lid = Object.block() lid.Name = 'Lid' lid.Parent = crate \
         crate:SetAttribute('Loot', 'gold') crate:AddTag('Breakable')",
        "astra",
    );
    {
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let root = scene.world_root();
        let crate_ = scene
            .read()
            .find_first_child::<Object>(root, "Crate")
            .unwrap()
            .unwrap();
        assert_eq!(
            scene
                .read()
                .instance(crate_)
                .unwrap()
                .get_attribute("Loot".into())
                .unwrap(),
            Some(Variant::String("gold".into()))
        );
        assert!(
            scene
                .read()
                .instance(crate_)
                .unwrap()
                .has_tag("Breakable".into())
                .unwrap()
        );
        assert_eq!(scene.get_tagged("Breakable"), [crate_.upcast()]);
        assert_eq!(scene.get_descendants(crate_).of::<Object>().len(), 1);
        let copy = scene.clone_instance(crate_).unwrap();
        scene
            .instance_mut(copy)
            .unwrap()
            .set_name("Copy".into())
            .unwrap();
        scene
            .instance_mut(copy)
            .unwrap()
            .set_parent(Some(root.upcast()))
            .unwrap();
        assert!(
            scene
                .read()
                .instance(copy)
                .unwrap()
                .has_tag("Breakable".into())
                .unwrap(),
            "a copy keeps its tags"
        );
        scene
            .instance_mut(copy)
            .unwrap()
            .set_attribute("Loot".into(), Variant::Int(3))
            .unwrap();
        assert!(
            scene
                .instance_mut(copy)
                .unwrap()
                .set_attribute("ASTLoot".into(), Variant::Int(1))
                .is_err()
        );
        scene
            .instance_mut(copy)
            .unwrap()
            .add_tag("Copied".into())
            .unwrap();
        scene
            .instance_mut(copy)
            .unwrap()
            .add_tag("Copied".into())
            .unwrap();
        assert_eq!(
            scene.read().instance(copy).unwrap().get_tags().unwrap(),
            ["Breakable", "Copied"],
            "a tag is carried once"
        );
    }
    run_checked(
        &host,
        "local copy = world.Copy \
         assert(copy.Lid, 'its children came too') \
         assert(copy:GetAttribute('Loot') == 3) \
         assert(copy:HasTag('Copied')) \
         assert(world.Crate:GetAttribute('Loot') == 'gold', 'the original is untouched')",
        "rust",
    );
}

#[test]
fn vm_free_frame_clears_journal_and_destroyed_instances() {
    use crate::schedule::{Frame, FrameHost, HostSystem, Role, run_frame};
    struct Bare(WorldRef);
    impl FrameHost for Bare {
        fn scripts(&self) -> Option<&dyn crate::schedule::ScriptRuntime> {
            None
        }
        fn world(&self) -> &WorldRef {
            &self.0
        }
        fn run(&mut self, _: HostSystem, _: &mut Frame) {}
    }
    let world = WorldRef::new(World::new());
    let mut host = Bare(world.clone());
    let base = world.borrow().instances().len();
    for _ in 0..50 {
        {
            let mut world = world.borrow_mut();
            let root = world_root(&world);
            let mut scene = WorldEdit::new(&mut world);
            let part = scene.spawn(Object::block(), root).unwrap();
            scene
                .component_mut::<Renderable>(part)
                .unwrap()
                .set_transparency(0.5)
                .unwrap();
            scene.instance_mut(part).unwrap().destroy().unwrap();
        }
        let mut frame = Frame::new(1.0 / 60.0, Role::Solo)
            .with_world_step(1.0 / 60.0, crate::world::SimulationAuthority::Standalone);
        run_frame(&mut host, &mut frame);
    }
    let world = world.borrow();
    let (events, _) = WorldRead::new(&world).instance_events_since(0);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, InstanceEvent::Destroyed { .. })),
        "a Rust game reads what happened: {events:?}"
    );
    assert!(
        world.instances().event_count() < 10,
        "journal: {}",
        world.instances().event_count()
    );
    assert!(
        world.instances().len() <= base + 2,
        "instances: {} (base {base})",
        world.instances().len()
    );
}

#[test]
fn video_steps_without_vm() {
    use crate::reflection::Variant;
    use crate::schedule::{Frame, FrameHost, HostSystem, Role, run_frame};
    struct Bare(WorldRef);
    impl FrameHost for Bare {
        fn scripts(&self) -> Option<&dyn crate::schedule::ScriptRuntime> {
            None
        }
        fn world(&self) -> &WorldRef {
            &self.0
        }
        fn run(&mut self, _: HostSystem, _: &mut Frame) {}
    }
    let world = WorldRef::new(World::new());
    {
        let mut world = world.borrow_mut();
        let ui = world.world_root_id();
        let gui = world.create_instance(ClassId::ScreenGui).unwrap();
        world.instances_mut().set_parent(gui, Some(ui)).unwrap();
        let video = world.create_instance(ClassId::VideoFrame).unwrap();
        world.instances_mut().set_parent(video, Some(gui)).unwrap();
        let clip = format!(
            "file://{}/../video/tests/fixtures/av1-opus.webm",
            env!("CARGO_MANIFEST_DIR")
        );
        let handle = Handle::<Instance>::new(world.scene_id(), video);
        WorldEdit::new(&mut world)
            .set_property(handle, "Asset", Variant::ContentId(clip))
            .unwrap();
    }
    let mut host = Bare(world.clone());
    let started = std::time::Instant::now();
    let mut cursor = 0;
    let mut heard = Vec::new();
    while heard.is_empty() {
        let mut frame = Frame::new(1.0 / 60.0, Role::Solo)
            .with_world_step(1.0 / 60.0, crate::world::SimulationAuthority::Standalone);
        run_frame(&mut host, &mut frame);
        let (events, next) = WorldRead::new(&world.borrow()).video_events_since(cursor);
        cursor = next;
        heard.extend(events.into_iter().map(|(_, event)| event));
        assert!(
            started.elapsed().as_secs() < 10,
            "the video never loaded nor failed"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(
        matches!(heard[0], VideoEvent::Loaded | VideoEvent::LoadFailed(_)),
        "{heard:?}"
    );
}

#[test]
fn rust_place_transitions_match_astra() {
    use crate::world_api::{PlaceDescriptor, PlaceMove};
    let mut world = World::new();
    let place = |key: &str, id: i64, tags: &[&str]| PlaceDescriptor {
        key: key.to_owned(),
        place_id: id,
        name: key.to_owned(),
        summary: String::new(),
        tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
        meta: serde_json::Value::Null,
    };
    world.places_mut().set_game(
        vec![place("lobby", 1, &[]), place("arena", 2, &["pvp"])],
        "lobby",
    );
    world.places_mut().set_arrival(
        Some("arena".to_owned()),
        Some(r#"{"score":3}"#.to_owned()),
        Some("north".to_owned()),
    );
    {
        let scene = WorldRead::new(&world);
        assert_eq!(scene.current_place().key, "lobby");
        assert_eq!(scene.places().len(), 2);
        assert_eq!(
            scene
                .places_tagged("pvp")
                .map(|p| p.key.as_str())
                .collect::<Vec<_>>(),
            ["arena"]
        );
        let arrival = scene.arrival();
        assert_eq!(arrival.origin.map(|p| p.key), Some("arena".to_owned()));
        assert_eq!(arrival.data, Some(serde_json::json!({ "score": 3 })));
        assert_eq!(arrival.spawn.as_deref(), Some("north"));
    }
    let mut scene = WorldEdit::new(&mut world);
    assert!(
        !scene
            .go_to_place("lobby", None, PlaceMove::default())
            .unwrap(),
        "already here"
    );
    let error = scene
        .go_to_place("moon", None, PlaceMove::default())
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("no place 'moon'") && error.contains("lobby, arena"),
        "{error}"
    );
    assert!(
        scene
            .go_to_place(
                "arena",
                Some(serde_json::json!({ "team": "red" })),
                PlaceMove::default()
            )
            .unwrap()
    );
    assert!(
        scene
            .send_to_place(&[1], "arena", None, PlaceMove::default())
            .is_err(),
        "a server's call"
    );
    let (departures, _) = scene.read().place_departures_since(0);
    assert_eq!(departures.len(), 1);
    assert_eq!(departures[0].place.key, "arena");

    let world = WorldRef::new(std::mem::take(&mut world));
    let host = ScriptHost::new(world.clone(), "Places").unwrap();
    run_checked(
        &host,
        "local Scenes = game:GetService('Scenes') \
         assert(Scenes.Current.Key == 'lobby') \
         assert(Scenes.Arrival.score == 3) \
         assert(Scenes:Back({ from = 'astra' }))",
        "places",
    );
    let requests = world.borrow_mut().places_mut().take_requests();
    let keys: Vec<&str> = requests.iter().map(|r| r.place_key.as_str()).collect();
    assert_eq!(keys, ["arena", "arena"], "Rust's go and Astra's Back");
    assert_eq!(requests[0].data_json.as_deref(), Some(r#"{"team":"red"}"#));
    assert_eq!(
        requests[1].data_json.as_deref(),
        Some(r#"{"from":"astra"}"#)
    );
}

#[test]
fn input_settings_match_across_runtimes() {
    use crate::world_api::MouseBehavior;
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local input = game:GetService('Input') \
         input.MouseBehavior = Enum.MouseBehavior.LockCenter \
         input.MouseIconEnabled = false \
         input.GamepadDeadZone = 2 \
         assert(input.MouseBehavior == Enum.MouseBehavior.LockCenter) \
         assert(math.abs(input.GamepadDeadZone - 0.9) < 1e-6, tostring(input.GamepadDeadZone)) \
         assert(not pcall(function() input.MouseBehavior = Enum.CameraBlendStyle.Cut end))",
        "astra writes",
    );
    {
        let world = world.borrow();
        let input = WorldRead::new(&world).input_settings();
        assert_eq!(input.mouse_behavior(), MouseBehavior::LockCenter);
        assert!(!input.mouse_icon_enabled());
        assert!((input.gamepad_dead_zone() - 0.9).abs() < 1e-6);
        assert!(world.input().mouse().is_locked(), "what the host follows");
    }
    {
        let mut world = world.borrow_mut();
        WorldEdit::new(&mut world)
            .input_settings_mut()
            .set_mouse_behavior(MouseBehavior::Default)
            .unwrap();
        WorldEdit::new(&mut world)
            .input_settings_mut()
            .set_mouse_icon_enabled(true)
            .unwrap();
    }
    run_checked(
        &host,
        "local input = game:GetService('Input') \
         assert(input.MouseBehavior == Enum.MouseBehavior.Default) \
         assert(input.MouseIconEnabled == true)",
        "astra reads",
    );
}

#[test]
fn camera_control_matches_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local camera = world.CurrentCamera \
         assert(not pcall(function() camera.DefaultBlendStyle = Enum.MouseBehavior.Default end)) \
         camera:Interpolate(Transform.new(0, 10, 0), Transform.new(0, 0, 0), 2) \
         assert(camera:GetRoll() == 0) camera:SetRoll(1) \
         assert(typeof(camera:GetRenderTransform()) == 'Transform')",
        "astra",
    );
    {
        let world = world.borrow();
        let read = WorldRead::new(&world);
        let id = world.current_camera().unwrap();
        assert!(
            read.camera(read.handle::<crate::world_api::Camera>(id).unwrap())
                .is_ok()
        );
        let interpolation = world
            .instances()
            .component::<crate::instance::CameraComponent>(id)
            .unwrap()
            .interpolation
            .unwrap();
        assert_eq!(interpolation.end_position, glam::Vec3::new(0.0, 10.0, 0.0));
        assert_eq!(interpolation.duration, 2.0);
    }
    let mut world = world.borrow_mut();
    let id = world.current_camera().unwrap();
    let mut scene = WorldEdit::new(&mut world);
    let handle = scene.read().handle::<crate::world_api::Camera>(id).unwrap();
    let mut camera = scene.camera_mut(handle).unwrap();
    camera.stop_interpolation().unwrap();
    let at = camera.get().unwrap().render_transform().unwrap();
    assert!(
        at.position.is_finite() && at.rotation.is_normalized(),
        "{at:?}"
    );
    assert!(
        world
            .instances()
            .component::<crate::instance::CameraComponent>(id)
            .unwrap()
            .interpolation
            .is_none()
    );
}

#[test]
fn gui_behavior_matches_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local b = Instance.new('TextButton') b.Name = 'B' b.Parent = world \
         b.ClipsDescendants = true b.Interactable = false b.AutoButtonColor = false b.Modal = true \
         assert(b.ClipsDescendants and not b.Interactable and not b.AutoButtonColor and b.Modal) \
         local f = Instance.new('Frame') \
         assert(not pcall(function() return f.AutoButtonColor end)) \
         assert(not pcall(function() f.Modal = true end))",
        "astra",
    );
    let mut world = world.borrow_mut();
    let id = world
        .instances()
        .find_first_child(world.world_root_id(), "B", false)
        .unwrap();
    let mut scene = WorldEdit::new(&mut world);
    let handle = scene
        .read()
        .handle::<crate::world_api::GuiObject>(id)
        .unwrap();
    {
        let gui = scene.gui(handle).unwrap();
        assert!(gui.clips_descendants() && !gui.interactable());
        assert!(!gui.auto_button_color() && gui.modal());
    }
    let mut gui = scene.gui_mut(handle).unwrap();
    gui.set_auto_button_color(true).unwrap();
    gui.set_interactable(true).unwrap();
    drop(world);
    run_checked(
        &host,
        "local b = world.B assert(b.AutoButtonColor and b.Interactable)",
        "astra reads",
    );
}

#[test]
fn group_extent_matches_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local m = Instance.new('Object') m.Name = 'M' m.Parent = world \
         local p = Object.block() p:RemoveComponent(RigidBody) p:GetComponent(Geometry).Size = Vector3.new(2, 2, 2) p.Parent = m \
         local box, size = m:GetBoundingBox() \
         assert(typeof(box) == 'Transform' and size == Vector3.new(2, 2, 2), tostring(size)) \
         assert(m:GetExtentsSize() == Vector3.new(2, 2, 2)) \
         assert(m:GetScale() == 1) \
         m:TranslateBy(Vector3.new(10, 0, 0)) \
         assert(math.abs(p.Position.X - 10) < 1e-4, tostring(p.Position)) \
         local empty = Instance.new('Object') \
         assert(not pcall(function() return empty:GetBoundingBox() end))",
        "astra",
    );
    let mut world = world.borrow_mut();
    let id = world
        .instances()
        .find_first_child(world.world_root_id(), "M", false)
        .unwrap();
    let mut scene = WorldEdit::new(&mut world);
    let handle = scene.read().handle::<Object>(id).unwrap();
    let mut group = scene.object_mut(handle).unwrap();
    let (frame, size) = group.get().bounding_box().unwrap();
    assert!((frame.position.x - 10.0).abs() < 1e-4);
    assert_eq!(size, Vec3::splat(2.0));
    group.scale_to(2.0).unwrap();
    assert!((group.get().scale() - 2.0).abs() < 1e-5);
    assert!((group.get().extents_size().unwrap() - Vec3::splat(4.0)).length() < 1e-4);
    drop(world);
    run_checked(
        &host,
        "assert(math.abs(world.M:GetScale() - 2) < 1e-5)",
        "astra reads",
    );
}

fn constraint_tuning_families() -> [&'static asterune_api_meta::Family; 15] {
    [
        &crate::world_api::CYLINDRICAL_CONSTRAINT_TUNING,
        &crate::world_api::HINGE_CONSTRAINT_TUNING,
        &crate::world_api::SPRING_CONSTRAINT_TUNING,
        &crate::world_api::TORSION_SPRING_CONSTRAINT_TUNING,
        &crate::world_api::ROD_CONSTRAINT_TUNING,
        &crate::world_api::ROPE_CONSTRAINT_TUNING,
        &crate::world_api::LINEAR_VELOCITY_TUNING,
        &crate::world_api::PRISMATIC_CONSTRAINT_TUNING,
        &crate::world_api::LINE_FORCE_TUNING,
        &crate::world_api::UNIVERSAL_CONSTRAINT_TUNING,
        &crate::world_api::ALIGN_ORIENTATION_TUNING,
        &crate::world_api::ALIGN_POSITION_TUNING,
        &crate::world_api::ANGULAR_VELOCITY_TUNING,
        &crate::world_api::BALL_SOCKET_CONSTRAINT_TUNING,
        &crate::world_api::VECTOR_FORCE_TUNING,
    ]
}

#[test]
fn constraint_tuning_matches_frozen_oracle() {
    for family in constraint_tuning_families() {
        agrees_with_the_oracle(family, family.class);
        for member in family.members {
            assert!(!member.docs.is_empty(), "{} has documentation", member.id);
        }
    }
}

#[test]
fn constraint_tuning_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    let mut source = String::new();
    for family in constraint_tuning_families() {
        source.push_str(&format!(
            "do local c = Instance.new('{class}') c.Name = '{class}' c.Parent = world\n",
            class = family.class
        ));
        for (index, member) in family.members.iter().enumerate() {
            let asterune_api_meta::Kind::Property { value_type, .. } = member.kind else {
                panic!("{} is a property", member.id);
            };
            let value = match value_type {
                "number" => format!("{}", 0.25 + index as f32),
                "boolean" => "true".to_owned(),
                other => panic!("{} has a {other}", member.id),
            };
            source.push_str(&format!(
                "c.{name} = {value} assert(c.{name} == {value}, '{id}')\n",
                name = member.astra,
                id = member.id
            ));
        }
        source.push_str("end\n");
    }
    run_checked(&host, &source, "surface");

    let mut world = world.borrow_mut();
    let named = |world: &World, name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .map(|node| node.id)
            .unwrap()
    };
    let hinge = named(&world, "HingeConstraint");
    let rope = named(&world, "RopeConstraint");
    let hinge: Handle<Instance> = WorldRead::new(&world).handle(hinge).unwrap();
    let rope: Handle<Instance> = WorldRead::new(&world).handle(rope).unwrap();
    {
        let read = WorldRead::new(&world);
        let order = |family: &asterune_api_meta::Family, name: &str| {
            0.25 + family.members.iter().position(|m| m.astra == name).unwrap() as f32
        };
        let tuned = read.hinge_constraint(hinge).unwrap();
        assert_eq!(
            tuned.target_angle(),
            order(&crate::world_api::HINGE_CONSTRAINT_TUNING, "TargetAngle")
        );
        assert!(tuned.limits_enabled());
        assert!(read.rope_constraint(rope).unwrap().winch_enabled());
        assert!(read.hinge_constraint(rope).is_err());
    }
    let before = world.instances().global_mutation_revision();
    let mut scene = WorldEdit::new(&mut world);
    scene
        .hinge_constraint_mut(hinge)
        .unwrap()
        .set_target_angle(30.0)
        .unwrap();
    scene
        .rope_constraint_mut(rope)
        .unwrap()
        .set_winch_enabled(false)
        .unwrap();
    assert_eq!(
        scene.read().hinge_constraint(hinge).unwrap().target_angle(),
        30.0
    );
    assert!(world.instances().global_mutation_revision() > before);
    drop(world);
    run_checked(
        &host,
        "assert(world.HingeConstraint.TargetAngle == 30) \
         assert(world.RopeConstraint.WinchEnabled == false)",
        "rust writes",
    );
}

#[test]
fn environment_components_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local lighting = world.Environment or Instance.new('Environment', world) \
         local sky = lighting:AddComponent(Sky) \
         sky.SkyboxBk = 'example://1' assert(sky.SkyboxBk == 'example://1') \
         sky.SkyboxRotation = 370 assert(math.abs(sky.SkyboxRotation - 10) < 1e-3) \
         sky.StarCount = 9000 assert(sky.StarCount == 5000) \
         sky.CelestialBodiesShown = false assert(sky.CelestialBodiesShown == false) \
         sky.MoonPhase = 1.25 assert(math.abs(sky.MoonPhase - 0.25) < 1e-6) \
         assert(not pcall(function() sky.SkyBrightness = 0/0 end)) \
         local air = lighting:GetComponent(Atmosphere) or lighting:AddComponent(Atmosphere) \
         air.Density = 2 assert(air.Density == 1) air.Glare = 3 assert(air.Glare == 3) \
         air.Color = Color.new(1, 0, 0) assert(air.Color == Color.new(1, 0, 0)) \
         air.PlanetRadius = 1 assert(air.PlanetRadius == 10) \
         local clouds = lighting:GetComponent(Clouds) or lighting:AddComponent(Clouds) \
         clouds.Enabled = false assert(clouds.Enabled == false) \
         clouds.Scale = 20 assert(clouds.Scale == 10) clouds.Thickness = 1 assert(clouds.Thickness == 56) \
         clouds.Seed = 4.7 assert(clouds.Seed == 5) clouds.Density = 0.5 assert(clouds.Density == 0.5) \
         clouds.WindDirection = Vector3.new(0, 0, 1) assert(clouds.WindDirection == Vector3.new(0, 0, 1)) \
         local fog = Object.fogVolume({ Parent = world }):GetComponent(FogVolume) \
         fog.Shape = Enum.FogVolumeShape.Cylinder assert(fog.Shape == Enum.FogVolumeShape.Cylinder) \
         fog.Anisotropy = 2 assert(math.abs(fog.Anisotropy - 0.9) < 1e-6) \
         fog.Density = -1 assert(fog.Density == 0) fog.Enabled = false assert(fog.Enabled == false) \
         local emitter = Instance.new('ParticleEmitter') \
         emitter.Color = Color.new(0, 1, 0) emitter.Enabled = false \
         assert(emitter.Enabled == false) \
         local card = Instance.new('Frame') \
         local stroke = card:AddComponent(Stroke) stroke.Thickness = 3 assert(stroke.Thickness == 3) \
         local scale = card:AddComponent(Scale) scale.Value = 2 assert(scale.Value == 2) \
         local attractor = Object.empty():AddComponent(ParticleAttractor) \
         assert(attractor.Shape.EnumType == Enum.ParticleAttractorShape) \
         assert(not pcall(function() return sky.Cover end), 'a Sky has no Cover')",
        "surface",
    );
    let mut world = world.borrow_mut();
    let lighting = world.environment_or_new();
    {
        let components = world.environment_components().unwrap();
        assert_eq!(components.sky().unwrap().star_count, 5000);
        assert_eq!(components.clouds().unwrap().scale, 10.0);
    }
    use crate::instance::object::{BuiltinComponent, ComponentKind};
    let Some(BuiltinComponent::Environment(mut sky)) = world
        .instances()
        .builtin_value(lighting, ComponentKind::Sky)
    else {
        panic!("Lighting's Sky");
    };
    if let crate::instance::Environment::Sky(value) = &mut sky.value {
        value.star_count = 12;
    }
    assert!(
        world
            .instances_mut()
            .replace_builtin(lighting, BuiltinComponent::Environment(sky))
    );
    drop(world);
    run_checked(
        &host,
        "local lighting = world.Environment or Instance.new('Environment', world) \
         assert(lighting:GetComponent(Sky).StarCount == 12)",
        "rust writes",
    );
}

fn particle_emitter_families() -> [&'static asterune_api_meta::Family; 5] {
    [
        &crate::world_api::PARTICLE_EMITTER_EMISSION,
        &crate::world_api::PARTICLE_EMITTER_APPEARANCE,
        &crate::world_api::PARTICLE_EMITTER_COLLISION,
        &crate::world_api::PARTICLE_EMITTER_OPERATOR,
        &crate::world_api::PARTICLE_EMITTER_OPERATOR_STATE,
    ]
}

#[test]
fn particle_emitter_families_match_frozen_oracle() {
    for family in particle_emitter_families() {
        agrees_with_the_oracle(family, "ParticleEmitter");
    }
    let oracle = oracle();
    assert!(oracle_member(&oracle_class(&oracle, "ParticleEmitter"), "SecondaryColor").is_none());
}

#[test]
fn particle_emitter_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = Object.block() p.Parent = world \
         local e = Instance.new('ParticleEmitter') e.Name = 'Sparks' e.Parent = p \
         e.Rate = -3 assert(e.Rate == 0) \
         e.Speed = 4 assert(e.SpeedRange.Min == 4 and e.SpeedRange.Max == 4) \
         e.SpeedRange = NumberRange.new(2, 6) assert(e.Speed == 4) \
         e.Lifetime = 3 assert(e.Lifetime == 3) \
         e.Color = Color.new(1, 0, 0) assert(e.ColorSequence.Keypoints[1].Value == Color.new(1, 0, 0)) \
         e.ColorSequence = ColorSequence.new(Color.new(0, 0, 1)) assert(e.Color == Color.new(0, 0, 1)) \
         e.Size = 2 assert(e.SizeSequence.Keypoints[1].Value == 2) \
         e.SizeSequence = NumberSequence.new(5) assert(e.Size == 5) \
         e.TransparencySequence = NumberSequence.new(0.5) \
         assert(e.TransparencySequence.Keypoints[1].Value == 0.5) \
         e.EmissionDirection = Enum.NormalId.Front assert(e.EmissionDirection == Enum.NormalId.Front) \
         e.Acceleration = Vector3.new(0, -9, 0) assert(e.Acceleration == Vector3.new(0, -9, 0)) \
         e.Bounciness = 3 assert(e.Bounciness == 1) \
         assert(not pcall(function() e.LightInfluence = 0/0 end)) \
         e.FlipbookFramerate = NumberRange.new(-1, 8) assert(e.FlipbookFramerate.Min == 0) \
         e.FlipbookLayout = Enum.ParticleFlipbookLayout.Grid4x4 \
         assert(e.FlipbookLayout == Enum.ParticleFlipbookLayout.Grid4x4) \
         e.CollisionMode = Enum.ParticleCollisionMode.Bounce \
         assert(e.CollisionMode == Enum.ParticleCollisionMode.Bounce) \
         local other = Instance.new('ParticleEmitter') other.Parent = p \
         e.SubEmitter = other assert(e.SubEmitter == other) \
         assert(not pcall(function() e.SubEmitter = e end), 'not its own') \
         assert(not pcall(function() e.SubEmitter = p end), 'only an emitter') \
         e.SubEmitter = nil assert(e.SubEmitter == nil) \
         e.SubEmitterCount = 100 assert(e.SubEmitterCount == 64) \
         e.Seed = 4.7 assert(e.Seed == 4) \
         assert(not pcall(function() e.Operator = string.rep('x', 70000) end)) \
         e:SetOperatorParameter(2, Vector3.new(1, 2, 3)) \
         local x, y, z, w = e:GetOperatorParameter(2) \
         assert(x == 1 and y == 2 and z == 3 and w == 0) \
         assert(not pcall(function() e:GetOperatorParameter(99) end)) \
         assert(e.OperatorParameters:find('1') ~= nil) assert(e.OperatorError == nil) \
         local op = Instance.new('ParticleOperator') op.Parent = p \
         e.Shader = op assert(e.Shader == op) \
         assert(not pcall(function() e.Shader = other end), 'only an operator') \
         assert(e.SecondaryColor ~= nil, 'an emitter carries its preset tuning') \
         local a0 = Instance.new('Object') a0.Parent = p \
         local beam = Instance.new('Beam') beam.Parent = p \
         beam.LightEmission = 0.5 assert(beam.LightEmission == 0.5) \
         beam.ZOffset = -1 assert(beam.ZOffset == -1) \
         beam.ColorSequence = ColorSequence.new(Color.new(0, 1, 0)) \
         assert(beam.Color == Color.new(0, 1, 0)) \
         local trail = Instance.new('Trail') trail.Parent = p \
         trail.LightInfluence = 2 assert(trail.LightInfluence == 1) \
         local variant = Instance.new('MaterialVariant') assert(variant.Shader == nil) \
         assert(not pcall(function() return p.Rate end))",
        "surface",
    );
    let emitter: Handle<Instance> = {
        let world = world.borrow();
        let id = world
            .instances()
            .iter()
            .find(|node| node.name == "Sparks")
            .unwrap()
            .id;
        WorldRead::new(&world).handle(id).unwrap()
    };
    let mut world = world.borrow_mut();
    {
        let read = WorldRead::new(&world);
        let view = read.emitter(emitter).unwrap();
        assert_eq!(view.speed(), 4.0);
        assert_eq!(view.emission_direction(), NormalId::Front);
        assert_eq!(
            view.get_operator_parameter(2).unwrap(),
            (1.0, 2.0, 3.0, 0.0)
        );
        assert!(view.shader().is_some());
    }
    let before = world.instances().global_mutation_revision();
    {
        let mut scene = WorldEdit::new(&mut world);
        let mut view = scene.emitter_mut(emitter).unwrap();
        view.set_rate(12.0).unwrap();
        view.set_collision_mode(ParticleCollisionMode::Die).unwrap();
    }
    assert!(world.instances().global_mutation_revision() > before);
    drop(world);
    run_checked(
        &host,
        "local e = world:FindFirstChildWhichIsA('Object').Sparks \
         assert(e.Rate == 12) assert(e.CollisionMode == Enum.ParticleCollisionMode.Die)",
        "rust writes",
    );
}

fn ribbon_families() -> [&'static asterune_api_meta::Family; 4] {
    [
        &crate::world_api::BEAM_RIBBON,
        &crate::world_api::BEAM_SHAPE,
        &crate::world_api::TRAIL_RIBBON,
        &crate::world_api::TRAIL_SHAPE,
    ]
}

#[test]
fn ribbon_families_match_frozen_oracle() {
    for family in ribbon_families() {
        agrees_with_the_oracle(family, family.class);
    }
}

#[test]
fn ribbon_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = Object.block() p.Parent = world \
         local a0 = Instance.new('Object') a0.Parent = p \
         local a1 = Instance.new('Object') a1.Parent = p \
         local beam = Instance.new('Beam') beam.Name = 'Beam' beam.Parent = p \
         beam.Attachment0 = a0 beam.Attachment1 = a1 assert(beam.Attachment0 == a0) \
         assert(not pcall(function() beam.Attachment0 = Instance.new('Folder') end), 'only an Object') \
         beam.ColorSequence = ColorSequence.new(Color.new(0, 1, 0)) assert(beam.Color == Color.new(0, 1, 0)) \
         beam.Color = Color.new(1, 0, 0) assert(beam.Color == Color.new(1, 0, 0)) \
         beam.Transparency = 2 assert(beam.Transparency == 1) \
         beam.TransparencySequence = NumberSequence.new(0.25) assert(beam.Transparency == 0.25) \
         beam.LightEmission = 3 assert(beam.LightEmission == 1) \
         beam.ZOffset = -2 assert(beam.ZOffset == -2) \
         beam.Width0 = -1 assert(beam.Width0 == 0) beam.Segments = 5000 assert(beam.Segments == 1000) \
         beam.CurveSize0 = 2 assert(beam.CurveSize0 == 2) \
         assert(not pcall(function() beam.CurveSize1 = 0/0 end)) \
         beam.TextureMode = Enum.TextureMode.Wrap assert(beam.TextureMode == Enum.TextureMode.Wrap) \
         beam.TextureLength = 0 assert(math.abs(beam.TextureLength - 0.001) < 1e-6) \
         beam.TextureSpeed = -1 assert(beam.TextureSpeed == -1) beam.FaceCamera = true \
         beam.Enabled = false assert(beam.Enabled == false) \
         local trail = Instance.new('Trail') trail.Name = 'Trail' trail.Parent = p \
         assert(trail.ColorSequence.Keypoints[1].Value == Color.new(1, 1, 1)) \
         trail.Lifetime = -1 assert(trail.Lifetime == 0) trail.MinLength = 0.5 assert(trail.MinLength == 0.5) \
         trail.MaxLength = 4 assert(trail.MaxLength == 4) \
         trail.WidthScale = NumberSequence.new(0.5) assert(trail.WidthScale.Keypoints[1].Value == 0.5) \
         trail.Texture = 'example://9' assert(trail.Texture == 'example://9') \
         assert(not pcall(function() return trail.Segments end), 'a Beam alone has Segments') \
         local spring = Instance.new('SpringConstraint') spring.Parent = p \
         spring.MinLength = 2 assert(spring.MinLength == 2) spring.Attachment0 = a0 assert(spring.Attachment0 == a0) \
         local e = Instance.new('ParticleEmitter') e.Parent = p e.Lifetime = 3 assert(e.Lifetime == 3) \
         local prompt = p:AddComponent(ProximityPrompt) \
         prompt.HoldDuration = 2 assert(prompt.HoldDuration == 2)",
        "surface",
    );
    let named = |world: &World, name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .map(|node| node.id)
            .unwrap()
    };
    let mut world = world.borrow_mut();
    let beam: Handle<Instance> = WorldRead::new(&world)
        .handle(named(&world, "Beam"))
        .unwrap();
    let trail: Handle<Instance> = WorldRead::new(&world)
        .handle(named(&world, "Trail"))
        .unwrap();
    {
        let read = WorldRead::new(&world);
        assert_eq!(read.beam(beam).unwrap().segments(), 1000);
        assert!(read.beam(beam).unwrap().attachment0().is_some());
        assert_eq!(read.trail(trail).unwrap().max_length(), 4.0);
        assert!(read.trail(beam).is_err());
    }
    let before = world.instances().global_mutation_revision();
    {
        let mut scene = WorldEdit::new(&mut world);
        scene.beam_mut(beam).unwrap().set_width1(3.0).unwrap();
        scene
            .trail_mut(trail)
            .unwrap()
            .set_texture_mode(TextureMode::Static)
            .unwrap();
    }
    assert!(world.instances().global_mutation_revision() > before);
    drop(world);
    run_checked(
        &host,
        "local p = world:FindFirstChildWhichIsA('Object') \
         assert(p.Beam.Width1 == 3) assert(p.Trail.TextureMode == Enum.TextureMode.Static)",
        "rust writes",
    );
}

#[test]
fn light_families_match_frozen_oracle() {
    agrees_with_the_oracle(&crate::world_api::LIGHT_EMISSION, "SpotLight");
    agrees_with_the_oracle(&crate::world_api::SPOT_LIGHT_CONE, "SpotLight");
    agrees_with_the_oracle(&crate::world_api::SPOT_LIGHT_CONE, "SurfaceLight");
    agrees_with_the_oracle(&crate::world_api::AREA_LIGHT_SHAPE, "AreaLight");
}

#[test]
fn light_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = Object.block() p.Parent = world \
         local point = Instance.new('PointLight') point.Name = 'Point' point.Parent = p \
         point.Enabled = false assert(point.Enabled == false) \
         point.Temperature = 100 assert(point.Temperature == 1000) \
         assert(not pcall(function() point.SourceRadius = 0/0 end)) \
         point.RenderLayer = Enum.LightRenderLayer.Viewmodel \
         assert(point.RenderLayer == Enum.LightRenderLayer.Viewmodel) \
         assert(not pcall(function() return point.Face end), 'a point shines every way') \
         point.IesProfile = 'example://3' assert(point.IesProfile == 'example://3') \
         point.Volumetric = true point.ContactShadows = true assert(point.ContactShadows) \
         assert(not pcall(function() return point.Angle end), 'a point has no cone') \
         assert(not pcall(function() return point.Width end), 'nor a rectangle') \
         local spot = Instance.new('SpotLight') spot.Parent = p \
         spot.Angle = -5 assert(spot.Angle == 0) \
         local surface = Instance.new('SurfaceLight') surface.Parent = p \
         surface.Angle = 45 assert(surface.Angle == 45) \
         local area = Instance.new('AreaLight') area.Name = 'Area' area.Parent = p \
         area.Width = 1000 assert(math.abs(area.Width - 150) < 1e-3) area.TwoSided = true \
         assert(area.TwoSided) \
         local grading = world.Environment or Instance.new('Environment', world):AddComponent(ColorGrading) grading.Temperature = 3200 \
         assert(grading.Temperature == 3200)",
        "surface",
    );
    let named = |world: &World, name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .map(|node| node.id)
            .unwrap()
    };
    let mut world = world.borrow_mut();
    let point: Handle<Instance> = WorldRead::new(&world)
        .handle(named(&world, "Point"))
        .unwrap();
    let area: Handle<Instance> = WorldRead::new(&world)
        .handle(named(&world, "Area"))
        .unwrap();
    {
        let read = WorldRead::new(&world);
        assert_eq!(read.light(point).unwrap().temperature(), 1000.0);
        assert!(read.light(area).unwrap().two_sided());
    }
    let before = world.instances().global_mutation_revision();
    {
        let mut scene = WorldEdit::new(&mut world);
        scene
            .light_mut(point)
            .unwrap()
            .set_temperature(3000.0)
            .unwrap();
        scene.light_mut(area).unwrap().set_height(2.0).unwrap();
    }
    assert!(world.instances().global_mutation_revision() > before);
    drop(world);
    run_checked(
        &host,
        "local p = world:FindFirstChildWhichIsA('Object') \
         assert(p.Point.Temperature == 3000) assert(p.Area.Height == 2)",
        "rust writes",
    );
}

#[test]
fn material_families_match_frozen_oracle() {
    for family in [
        &crate::world_api::MATERIAL_VARIANT_CHANNELS,
        &crate::world_api::MATERIAL_VARIANT_LOOK,
        &crate::world_api::MATERIAL_VARIANT_SHADER,
        &crate::world_api::MATERIAL_VARIANT_SHADER_STATE,
    ] {
        agrees_with_the_oracle(family, family.class);
    }
}

#[test]
fn material_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local lighting = game:GetService('Materials') \
         local v = Instance.new('MaterialVariant') v.Name = 'Variant' v.Parent = lighting \
         v.BaseMaterial = Enum.Material.Wood assert(v.BaseMaterial == Enum.Material.Wood) \
         v.Clearcoat = 3 assert(v.Clearcoat == 1) v.IOR = 9 assert(v.IOR == 3) \
         v.AnisotropyDirection = 370 assert(math.abs(v.AnisotropyDirection - 10) < 1e-3) \
         assert(not pcall(function() v.Sheen = 0/0 end)) \
         v.Roughness = -5 assert(v.Roughness == -1) v.Metalness = 2 assert(v.Metalness == 1) \
         v.SheenColor = Color.new(0, 1, 0) assert(v.SheenColor == Color.new(0, 1, 0)) \
         v.Thickness = 2 assert(v.Thickness == 2) \
         v.MetersPerTile = 0.01 assert(math.abs(v.MetersPerTile - 0.1) < 1e-6) \
         v.MetersPerTile = -3 assert(v.MetersPerTile == 0) \
         v.ParallaxDepth = 9 assert(v.ParallaxDepth == 4) v.MaterialAsset = 'stone' \
         v:SetShaderParameter(1, Color.new(1, 0, 0)) \
         local r, g, b, a = v:GetShaderParameter(1) assert(r == 1 and g == 0 and b == 0 and a == 1) \
         assert(not pcall(function() v:SetShaderParameter(999, 1) end)) \
         assert(v.ShaderParameters:find('1') ~= nil) assert(v.SurfaceShaderError == nil) \
         local shader = Instance.new('SurfaceShader') shader.Parent = v \
         v.Shader = shader assert(v.Shader == shader) \
         assert(not pcall(function() v.Shader = v end), 'only a SurfaceShader') \
         assert(not pcall(function() v.SurfaceShader = string.rep('x', 70000) end)) \
         local decal = Object.decalProjector():GetComponent(DecalProjector) decal.NormalMap = 'example://6' \
         assert(decal.NormalMap == 'example://6') decal.Color = Color.new(0, 0, 1) \
         assert(decal.Color == Color.new(0, 0, 1)) \
         local p = Object.block() p.Parent = world \
         local rope = Instance.new('RopeConstraint') rope.Parent = p rope.Thickness = 0.5 \
         assert(rope.Thickness == 0.5)",
        "surface",
    );
    let named = |world: &World, name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .map(|node| node.id)
            .unwrap()
    };
    let mut world = world.borrow_mut();
    let variant: Handle<Instance> = WorldRead::new(&world)
        .handle(named(&world, "Variant"))
        .unwrap();
    {
        let read = WorldRead::new(&world);
        assert_eq!(read.material_variant(variant).unwrap().clearcoat(), 1.0);
        assert_eq!(
            read.material_variant(variant).unwrap().base_material(),
            Material::named("Wood").unwrap()
        );
        assert_eq!(
            read.material_variant(variant)
                .unwrap()
                .get_shader_parameter(1)
                .unwrap(),
            (1.0, 0.0, 0.0, 1.0)
        );
    }
    let before = world.instances().global_mutation_revision();
    {
        let mut scene = WorldEdit::new(&mut world);
        scene
            .material_variant_mut(variant)
            .unwrap()
            .set_sheen(0.25)
            .unwrap();
    }
    assert!(world.instances().global_mutation_revision() > before);
    drop(world);
    run_checked(
        &host,
        "local m = game:GetService('Materials') \
         assert(m.Variant.Sheen == 0.25)",
        "rust writes",
    );
}

#[test]
fn lighting_scenario_matches_frozen_oracle() {
    let family = &crate::world_api::LIGHTING_SCENARIO_BLEND;
    agrees_with_the_oracle(family, family.class);
}

#[test]
fn box_components_match_across_runtimes() {
    use asterune_game_core::instance::object::{DecalProjector, FogVolume, ReflectionProbe};

    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local mist = Object.fogVolume({ Name = 'Fog', Parent = world }) \
         assert(mist:GetComponent(Geometry).Size == Vector3.new(6, 3, 6)) \
         assert(not pcall(function() return mist:GetComponent(FogVolume).Transform end), 'its Object has one') \
         assert(not pcall(Instance.new, 'FogVolume')) \
         local probe = Object.reflectionProbe({ Name = 'Probe', Parent = world }):GetComponent(ReflectionProbe) \
         probe.Intensity = 40 assert(probe.Intensity == 16) probe.Priority = 2.6 assert(probe.Priority == 3) \
         probe.UpdateMode = Enum.ReflectionProbeUpdateMode.Always \
         assert(probe.UpdateMode == Enum.ReflectionProbeUpdateMode.Always) \
         probe.ProjectionSize = Vector3.new(-1, 2, 2) assert(probe.ProjectionSize == Vector3.new(0, 2, 2)) \
         local volume = Object.lightProbeVolume({ Name = 'Volume', Parent = world }):GetComponent(LightProbeVolume) \
         volume.ProbeSpacing = 0 assert(math.abs(volume.ProbeSpacing - 0.125) < 1e-6) \
         volume.Bounces = 9 assert(volume.Bounces == 4) volume.SkyOcclusion = false \
         assert(not pcall(function() volume.NormalBias = 0/0 end)) \
         assert(not pcall(function() return volume.UpdateMode end), 'a reflection probe alone') \
         assert(not pcall(function() world.Fog:GetComponent(FogVolume):Bake() end), 'fog has no bake') \
         local decal = Object.decalProjector({ Name = 'Decal', Parent = world }):GetComponent(DecalProjector) \
         decal.Transparency = 3 assert(decal.Transparency == 1) decal.AngleFade = -1 assert(decal.AngleFade == 0) \
         decal.Color = Color.new(1, 0, 0) assert(decal.Color == Color.new(1, 0, 0)) decal.SortOrder = 7 \
         decal.Texture = 'example://4' assert(decal.Texture == 'example://4') \
         local scenario = Instance.new('LightingScenario') scenario.FadeTime = 100 \
         assert(scenario.FadeTime == 60) scenario.Brightness = 2 assert(scenario.Brightness == 2) \
         local camera = Instance.new('Camera') camera.Transform = Transform.new(0, 9, 0) \
         assert(camera.Transform.Position.Y == 9) \
         local bloom = camera:AddComponent(Bloom) bloom.Intensity = 2 assert(bloom.Intensity == 2)",
        "surface",
    );
    let named = |world: &World, name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .map(|node| node.id)
            .unwrap()
    };
    let mut world = world.borrow_mut();
    let object = |world: &World, name: &str| -> Handle<Object> {
        WorldRead::new(world).handle(named(world, name)).unwrap()
    };
    let (probe, fog, decal) = (
        object(&world, "Probe"),
        object(&world, "Fog"),
        object(&world, "Decal"),
    );
    {
        let read = WorldRead::new(&world);
        let probe = read.object(probe).unwrap();
        let probe = probe.component::<ReflectionProbe>().unwrap();
        assert_eq!(probe.priority, 3);
        assert_eq!(probe.bake_state(), BakeState::NotBaked);
        let decal = read.object(decal).unwrap();
        assert_eq!(decal.component::<DecalProjector>().unwrap().sort_order, 7);
    }
    let before = world.instances().global_mutation_revision();
    {
        let mut scene = WorldEdit::new(&mut world);
        scene
            .object_mut(fog)
            .unwrap()
            .component_mut::<FogVolume>()
            .unwrap()
            .set_density(0.75)
            .unwrap();
        scene
            .object_mut(probe)
            .unwrap()
            .component_mut::<ReflectionProbe>()
            .unwrap()
            .set_update_mode(ReflectionProbeUpdateMode::Once)
            .unwrap();
    }
    assert!(world.instances().global_mutation_revision() > before);
    drop(world);
    run_checked(
        &host,
        "assert(world.Fog:GetComponent(FogVolume).Density == 0.75) \
         assert(world.Probe:GetComponent(ReflectionProbe).UpdateMode == Enum.ReflectionProbeUpdateMode.Once)",
        "rust writes",
    );
}

#[test]
#[ignore = "writes a file for tools/engine-bench/remaining-members.py"]
fn write_declared_members() {
    let scoped = crate::scripting::tree_field_scopes();
    let mut out = serde_json::Map::new();
    for family in crate::world_api::FAMILIES {
        let properties: Vec<&str> = family
            .members
            .iter()
            .filter(|member| matches!(member.kind, asterune_api_meta::Kind::Property { .. }))
            .map(|member| member.astra)
            .collect();
        let mut classes: std::collections::BTreeSet<&str> = [family.class].into();
        if let Some(first) = properties.first() {
            for (name, class) in &scoped {
                if name == first
                    && properties
                        .iter()
                        .all(|property| scoped.iter().any(|(n, c)| n == property && c == class))
                {
                    classes.insert(class);
                }
            }
        }
        for member in family.members {
            for class in &classes {
                let entry = out
                    .entry(class.to_string())
                    .or_insert_with(|| serde_json::Value::Array(Vec::new()));
                entry
                    .as_array_mut()
                    .unwrap()
                    .push(serde_json::Value::String(member.astra.to_owned()));
            }
        }
    }
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/declared-members.json"
    );
    std::fs::write(path, serde_json::to_string_pretty(&out).unwrap()).unwrap();
}

#[test]
fn constraint_member_families_match_frozen_oracle() {
    agrees_with_the_oracle(&crate::world_api::CONSTRAINT_BASE, "HingeConstraint");
    agrees_with_the_oracle(&crate::world_api::CONSTRAINT_STATE, "RopeConstraint");
    for family in [
        &crate::world_api::HINGE_CONSTRAINT_ACTUATOR,
        &crate::world_api::PRISMATIC_CONSTRAINT_ACTUATOR,
        &crate::world_api::CYLINDRICAL_CONSTRAINT_ACTUATOR,
        &crate::world_api::CYLINDRICAL_CONSTRAINT_ROTATION,
        &crate::world_api::HINGE_CONSTRAINT_READING,
        &crate::world_api::TORSION_SPRING_CONSTRAINT_READING,
        &crate::world_api::CYLINDRICAL_CONSTRAINT_READING,
        &crate::world_api::PRISMATIC_CONSTRAINT_READING,
        &crate::world_api::ROD_CONSTRAINT_READING,
        &crate::world_api::ROPE_CONSTRAINT_READING,
        &crate::world_api::SPRING_CONSTRAINT_READING,
        &crate::world_api::VECTOR_FORCE_FRAME,
        &crate::world_api::TORQUE_FRAME,
        &crate::world_api::LINEAR_VELOCITY_FRAME,
        &crate::world_api::ANGULAR_VELOCITY_FRAME,
        &crate::world_api::VECTOR_FORCE_FORCE,
        &crate::world_api::TORQUE_TORQUE,
        &crate::world_api::ANGULAR_VELOCITY_GOAL,
        &crate::world_api::LINEAR_VELOCITY_GOAL,
        &crate::world_api::ALIGN_POSITION_GOAL,
        &crate::world_api::ALIGN_ORIENTATION_GOAL,
    ] {
        agrees_with_the_oracle(family, family.class);
    }
}

#[test]
fn constraint_members_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = Object.block() p.Parent = world \
         local a0 = Instance.new('Object') a0.Parent = p \
         local hinge = Instance.new('HingeConstraint') hinge.Name = 'Hinge' hinge.Parent = p \
         hinge.Attachment0 = a0 assert(hinge.Attachment0 == a0) \
         assert(not pcall(function() hinge.Attachment1 = Instance.new('Folder') end), 'only an Object') \
         hinge.Visible = true assert(hinge.Visible) hinge.Enabled = false assert(not hinge.Enabled) \
         hinge.Color = Color.new(0, 1, 0) assert(hinge.Color == Color.new(0, 1, 0)) \
         assert(hinge.Active == false) assert(not pcall(function() hinge.Active = true end)) \
         hinge.ActuatorType = Enum.ActuatorType.Servo assert(hinge.ActuatorType == Enum.ActuatorType.Servo) \
         assert(hinge.CurrentAngle == 0) assert(not pcall(function() hinge.CurrentAngle = 3 end)) \
         assert(not pcall(function() return hinge.RelativeTo end), 'a force alone') \
         local cyl = Instance.new('CylindricalConstraint') cyl.Parent = p \
         cyl.AngularActuatorType = Enum.ActuatorType.Motor cyl.ActuatorType = Enum.ActuatorType.Servo \
         assert(cyl.AngularActuatorType == Enum.ActuatorType.Motor and cyl.ActuatorType == Enum.ActuatorType.Servo) \
         assert(cyl.CurrentPosition == 0) \
         local force = Instance.new('VectorForce') force.Name = 'Force' force.Parent = p \
         force.Force = Vector3.new(0, 10, 0) assert(force.Force == Vector3.new(0, 10, 0)) \
         force.RelativeTo = Enum.ActuatorRelativeTo.Attachment0 \
         assert(force.RelativeTo == Enum.ActuatorRelativeTo.Attachment0) \
         local lv = Instance.new('LinearVelocity') lv.Parent = p \
         lv.VelocityConstraintMode = Enum.VelocityConstraintMode.Plane \
         lv.PlaneVelocity = Vector2.new(1, 2) assert(lv.PlaneVelocity == Vector2.new(1, 2)) \
         local align = Instance.new('AlignOrientation') align.Parent = p \
         align.Mode = Enum.OrientationAlignmentMode.OneAttachment \
         align.AlignType = Enum.AlignType.PrimaryAxisParallel \
         assert(align.AlignType == Enum.AlignType.PrimaryAxisParallel) \
         align.Transform = Transform.new(1, 2, 3) assert(align.Transform.Position == Vector3.new(1, 2, 3)) \
         assert(not pcall(function() return align.CoordinateFrame end), 'no alias') \
         local ap = Instance.new('AlignPosition') ap.Parent = p ap.Position = Vector3.new(4, 5, 6) \
         assert(ap.Position == Vector3.new(4, 5, 6)) \
         local torque = Instance.new('Torque') torque.Parent = p torque.Torque = Vector3.new(1, 0, 0) \
         assert(torque.Torque == Vector3.new(1, 0, 0)) \
         local weld = Instance.new('Weld') weld.Parent = p assert(weld.Active == false) \
         weld.Enabled = false assert(weld.Enabled == false) \
         assert(not pcall(function() return a0.Visible end), 'a frame Object has no Visible')",
        "surface",
    );
    let named = |world: &World, name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .map(|node| node.id)
            .unwrap()
    };
    let mut world = world.borrow_mut();
    let hinge: Handle<Instance> = WorldRead::new(&world)
        .handle(named(&world, "Hinge"))
        .unwrap();
    let force: Handle<Instance> = WorldRead::new(&world)
        .handle(named(&world, "Force"))
        .unwrap();
    {
        let read = WorldRead::new(&world);
        assert!(read.constraint(hinge).unwrap().visible());
        assert!(read.constraint(hinge).unwrap().attachment0().is_some());
        assert_eq!(
            read.vector_force(force).unwrap().relative_to(),
            ActuatorRelativeTo::Attachment0
        );
    }
    let before = world.instances().global_mutation_revision();
    {
        let mut scene = WorldEdit::new(&mut world);
        scene
            .constraint_mut(force)
            .unwrap()
            .set_enabled(false)
            .unwrap();
        scene
            .hinge_constraint_mut(hinge)
            .unwrap()
            .set_actuator_type(ActuatorType::Motor)
            .unwrap();
    }
    assert!(world.instances().global_mutation_revision() > before);
    drop(world);
    run_checked(
        &host,
        "local p = world:FindFirstChildWhichIsA('Object') \
         assert(p.Force.Enabled == false) assert(p.Hinge.ActuatorType == Enum.ActuatorType.Motor)",
        "rust writes",
    );
}

#[test]
fn gui_frame_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local screen = Instance.new('ScreenGui') screen.Name = 'Screen' \
         screen.Parent = game:GetService('Players'):FindFirstChild('PlayerGui') or world \
         local frame = Instance.new('Frame') frame.Name = 'SurfaceFrame' frame.Parent = screen \
         frame.BorderColor = Color.new(2, 0.5, -1) assert(frame.BorderColor == Color.new(1, 0.5, 0)) \
         frame.Grow = -2 assert(frame.Grow == 0) frame.Opacity = 3 assert(frame.Opacity == 1) \
         assert(not pcall(function() frame.Rotation = 0/0 end)) frame.Rotation = 45 assert(frame.Rotation == 45) \
         frame.AutomaticSize = Enum.AutomaticSize.XY assert(frame.AutomaticSize == Enum.AutomaticSize.XY) \
         frame.Layout = Enum.Layout.Free assert(frame.Layout == Enum.Layout.Free) \
         frame.InputSink = Enum.InputSink.All assert(frame.InputSink == Enum.InputSink.All) \
         frame.Corners = 8 assert(frame.Corners.TopLeft == 8 and frame.Corners.BottomRight == 8) \
         frame.Corners = {1, 2, 3, 4} assert(frame.Corners.TopRight == 2) \
         local other = Instance.new('TextButton') other.Parent = screen \
         frame.NextFocusRight = other assert(frame.NextFocusRight == other) \
         assert(not pcall(function() frame.NextFocusLeft = screen end), 'a GuiObject only') \
         frame.Focusable = true frame.FocusOrder = 3 assert(frame.FocusOrder == 3) \
         frame.CatchesPointer = false assert(frame.CatchesPointer == false) \
         assert(typeof(frame.AbsoluteSize) == 'Vector2') assert(typeof(screen.AbsoluteSize) == 'Vector2') \
         assert(frame.GuiState == Enum.GuiState.Idle) \
         assert(not pcall(function() frame.GuiState = Enum.GuiState.Hover end), 'read-only') \
         local a = Instance.new('Object') a.Rotation = Vector3.new(0, 90, 0) \
         assert(math.abs(a.Rotation.Y - 90) < 1e-3)",
        "surface",
    );
    let named = |world: &World, name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .map(|node| node.id)
            .unwrap()
    };
    let mut world = world.borrow_mut();
    let frame: Handle<Frame> = WorldRead::new(&world)
        .handle(named(&world, "SurfaceFrame"))
        .unwrap();
    {
        let read = WorldRead::new(&world);
        let gui = read.gui(frame).unwrap();
        assert_eq!(gui.layout(), GuiLayout::Free);
        assert_eq!(gui.corners(), CornerRadii([1.0, 2.0, 3.0, 4.0]));
        assert!(gui.next_focus_right().is_some());
    }
    let before = world.instances().global_mutation_revision();
    {
        let mut scene = WorldEdit::new(&mut world);
        let mut gui = scene.gui_mut(frame).unwrap();
        gui.set_border_mode(BorderMode::Inset).unwrap();
        gui.set_grow(2.0).unwrap();
    }
    assert!(world.instances().global_mutation_revision() > before);
    drop(world);
    run_checked(
        &host,
        "local frame = game:GetDescendants() local found for _, v in ipairs(frame) do \
         if v.Name == 'SurfaceFrame' then found = v end end \
         assert(found.BorderMode == Enum.BorderMode.Inset) assert(found.Grow == 2)",
        "rust writes",
    );
}

#[test]
fn text_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local screen = Instance.new('ScreenGui') screen.Parent = world \
         local label = Instance.new('TextLabel') label.Name = 'Typed' label.Parent = screen \
         label.FontWeight = Enum.FontWeight.Bold assert(label.FontWeight == Enum.FontWeight.Bold) \
         label.FontStyle = Enum.FontStyle.Italic assert(label.FontStyle == Enum.FontStyle.Italic) \
         label.FontFace = Font.new('Legacy', Enum.FontWeight.Light, Enum.FontStyle.Normal) \
         assert(label.FontWeight == Enum.FontWeight.Light and label.FontStyle == Enum.FontStyle.Normal) \
         label.FontFace = 'asset://fonts/Title.ttf' assert(label.FontFace.Family == 'asset://fonts/Title.ttf') \
         label.FontFace = nil assert(label.FontFace.Family == 'Legacy') \
         label.TextTransparency = 4 assert(label.TextTransparency == 1) \
         label.TextStrokeColor = Color.new(2, 0, 0) assert(label.TextStrokeColor == Color.new(1, 0, 0)) \
         label.TextXAlignment = Enum.TextXAlignment.Left assert(label.TextXAlignment == Enum.TextXAlignment.Left) \
         label.TextTruncate = Enum.TextTruncate.AtEnd assert(label.TextTruncate == Enum.TextTruncate.AtEnd) \
         label.RichText = true label.Text = '<b>hi</b>' assert(label.ContentText == 'hi') \
         assert(typeof(label.TextBounds) == 'Vector2') assert(type(label.TextFits) == 'boolean') \
         assert(not pcall(function() label.ContentText = 'x' end), 'read-only') \
         local box = Instance.new('TextBox') box.Name = 'Box' box.Parent = screen box.Text = 'hello' \
         box.CursorPosition = 3 assert(box.CursorPosition == 3) box.SelectionStart = 1 \
         assert(box.SelectedText == 'he') box.SelectionStart = -1 assert(box.SelectionStart == -1) \
         box.Placeholder = 'type' assert(box.Placeholder == 'type') box.MultiLine = true \
         box:CaptureFocus() box:ReleaseFocus() \
         local frame = Instance.new('Frame') \
         assert(not pcall(function() return frame.FontWeight end), 'a frame has no text') \
         assert(not pcall(function() frame:CaptureFocus() end), 'a text box alone')",
        "surface",
    );
    let named = |world: &World, name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .map(|node| node.id)
            .unwrap()
    };
    let mut world = world.borrow_mut();
    let label: Handle<TextLabel> = WorldRead::new(&world)
        .handle(named(&world, "Typed"))
        .unwrap();
    {
        let read = WorldRead::new(&world);
        let gui = read.gui(label).unwrap();
        assert_eq!(gui.text_truncate(), TextTruncate::AtEnd);
        assert_eq!(gui.content_text(), "hi");
    }
    let before = world.instances().global_mutation_revision();
    {
        let mut scene = WorldEdit::new(&mut world);
        let mut gui = scene.gui_mut(label).unwrap();
        gui.set_font_weight(FontWeight::Heavy).unwrap();
        gui.set_text_y_alignment(TextYAlignment::Bottom).unwrap();
    }
    assert!(world.instances().global_mutation_revision() > before);
    drop(world);
    run_checked(
        &host,
        "local label = world:FindFirstChildWhichIsA('ScreenGui').Typed \
         assert(label.FontWeight == Enum.FontWeight.Heavy) \
         assert(label.TextYAlignment == Enum.TextYAlignment.Bottom)",
        "rust writes",
    );
}

#[test]
fn object_frame_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    let names: Vec<String> = crate::world_api::OBJECT_FRAME
        .members
        .iter()
        .filter(|member| matches!(member.kind, asterune_api_meta::Kind::Property { .. }))
        .map(|member| format!("{:?}", member.astra))
        .collect();
    run_checked(
        &host,
        &format!(
            "local p = Object.block({{ Physics = 'Static', Position = Vector3.new(10, 0, 0) }}) p.Name = 'Base' p.Parent = world \
             local a = Instance.new('Object') a.Name = 'Tip' a.Parent = p \
             a.LocalPosition = Vector3.new(0, 2, 0) assert(a.Position == Vector3.new(10, 2, 0)) \
             a.Position = Vector3.new(10, 3, 0) assert(a.LocalPosition == Vector3.new(0, 3, 0)) \
             a.Rotation = Vector3.new(0, 90, 0) assert(math.abs(a.Rotation.Y - 90) < 1e-3) \
             a.Locked = true assert(a.Locked) a.Locked = false \
             assert(not pcall(function() a.Position = Vector3.new(0/0, 0, 0) end)) \
             assert(not pcall(function() return a.CoordinateFrame end), 'no alias') \
             for _, name in ipairs({{{}}}) do local value = a[name] a[name] = value end \
             local look = Instance.new('LookAtControl') look.Axis = Vector3.new(0, 0, -2) \
             assert(look.Axis == Vector3.new(0, 0, -1))",
            names.join(", ")
        ),
        "surface",
    );
    let mut world = world.borrow_mut();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Tip")
        .map(|node| node.id)
        .unwrap();
    let tip: Handle<Object> = WorldRead::new(&world).handle(id).unwrap();
    assert!(
        (WorldRead::new(&world).object(tip).unwrap().position() - Vec3::new(10.0, 3.0, 0.0))
            .length()
            < 1e-4
    );
    let before = world.instances().global_mutation_revision();
    WorldEdit::new(&mut world)
        .object_mut(tip)
        .unwrap()
        .set_local_position(Vec3::new(0.0, 5.0, 0.0))
        .unwrap();
    assert!(world.instances().global_mutation_revision() > before);
    drop(world);
    run_checked(
        &host,
        "assert((world.Base.Tip.Position - Vector3.new(10, 5, 0)).Magnitude < 1e-4)",
        "rust writes",
    );
}

#[test]
fn camera_projection_families_match_frozen_oracle() {
    for family in [
        &crate::world_api::CAMERA_PLACEMENT,
        &crate::world_api::CAMERA_PROJECTION,
        &crate::world_api::CAMERA_PROJECTION_QUERIES,
    ] {
        agrees_with_the_oracle(family, "Camera");
    }
}

#[test]
fn camera_projection_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local c = world.CurrentCamera \
         c.Transform = Transform.new(0, 5, 10) assert(c.Transform.Position == Vector3.new(0, 5, 10)) \
         c.ProjectionType = Enum.CameraProjection.Orthographic \
         assert(c.ProjectionType == Enum.CameraProjection.Orthographic) \
         c.ProjectionType = Enum.CameraProjection.Perspective \
         assert(not pcall(function() c.OrthographicSize = 0 end)) c.OrthographicSize = 20 \
         c.NearClip = 5000 assert(c.NearClip == 1000) c.NearClip = 0.1 \
         assert(not pcall(function() c.CullingMask = 1.5 end)) c.CullingMask = 3 assert(c.CullingMask == 3) \
         local m = c:GetProjectionMatrix() assert(#m == 16) \
         assert(not pcall(function() c:SetProjectionMatrix({1, 2}) end)) \
         c:SetProjectionMatrix(m) c:SetProjectionMatrix(nil) \
         local at, visible = c:WorldToViewportPoint(Vector3.new(0, 5, 0)) \
         assert(typeof(at) == 'Vector3' and type(visible) == 'boolean') \
         local ray = c:ViewportPointToRay(10, 10) assert(typeof(ray) == 'Ray') \
         local ray2 = c:ScreenPointToRay(10, 10, 2) assert(typeof(ray2) == 'Ray') \
         assert(typeof(c.ViewportSize) == 'Vector2') \
         assert(not pcall(function() return c.CoordinateFrame end), 'no alias')",
        "surface",
    );
    let mut world = world.borrow_mut();
    let camera: Handle<Camera> = {
        let id = world.current_camera().unwrap();
        WorldRead::new(&world).handle(id).unwrap()
    };
    {
        let read = WorldRead::new(&world);
        let view = read.camera(camera).unwrap();
        assert_eq!(view.culling_mask(), 3.0);
        assert_eq!(view.orthographic_size(), 20.0);
    }
    let before = world.instances().global_mutation_revision();
    {
        let mut scene = WorldEdit::new(&mut world);
        scene
            .camera_mut(camera)
            .unwrap()
            .set_near_clip(0.5)
            .unwrap();
    }
    assert!(world.instances().global_mutation_revision() > before);
    drop(world);
    run_checked(
        &host,
        "assert(world.CurrentCamera.NearClip == 0.5)",
        "rust writes",
    );
}

#[test]
fn post_effect_components_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local lighting = world.Environment or Instance.new('Environment', world) \
         local bloom = lighting:AddComponent(Bloom) \
         bloom.Threshold = 2 assert(bloom.Threshold == 2) bloom.Size = -3 assert(bloom.Size == 0) \
         bloom.Enabled = false assert(bloom.Enabled == false) bloom.EnergyConserving = true \
         local blur = lighting:AddComponent(Blur) blur.Size = 100 assert(blur.Size == 56) \
         local v = world.CurrentCamera:AddComponent(Vignette) v.Intensity = 3 assert(v.Intensity == 1) \
         v.Color = Color.new(1, 0, 0) assert(v.Color == Color.new(1, 0, 0)) \
         assert(not pcall(function() v.Smoothness = 0/0 end)) \
         local grade = lighting:AddComponent(ColorGrading) grade.Temperature = 40000 assert(grade.Temperature == 15000) \
         grade.Tint = -3 assert(grade.Tint == -1) \
         grade.LookupTable = 'example://2' assert(grade.LookupTable == 'example://2') \
         local dof = lighting:AddComponent(DepthOfField) dof.NearIntensity = 2 assert(dof.NearIntensity == 1) \
         local cc = lighting:AddComponent(ColorCorrection) cc.TintColor = Color.new(0, 1, 0) \
         assert(cc.TintColor == Color.new(0, 1, 0)) \
         local flare = lighting:AddComponent(LensFlare) flare.Threshold = 99 assert(flare.Threshold == 50) \
         local snow = lighting:AddComponent(Snow) snow.Coverage = 2 assert(snow.Coverage == 1) \
         assert(not pcall(function() return blur.Intensity end), 'a blur has no intensity') \
         assert(not pcall(function() return snow.Threshold end))",
        "surface",
    );
    let mut world = world.borrow_mut();
    let lighting = world.environment_or_new();
    assert!(world.post_effects().iter().any(|effect| matches!(
        effect,
        crate::instance::PostEffectComponent::Bloom { threshold, energy_conserving: true, .. }
            if *threshold == 2.0
    )));
    crate::reflection::write(
        world.instances_mut(),
        lighting,
        "Bloom.Intensity",
        crate::reflection::Variant::Float(0.9),
    )
    .unwrap();
    drop(world);
    run_checked(
        &host,
        "assert(math.abs((world.Environment or Instance.new('Environment', world)):GetComponent(Bloom).Intensity - 0.9) < 1e-6)",
        "rust writes",
    );
}

#[test]
fn sound_effect_families_match_frozen_oracle() {
    agrees_with_the_oracle(&crate::world_api::SOUND_EFFECT_BASE, "EchoSoundEffect");
    for family in [
        &crate::world_api::CHORUS_SOUND_EFFECT_SHAPE,
        &crate::world_api::FLANGE_SOUND_EFFECT_SHAPE,
        &crate::world_api::ECHO_SOUND_EFFECT_SHAPE,
        &crate::world_api::EQUALIZER_SOUND_EFFECT_BANDS,
        &crate::world_api::PITCH_SHIFT_SOUND_EFFECT_SHAPE,
        &crate::world_api::TREMOLO_SOUND_EFFECT_SHAPE,
        &crate::world_api::DISTORTION_SOUND_EFFECT_SHAPE,
        &crate::world_api::COMPRESSOR_SOUND_EFFECT_SHAPE,
    ] {
        agrees_with_the_oracle(family, family.class);
    }
}

#[test]
fn sound_effect_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local sound = Instance.new('Sound') sound.Parent = world \
         local echo = Instance.new('EchoSoundEffect') echo.Name = 'Echo' echo.Parent = sound \
         echo.Delay = 0.25 assert(echo.Delay == 0.25) echo.Enabled = false assert(echo.Enabled == false) \
         echo.Priority = 3.7 assert(echo.Priority == 3) \
         assert(not pcall(function() echo.Feedback = 0/0 end)) \
         local dist = Instance.new('DistortionSoundEffect') dist.Tone = 0.75 assert(dist.Tone == 0.75) \
         local chorus = Instance.new('ChorusSoundEffect') chorus.Mix = 0.25 assert(chorus.Mix == 0.25) \
         assert(not pcall(function() return chorus.Delay end), 'an echo alone has Delay') \
         local eq = Instance.new('EqualizerSoundEffect') eq.HighFrequency = 8000 assert(eq.HighFrequency == 8000)",
        "surface",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Echo")
        .unwrap()
        .id;
    assert_eq!(EchoSoundEffectRef::of(&world, id).unwrap().delay(), 0.25);
}

#[test]
fn gravity_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local part = Object.block() part:RemoveComponent(RigidBody) part.Parent = world \
         part.Name = 'Field' local field = part:AddComponent(GravityField) \
         field.Shape = Enum.GravityFieldShape.Box assert(field.Shape == Enum.GravityFieldShape.Box) \
         field.Falloff = Enum.GravityFalloff.Linear assert(field.Falloff == Enum.GravityFalloff.Linear) \
         field.Direction = Vector3.new(0, 0, 2) assert(field.Direction == Vector3.new(0, 0, 1)) \
         assert(not pcall(function() field.Direction = Vector3.zero end), 'a zero direction is refused') \
         assert(not pcall(function() field.Strength = 0/0 end), 'a NaN strength is refused') \
         field.Strength = 1e9 assert(field.Strength == 1e4, tostring(field.Strength)) \
         field.Radius = -3 assert(field.Radius == 0) field.Priority = 2.6 assert(field.Priority == 3) \
         field.Additive = true assert(field.Additive) \
         assert(not pcall(function() field:GetPullAt(Vector3.new(0/0, 0, 0)) end)) \
         local collider = Instance.new('Object') collider.Name = 'Collider' collider.Parent = part \
         local shape = collider:AddComponent(Collider) \
         shape.Shape = Enum.ColliderShape.Capsule assert(shape.Shape == Enum.ColliderShape.Capsule) \
         collider.LocalTransform = Transform.new(1, 2, 3) assert(collider.LocalTransform.Position == Vector3.new(1, 2, 3)) \
         shape.Sensor = true assert(shape.Sensor)",
        "surface",
    );
    let world = world.borrow();
    let find = |name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .unwrap()
            .id
    };
    let field = world
        .object(find("Field"))
        .unwrap()
        .gravity_field()
        .unwrap();
    assert_eq!(field.shape, GravityFieldShape::Box as u8);
    assert_eq!(Vec3::from_array(field.direction), Vec3::Z);
    assert_eq!(field.priority, 3);
    let collider = world
        .object(find("Collider"))
        .unwrap()
        .collider
        .as_ref()
        .unwrap();
    assert!(matches!(
        collider.source,
        ColliderSource::Primitive {
            shape: ColliderShape::Capsule,
            ..
        }
    ));
    assert!(collider.sensor);
}

#[test]
fn foliage_families_match_frozen_oracle() {
    for family in [
        &crate::world_api::FOLIAGE_STREAMING,
        &crate::world_api::FOLIAGE_COUNTS,
    ] {
        agrees_with_the_oracle(family, family.class);
    }
}

#[test]
fn foliage_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local foliage = Instance.new('Foliage') foliage.Parent = world \
         foliage.StreamDistance = -5 assert(foliage.StreamDistance == 0) \
         assert(foliage.FoliageCount == 0 and foliage.EntityCount == 0) \
         assert(not pcall(function() foliage:Promote(Vector3.zero, -1) end), 'a bad radius is refused') \
         assert(foliage:Promote(Vector3.zero) == nil, 'nothing to chop') \
         local part = Object.block() part.Parent = world \
         local light = Instance.new('PointLight') light.Parent = part light.Enabled = false \
         assert(not light.Enabled) light.Color = Color.new(0, 1, 0) assert(light.Color == Color.new(0, 1, 0))",
        "surface",
    );
}

#[test]
fn surface_gui_surface_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local part = Object.block() part.Parent = world \
         local surface = Instance.new('SurfaceGui') surface.Name = 'Sign' surface.Parent = part \
         surface.Face = Enum.NormalId.Top assert(surface.Face == Enum.NormalId.Top) \
         surface.SizingMode = Enum.SurfaceGuiSizingMode.PixelsPerMeter \
         assert(surface.SizingMode == Enum.SurfaceGuiSizingMode.PixelsPerMeter) \
         surface.LightInfluence = 4 assert(surface.LightInfluence == 1) \
         surface.Brightness = -1 assert(surface.Brightness == 0) \
         assert(not pcall(function() surface.PixelsPerMeter = -1 end), 'a negative density is refused') \
         surface.PixelsPerMeter = 64 assert(surface.PixelsPerMeter == 64) \
         surface.Adornee = part assert(surface.Adornee == part) \
         surface.AlwaysOnTop = true assert(surface.AlwaysOnTop) \
         surface.Active = false assert(not surface.Active) surface.Enabled = false \
         local board = Instance.new('BillboardGui') board.Parent = part \
         board.AlwaysOnTop = true assert(board.AlwaysOnTop) board.Adornee = part \
         assert(board.Adornee == part) board.Active = true assert(board.Active) \
         assert(not pcall(function() return board.PixelsPerMeter end), 'a billboard has no PixelsPerMeter') \
         local screen = Instance.new('ScreenGui') \
         assert(not pcall(function() return screen.Face end), 'a ScreenGui has no Face') \
         local decal = Instance.new('Decal') decal.Parent = part decal.Face = Enum.NormalId.Left \
         assert(decal.Face == Enum.NormalId.Left)",
        "surface",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Sign")
        .unwrap()
        .id;
    let surface = SurfaceGuiRef::of(&world, id).unwrap();
    assert_eq!(surface.face(), NormalId::Top);
    assert_eq!(surface.sizing_mode(), SurfaceGuiSizingMode::PixelsPerMeter);
    assert_eq!(surface.pixels_per_meter(), 64.0);
    assert!(surface.adornee().is_some() && !surface.enabled());
}

#[test]
fn sound_group_mix_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local group = Instance.new('SoundGroup') group.Name = 'Music' group.Parent = world \
         local bus = Instance.new('SoundGroup') bus.Name = 'Bus' bus.Parent = world \
         group.Volume = 20 assert(group.Volume == 10) group.SendLevel = 2 assert(group.SendLevel == 1) \
         assert(not pcall(function() group.DuckAmount = 0/0 end), 'NaN is refused') \
         group.DuckAttack = 0 assert(math.abs(group.DuckAttack - 0.001) < 1e-6) \
         group.SendTo = bus assert(group.SendTo == bus) \
         assert(not pcall(function() group.DuckedBy = group end), 'not itself') \
         local sound = Instance.new('Sound') sound.Parent = world \
         assert(not pcall(function() group.DuckedBy = sound end), 'not a Sound') \
         group.DuckedBy = bus group.DuckedBy = nil assert(group.DuckedBy == nil) \
         sound.Volume = 0.25 assert(sound.Volume == 0.25)",
        "surface",
    );
    let world = world.borrow();
    let find = |name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .unwrap()
            .id
    };
    let group = SoundGroupRef::of(&world, find("Music")).unwrap();
    assert_eq!(group.volume(), 10.0);
    assert_eq!(group.send_to().map(|bus| bus.id()), Some(find("Bus")));
    assert!(group.ducked_by().is_none());
}

#[test]
fn shader_effect_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local effect = Instance.new('ShaderEffect') effect.Name = 'Pass' effect.Parent = world \
         effect.Enabled = false effect.Priority = 3 assert(effect.Priority == 3) \
         assert(not pcall(function() effect.Source = string.rep('x', 70000) end), 'too long') \
         effect.SetParameter(effect, 1, Vector3.new(1, 2, 3)) \
         local x, y, z, w = effect:GetParameter(1) assert(x == 1 and y == 2 and z == 3 and w == 0) \
         assert(not pcall(function() effect:SetParameter(99, 1) end), 'out of range') \
         assert(type(effect.Parameters) == 'string') \
         assert(not pcall(function() effect.Parameters = '[]' end), 'Parameters is read-only') \
         assert(type(effect.Compiled) == 'boolean')",
        "surface",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Pass")
        .unwrap()
        .id;
    let effect = ShaderEffectRef::of(&world, id).unwrap();
    assert_eq!(effect.priority(), 3);
    assert!(!effect.enabled());
    assert_eq!(effect.get_parameter(1).unwrap(), (1.0, 2.0, 3.0, 0.0));
}

#[test]
fn rig_control_families_match_frozen_oracle() {
    for concrete in [
        "IKControl",
        "LookAtControl",
        "FootPlacementControl",
        "SpringControl",
    ] {
        agrees_with_the_oracle(&crate::world_api::RIG_CONTROL_BASE, concrete);
    }
    for concrete in ["IKControl", "LookAtControl", "SpringControl"] {
        agrees_with_the_oracle(&crate::world_api::RIG_CONTROL_CHAIN, concrete);
    }
    for concrete in ["IKControl", "LookAtControl"] {
        agrees_with_the_oracle(&crate::world_api::RIG_CONTROL_TARGET, concrete);
    }
    agrees_with_the_oracle(&crate::world_api::IK_CONTROL_REACH, "IKControl");
    agrees_with_the_oracle(&crate::world_api::LOOK_AT_CONTROL_AIM, "LookAtControl");
    agrees_with_the_oracle(
        &crate::world_api::FOOT_PLACEMENT_CONTROL_FEET,
        "FootPlacementControl",
    );
    agrees_with_the_oracle(&crate::world_api::SPRING_CONTROL_SPRING, "SpringControl");
}

#[test]
fn rig_control_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local part = Object.block() part.Parent = world \
         local attachment = Instance.new('Object') attachment.Parent = part \
         local ik = Instance.new('IKControl') ik.Name = 'Reach' ik.Parent = world \
         ik.Weight = 3 assert(ik.Weight == 1) ik.Priority = 2.6 assert(ik.Priority == 3) \
         ik.ChainRoot = part assert(ik.ChainRoot == part) \
         assert(not pcall(function() ik.ChainRoot = Instance.new('Folder') end), 'a chain is of Objects') \
         ik.Target = attachment assert(ik.Target == attachment) \
         ik.ChainLength = 50 assert(ik.ChainLength == 32) \
         ik.Solver = Enum.IKSolver.FABRIK assert(ik.Solver == Enum.IKSolver.FABRIK) \
         ik.Pole = part assert(ik.Pole == part) \
         local look = Instance.new('LookAtControl') look.Parent = world \
         look.Axis = Vector3.new(0, 2, 0) assert(look.Axis == Vector3.new(0, 1, 0)) \
         assert(not pcall(function() look.Axis = Vector3.zero end), 'a zero axis is refused') \
         look.MaxYaw = 400 assert(look.MaxYaw == 180) \
         local feet = Instance.new('FootPlacementControl') feet.Parent = world \
         feet.LeftFoot = part assert(feet.LeftFoot == part) feet.AdjustPelvis = false \
         assert(not pcall(function() return feet.ChainRoot end), 'a foot control has no chain') \
         local spring = Instance.new('SpringControl') spring.Parent = world \
         spring.Stiffness = 1e9 assert(spring.Stiffness == 10000) \
         assert(not pcall(function() return spring.Target end), 'a spring has no target') \
         assert(not pcall(function() return feet.Solver end), 'a foot control has no Solver') \
         assert(not pcall(function() return ik.LeftFoot end), 'an IK control has no LeftFoot') \
         assert(not pcall(function() return ik.MaxYaw end), 'an IK control has no MaxYaw') \
         spring.Enabled = false assert(not spring.Enabled) \
         local constraint = Instance.new('SpringConstraint') constraint.Stiffness = 40 \
         assert(constraint.Stiffness == 40) \
         assert(not pcall(function() return attachment.Axis end), 'a frame is read from its Transform') \
         attachment.LocalTransform = Transform.fromMatrix(Vector3.zero, Vector3.new(0, 0, 1), Vector3.yAxis) \
         assert((attachment.LocalTransform.XVector - Vector3.new(0, 0, 1)).Magnitude < 1e-5)",
        "surface",
    );
    let mut world = world.borrow_mut();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Reach")
        .unwrap()
        .id;
    assert_eq!(
        IkControlRef::of(&world, id).unwrap().solver(),
        IkSolver::FABRIK
    );
    let ik = RigControlRef::of(&world, id).unwrap();
    assert_eq!((ik.chain_length(), ik.priority()), (32, 3));
    let feet = world
        .instances()
        .iter()
        .find(|node| node.class == ClassId::FootPlacementControl)
        .unwrap()
        .id;
    assert!(matches!(
        RigControlMut::unchecked(&mut world, feet).set_chain_length(3.0),
        Err(WorldError::WrongClass { .. })
    ));
}

#[test]
fn billboard_gui_layer_matches_api_registry() {
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_standing(7, "alice", Vec3::ZERO);
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local part = Object.block() part.Parent = world \
         local board = Instance.new('BillboardGui') board.Name = 'Tag' board.Parent = part \
         board.Adornee = part assert(board.Adornee == part) \
         board.Size = UDim2.fromOffset(100, 50) assert(board.Size == UDim2.fromOffset(100, 50)) \
         board.SizeOffset = Vector2.new(0, 1) assert(board.SizeOffset == Vector2.new(0, 1)) \
         board.Active = true assert(board.Active) board.Enabled = false assert(not board.Enabled) \
         local player = game:GetService('Players'):GetPlayers()[1] \
         board.PlayerToHideFrom = player assert(board.PlayerToHideFrom == player) \
         assert(not pcall(function() board.PlayerToHideFrom = part end), 'a part is not a player') \
         local surface = Instance.new('SurfaceGui') surface.Parent = part \
         assert(not pcall(function() return surface.Size end), 'a SurfaceGui has no Size') \
         local screen = Instance.new('ScreenGui') \
         assert(not pcall(function() return screen.Adornee end), 'a ScreenGui has no Adornee') \
         local frame = Instance.new('Frame') frame.Size = UDim2.fromOffset(4, 4) \
         assert(frame.Size == UDim2.fromOffset(4, 4)) frame.Active = true assert(frame.Active)",
        "surface",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Tag")
        .unwrap()
        .id;
    let board = BillboardRef::of(&world, id).unwrap();
    assert!(board.active() && !board.enabled());
    assert!(board.player_to_hide_from().is_some());
}

#[test]
fn motor6d_joint_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local a = Object.block() a.Parent = world local b = Object.block() b.Parent = world \
         local motor = Instance.new('Motor6D') motor.Name = 'Hip' motor.Parent = a \
         motor.Object0 = a motor.Object1 = b assert(motor.Object0 == a and motor.Object1 == b) \
         motor.C0 = Transform.new(0, 1, 0) assert(motor.C0.Position == Vector3.new(0, 1, 0)) \
         motor.MaxVelocity = -1 assert(motor.MaxVelocity == 0) \
         motor:SetDesiredAngle(0.5) assert(math.abs(motor.DesiredAngle - 0.5) < 1e-6) \
         local x = motor.Transform:ToEulerAnglesXYZ() assert(math.abs(x - 0.5) < 1e-4) \
         assert(not pcall(function() motor.DesiredAngle = 0/0 end), 'NaN is refused') \
         motor.Transform = Transform.new(1, 0, 0) assert(motor.Transform.Position == Vector3.new(1, 0, 0)) \
         local align = Instance.new('AlignPosition') align.MaxVelocity = 5 assert(align.MaxVelocity == 5)",
        "surface",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Hip")
        .unwrap()
        .id;
    let motor = MotorRef::of(&world, id).unwrap();
    assert!(motor.object0().is_some() && motor.object1().is_some());
    assert_eq!(motor.desired_angle(), 0.5);
}

#[test]
fn keyframe_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local key = Instance.new('Keyframe') key.Name = 'Key' key.Parent = world \
         key.Time = -1 assert(key.Time == 0) key.Time = 0.5 \
         local hip = Instance.new('Pose') hip.Name = 'Hip' key:AddPose(hip) \
         assert(hip.Parent == key and #key:GetPoses() == 1) \
         local knee = Instance.new('Pose') hip:AddSubPose(knee) assert(hip:GetSubPoses()[1] == knee) \
         hip:RemoveSubPose(knee) assert(knee.Parent == nil) \
         assert(not pcall(function() hip:RemoveSubPose(knee) end), 'not a child') \
         hip.Transform = Transform.new(0, 1, 0) assert(hip.Transform.Position == Vector3.new(0, 1, 0)) \
         hip.Weight = 0.5 hip.EasingStyle = Enum.PoseEasingStyle.Cubic \
         hip.EasingDirection = Enum.PoseEasingDirection.In \
         assert(hip.EasingStyle == Enum.PoseEasingStyle.Cubic) \
         assert(not pcall(function() hip:AddPose(knee) end), 'a Pose has no AddPose') \
         assert(not pcall(function() return hip.CoordinateFrame end), 'no CoordinateFrame alias')",
        "surface",
    );
    let world = world.borrow();
    let find = |name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .unwrap()
            .id
    };
    assert_eq!(KeyframeRef::of(&world, find("Key")).unwrap().time(), 0.5);
    let hip = PoseRef::of(&world, find("Hip")).unwrap();
    assert_eq!(hip.easing_style(), PoseEasingStyle::Cubic);
    assert_eq!(hip.easing_direction(), PoseEasingDirection::In);
    assert_eq!(hip.weight(), 0.5);
}

#[test]
fn classes_reject_undeclared_members() {
    let dump: serde_json::Value =
        serde_json::from_str(include_str!("../../astra-api.json")).unwrap();
    let mut names: Vec<&str> = crate::world_api::FAMILIES
        .iter()
        .flat_map(|family| family.members.iter())
        .filter(|member| matches!(member.kind, asterune_api_meta::Kind::Property { .. }))
        .map(|member| member.astra)
        .collect();
    names.sort_unstable();
    names.dedup();
    let classes: std::collections::BTreeMap<&str, &serde_json::Value> = dump["classes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|class| (class["name"].as_str().unwrap(), class))
        .collect();
    let mut script = String::from("local leaks = {}\n");
    for class in classes.values() {
        if class["creatable"] != true || class["service"] == true {
            continue;
        }
        let name = class["name"].as_str().unwrap();
        let mut has = std::collections::BTreeSet::new();
        let mut at = Some(*class);
        while let Some(current) = at {
            has.extend(
                current["members"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|member| member["name"].as_str()),
            );
            at = current["superclass"]
                .as_str()
                .and_then(|superclass| classes.get(superclass).copied());
        }
        let lacks: Vec<String> = names
            .iter()
            .filter(|member| !has.contains(*member))
            .map(|member| format!("'{member}'"))
            .collect();
        if lacks.is_empty() {
            continue;
        }
        script.push_str(&format!(
            "do local ok, made = pcall(Instance.new, '{name}') if ok then \
             for _, member in {{{}}} do \
             if pcall(function() return made[member] end) then \
             table.insert(leaks, '{name}.' .. member) end end end end\n",
            lacks.join(", ")
        ));
    }
    script.push_str("assert(#leaks == 0, table.concat(leaks, ' '))");
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world, "Surface").unwrap();
    run_checked(&host, &script, "leaks");
}

#[test]
fn keyframe_sequence_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local sequence = Instance.new('KeyframeSequence') sequence.Name = 'Clip' \
         sequence.Parent = world sequence.Loop = false \
         sequence.Priority = Enum.AnimationPriority.Movement \
         assert(sequence.Priority == Enum.AnimationPriority.Movement) \
         assert(not pcall(function() sequence.Priority = 3 end), 'a number is not a priority') \
         local key = Instance.new('Keyframe') sequence:AddKeyframe(key) \
         assert(#sequence:GetKeyframes() == 1) sequence:RemoveKeyframe(key) \
         assert(#sequence:GetKeyframes() == 0) \
         assert(not pcall(function() sequence:RemoveKeyframe(key) end), 'not a child') \
         local remote = Instance.new('RemoteEvent') remote.Priority = 5 assert(remote.Priority == 5)",
        "surface",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Clip")
        .unwrap()
        .id;
    let sequence = KeyframeSequenceRef::of(&world, id).unwrap();
    assert!(!sequence.looped());
    assert_eq!(sequence.priority(), AnimationPriority::Movement);
}

#[test]
fn scrolling_frame_canvas_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local scroller = Instance.new('ScrollingFrame') scroller.Name = 'List' \
         scroller.CanvasSize = UDim2.fromOffset(0, 800) assert(scroller.CanvasSize == UDim2.fromOffset(0, 800)) \
         scroller.CanvasPosition = Vector2.new(-5, 40) assert(scroller.CanvasPosition == Vector2.new(0, 40)) \
         scroller.ScrollBarThickness = -3 assert(scroller.ScrollBarThickness == 0) \
         scroller.ScrollBarOpacity = 2 assert(scroller.ScrollBarOpacity == 1) \
         scroller.ScrollBarColor = Color.new(1, 0, 0) scroller.ScrollingEnabled = false \
         local part = Object.block() part.Parent = world \
         local surface = Instance.new('SurfaceGui') surface.Parent = part \
         surface.CanvasSize = Vector2.new(400, 300) assert(surface.CanvasSize == Vector2.new(400, 300)) \
         local frame = Instance.new('Frame') \
         assert(not pcall(function() return frame.CanvasPosition end), 'a Frame has no canvas')",
        "surface",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "List")
        .unwrap()
        .id;
    let scroller = ScrollingFrameRef::of(&world, id).unwrap();
    assert!(!scroller.scrolling_enabled());
    assert_eq!(scroller.canvas_position(), Vec2::new(0.0, 40.0));
}

#[test]
fn lod_group_matches_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local model = Instance.new('Object') model.Name = 'Crate' model.Parent = world \
         local part = Object.block() part.Position = Vector3.new(4, 0, 0) part.Parent = model \
         local lod = model:AddComponent(LodGroup) \
         lod.Mode = Enum.ModelLevelOfDetail.Disabled \
         assert(lod.Mode == Enum.ModelLevelOfDetail.Disabled) \
         lod.VisibilityRange = -1 assert(lod.VisibilityRange == 0) \
         lod.VisibilityRange = 250 \
         assert(not pcall(function() lod.Mode = Enum.Material.Wood end), 'not a level of detail') \
         assert(part.Position == Vector3.new(4, 0, 0), 'the parts stay')",
        "surface",
    );
    let mut world = world.borrow_mut();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Crate")
        .unwrap()
        .id;
    let lod = world.object(id).unwrap().lod_group().unwrap();
    assert_eq!(lod.visibility_range, 250.0);
    let group: Handle<Object> = WorldRead::new(&world).handle(id).unwrap();
    let mut scene = WorldEdit::new(&mut world);
    let mut lod = scene.component_mut::<LodGroup>(group).unwrap();
    lod.set_visibility_range(-3.0).unwrap();
    assert_eq!(
        lod.get().visibility_range,
        0.0,
        "Rust holds it as Astra does"
    );
}

#[test]
fn part_link_families_match_frozen_oracle() {
    for concrete in ["Weld", "NoCollisionConstraint"] {
        agrees_with_the_oracle(&crate::world_api::PART_LINK_LINK, concrete);
        agrees_with_the_oracle(&crate::world_api::PART_LINK_STATE, concrete);
    }
}

#[test]
fn part_link_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local a = Object.block() a.Parent = world local b = Object.block() b.Parent = world \
         local weld = Instance.new('Weld') weld.Name = 'Weld' weld.Parent = a \
         assert(not weld.Active) weld.Object0 = a weld.Object1 = b assert(weld.Active) \
         weld.Enabled = false assert(not weld.Active) weld.Enabled = true \
         assert(not pcall(function() weld.Active = false end), 'Active is read-only') \
         local apart = Instance.new('NoCollisionConstraint') apart.Parent = a \
         apart.Object0 = a apart.Object1 = a assert(not apart.Active, 'one part is not a pair') \
         local motor = Instance.new('Motor6D') motor.Object0 = a assert(motor.Object0 == a)",
        "surface",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Weld")
        .unwrap()
        .id;
    let weld = PartLinkRef::of(&world, id).unwrap();
    assert!(weld.active() && weld.enabled());
}

#[test]
fn api_dump_preserves_property_writability() {
    let dump: serde_json::Value =
        serde_json::from_str(include_str!("../../astra-api.json")).unwrap();
    let mut wrong = Vec::new();
    for class in dump["classes"].as_array().unwrap() {
        let Some(id) = crate::instance::ClassId::from_name(class["name"].as_str().unwrap()) else {
            continue;
        };
        for member in class["members"].as_array().unwrap() {
            let name = member["name"].as_str().unwrap();
            for family in crate::world_api::FAMILIES
                .iter()
                .filter(|family| id.is_a(family.class))
            {
                for declared in family
                    .members
                    .iter()
                    .filter(|declared| declared.astra == name)
                {
                    if let asterune_api_meta::Kind::Property { writable, .. } = declared.kind
                        && member["readOnly"].as_bool() != Some(!writable)
                    {
                        wrong.push(format!("{}.{name}", id.name()));
                    }
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "the dump's writability differs: {wrong:?}"
    );
}

#[test]
fn movement_families_match_frozen_oracle() {
    for family in [
        &crate::world_api::MOVEMENT_TUNING,
        &crate::world_api::MOVEMENT_BODY,
        &crate::world_api::MOVEMENT_DRIVE,
        &crate::world_api::MOVEMENT_MOTION,
    ] {
        agrees_with_the_oracle(family, "Movement");
    }
}

#[test]
fn movement_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_standing(7, "alice", Vec3::ZERO);
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local model = Instance.new('Object') model.Name = 'Robot' model.Parent = world \
         local controller = model:AddComponent(Movement) \
         local walk = model:GetComponent(WalkMode) assert(walk, 'Movement brings its modes') \
         assert(model:GetComponent(FallMode) and model:GetComponent(SwimMode) and model:GetComponent(ClimbMode)) \
         assert(model:GetComponent(FlyMode) == nil, 'flying is asked for') \
         walk.WalkSpeed = 12 assert(walk.WalkSpeed == 12) \
         local fall = model:GetComponent(FallMode) fall.AirJumps = 3 assert(fall.AirJumps == 3) \
         assert(walk.Grounded == false and fall.Airtime == 0) \
         controller.CollisionType = Enum.CharacterCollisionType.InnerBox \
         controller.UpDirection = Vector3.new(0, 5, 0) assert(controller.UpDirection == Vector3.new(0, 1, 0)) \
         assert(controller.Mode == 'Fall') \
         assert(not pcall(function() controller.Mode = 'Fly' end), 'Mode is read-only')",
        "surface",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Robot")
        .unwrap()
        .id;
    let controller = ControllerRef::of(&world, id).unwrap();
    assert_eq!(
        world
            .object(id)
            .and_then(|object| object.walk_mode())
            .map(|walk| walk.walk_speed),
        Some(12.0)
    );
    assert_eq!(
        controller.collision_type(),
        CharacterCollisionType::InnerBox
    );
}

#[test]
fn lighting_exposure_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local lighting = world.Environment or Instance.new('Environment', world) \
         lighting.ShadowColor = Color.new(2, 0, 0) assert(lighting.ShadowColor == Color.new(1, 0, 0)) \
         lighting.ExposureCompensation = 9 assert(lighting.ExposureCompensation == 5) \
         lighting.ExposureCompensation = 0/0 assert(lighting.ExposureCompensation == 5) \
         lighting.MaxExposure = -3 assert(lighting.MinExposure == -3) \
         lighting.ExposureMode = Enum.ExposureMode.Automatic \
         lighting.Tonemapper = Enum.Tonemapper.AgX assert(lighting.Tonemapper == Enum.Tonemapper.AgX) \
         lighting.Style = Enum.LightingStyle.Realistic assert(lighting.Style == Enum.LightingStyle.Realistic) \
         lighting.ShadowSoftness = 2 assert(lighting.ShadowSoftness == 1) \
         assert(math.abs(lighting:GetSunDirection().Magnitude - 1) < 1e-4) \
         assert(typeof(lighting:GetIndirectLight(Vector3.zero)) == 'Color')",
        "surface",
    );
    let world = world.borrow();
    let lighting = EnvironmentRef::of(&world, world.environment_id().unwrap()).unwrap();
    assert_eq!(lighting.exposure_mode(), ExposureMode::Automatic);
    assert_eq!(lighting.tonemapper(), Tonemapper::AgX);
    assert_eq!(
        (lighting.min_exposure(), lighting.max_exposure()),
        (-3.0, -3.0)
    );
}

#[test]
fn scene_frame_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local view = Instance.new('SceneFrame') view.Name = 'Preview' \
         view.FieldOfView = 500 assert(view.FieldOfView == 120) \
         view.Framing = Enum.SceneFraming.Orbit assert(view.Framing == Enum.SceneFraming.Orbit) \
         view.RenderMode = 'Manual' assert(view.RenderMode == Enum.SceneRenderMode.Manual) \
         view.TintTransparency = 3 assert(view.TintTransparency == 1) \
         view.Resolution = 10 assert(view.Resolution == 4) \
         view.LightDirection = Vector3.new(0, -2, 0) assert(view.LightDirection == Vector3.new(0, -1, 0)) \
         local camera = Instance.new('Camera') view.CurrentCamera = camera assert(view.CurrentCamera == camera) \
         assert(not pcall(function() view.CurrentCamera = Object.block() end), 'a Camera or nil') \
         view:Redraw() local center, size = view:GetContentBounds() assert(size == Vector3.zero) \
         camera.FieldOfView = 50 assert(camera.FieldOfView == 50)",
        "surface",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Preview")
        .unwrap()
        .id;
    let view = SceneFrameRef::of(&world, id).unwrap();
    assert_eq!(view.framing(), SceneFraming::Orbit);
    assert_eq!(view.render_mode(), SceneRenderMode::Manual);
    assert!(view.current_camera().is_some());
}

#[test]
fn video_frame_families_match_frozen_oracle() {
    for family in [
        &crate::world_api::VIDEO_FRAME_PLAYBACK,
        &crate::world_api::VIDEO_FRAME_PICTURE,
        &crate::world_api::VIDEO_FRAME_STATE,
    ] {
        agrees_with_the_oracle(family, "VideoFrame");
    }
}

#[test]
fn video_frame_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local video = Instance.new('VideoFrame') video.Name = 'Clip' \
         video.Volume = 20 assert(video.Volume == 10) video.PlaybackSpeed = 9 assert(video.PlaybackSpeed == 8) \
         assert(not pcall(function() video.PlaybackPosition = 0/0 end), 'NaN is refused') \
         video.RolloffMaxDistance = 5 video.RolloffMinDistance = 50 assert(video.RolloffMaxDistance == 50) \
         video.ScaleType = Enum.ScaleType.Tile assert(video.ScaleType == Enum.ScaleType.Stretch) \
         video.ResampleMode = Enum.ResamplerMode.Pixelated video.VideoTransparency = 2 \
         assert(video.VideoTransparency == 1) video.Looped = true video.Autoplay = true \
         assert(video.Status == Enum.AssetStatus.None) \
         assert(not pcall(function() video.Duration = 3 end), 'Duration is read-only') \
         assert(not pcall(function() video.Playing = true end), 'Playing is read-only') \
         local sound = Instance.new('Sound') sound.RollOffMode = Enum.RollOffMode.Linear \
         assert(sound.RollOffMode == Enum.RollOffMode.Linear) \
         local image = Instance.new('ImageLabel') image.ScaleType = Enum.ScaleType.Tile \
         assert(image.ScaleType == Enum.ScaleType.Tile)",
        "surface",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Clip")
        .unwrap()
        .id;
    let video = VideoFrameRef::of(&world, id).unwrap();
    assert!(video.looped() && video.autoplay());
    assert_eq!(video.resample_mode(), ResamplerMode::Pixelated);
    assert_eq!(video.volume(), 10.0);
}

#[test]
fn sound_routing_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local sound = Instance.new('Sound') sound.Name = 'Hum' sound.Parent = world \
         sound.RollOffMode = Enum.RollOffMode.LinearSquare \
         assert(sound.RollOffMode == Enum.RollOffMode.LinearSquare) \
         local group = Instance.new('SoundGroup') group.Parent = world \
         sound.SoundGroup = group assert(sound.SoundGroup == group) \
         assert(not pcall(function() sound.SoundGroup = Object.block() end), 'a SoundGroup or nil') \
         sound.SoundGroup = nil assert(sound.SoundGroup == nil) \
         sound.PlayOnRemove = true assert(sound.PlayOnRemove) \
         assert(sound.Duration == 0) \
         assert(not pcall(function() sound.Duration = 3 end), 'Duration is read-only')",
        "surface",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Hum")
        .unwrap()
        .id;
    let route = SoundRouteRef::of(&world, id).unwrap();
    assert_eq!(route.roll_off_mode(), RollOffMode::LinearSquare);
    assert!(route.play_on_remove() && route.sound_group().is_none());
}

#[test]
fn sound_service_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local service = game:GetService('Audio') \
         service.MasterVolume = 3 assert(service.MasterVolume == 1) \
         local mix = game:GetService('Settings').Audio \
         assert(not pcall(function() mix.DopplerScale = 0/0 end), 'NaN is refused') \
         mix.AmbientReverb = 'Cave' assert(mix.AmbientReverb == 'Cave') \
         assert(service.Listener == nil, 'the camera') \
         local ears = Object.block() ears.Name = 'Ears' ears.Parent = world \
         service.Listener = ears assert(service.Listener == ears) \
         assert(not pcall(function() service.Listener = Instance.new('Folder') end), 'an Object') \
         assert(type(service:GetAudioTime()) == 'number')",
        "surface",
    );
    {
        let world = world.borrow();
        let service = AudioRef::of(&world).unwrap();
        assert_eq!(service.ambient_reverb(), ReverbType::Cave);
        assert_eq!(service.master_volume(), 1.0);
        let ears = service.listener().expect("an Object");
        assert_eq!(world.node(ears.id()).unwrap().name, "Ears");
    }
    AudioMut::of(&mut world.borrow_mut())
        .set_listener(None)
        .unwrap();
    run_checked(
        &host,
        "assert(game:GetService('Audio').Listener == nil)",
        "rust listener",
    );
}

#[test]
fn project_settings_group_by_category() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local Settings = game:GetService('Settings') \
         assert(Settings.Network.ReplicationRate == 20) \
         assert(Settings.Network.Transport == 'Auto') \
         assert(type(Settings.Physics.CollisionGroups) == 'table') \
         local ok, err = pcall(function() Settings.Network.ReplicationRate = 60 end) \
         assert(not ok and tostring(err):find('when the game starts'), tostring(err)) \
         ok, err = pcall(function() Settings.Audio.Volume = 0.1 end) \
         assert(not ok and tostring(err):find('settings menu'), tostring(err)) \
         assert(not pcall(function() return Settings.Physics.Nope end)) \
         Settings.Physics.Gravity = 4 assert(Settings.Physics.Gravity == 4) \
         Settings.Physics.Gravity = -3 assert(Settings.Physics.Gravity == 0, 'clamped') \
         Settings:Set('Physics.Gravity', 4) \
         assert(Settings:Get('Physics.Gravity') == 4)",
        "surface",
    );
    let world = world.borrow();
    assert_eq!(
        world
            .project_settings()
            .get(crate::project_settings::PHYSICS_GRAVITY),
        4.0
    );
    assert_eq!(world.gravity, 4.0);
}

#[test]
fn highlight_matches_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local part = Object.block() part.Name = 'Target' part.Parent = world \
         local box = part:AddComponent(Highlight) \
         box.Color = Color.new(1, 0, 0) assert(box.Color == Color.new(1, 0, 0)) \
         box.Transparency = 2 assert(box.Transparency == 1) box.Transparency = 0.5 \
         box.FillColor = Color.new(0, 1, 0) box.FillTransparency = -1 \
         assert(box.FillTransparency == 0) \
         box.LineThickness = -1 assert(box.LineThickness == 0) box.LineThickness = 0.1 \
         box.Shape = Enum.HighlightShape.Ball assert(box.Shape == Enum.HighlightShape.Ball) \
         box.Enabled = false assert(not box.Enabled) \
         assert(not pcall(function() return Instance.new('Frame').FillColor end), 'a Frame has none')",
        "surface",
    );
    let world = world.borrow();
    let target = world
        .instances()
        .iter()
        .find(|node| node.name == "Target")
        .unwrap()
        .id;
    let highlight = world.object(target).unwrap().highlight().unwrap();
    assert!(!highlight.enabled);
    assert_eq!(highlight.color, [1.0, 0.0, 0.0]);
    assert_eq!(highlight.transparency, 0.5);
    assert_eq!(highlight.fill_color, [0.0, 1.0, 0.0]);
    assert_eq!(highlight.fill_transparency, 0.0);
    assert_eq!(highlight.shape, 1);
    assert!((highlight.line_thickness - 0.1).abs() < 1e-6);
}

#[test]
fn pathfinding_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local part = Object.block() part.Parent = world \
         part.Name = 'Area' \
         local area = part:AddComponent(NavArea, { Label = 'Water' }) area.PassThrough = true \
         assert(area.Label == 'Water' and area.PassThrough) \
         local a = Instance.new('Object') a.Name = 'A' a.Parent = part \
         local b = Instance.new('Object') b.Name = 'B' b.Parent = part \
         local link = Instance.new('PathfindingLink') link.Name = 'Link' link.Parent = world \
         assert(link.IsBidirectional and link.Attachment0 == nil) \
         link.Label = 'Ladder' link.Attachment0 = a link.Attachment1 = b link.IsBidirectional = false \
         assert(link.Attachment0 == a and link.Attachment1 == b and not link.IsBidirectional) \
         assert(not pcall(function() link.Attachment0 = Instance.new('Folder') end), 'an end is an Object') \
         assert(link.Attachment0 == a) \
         assert(not pcall(function() return area.Attachment0 end), 'an area has no ends')",
        "surface",
    );
    let world = world.borrow();
    let find = |name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .unwrap()
            .id
    };
    let area = world.object(find("Area")).unwrap().nav_area().unwrap();
    assert_eq!(area.label, "Water");
    assert!(area.pass_through);
    let link = crate::world_api::PathfindingLinkRef::of(&world, find("Link")).unwrap();
    assert_eq!(link.label(), "Ladder");
    assert_eq!(
        link.attachment0().map(|handle| handle.id()),
        Some(find("A"))
    );
    assert_eq!(
        link.attachment1().map(|handle| handle.id()),
        Some(find("B"))
    );
    assert!(!link.is_bidirectional());
    assert!(crate::world_api::PathfindingLinkRef::of(&world, find("Area")).is_err());
}

#[test]
fn renderable_and_collider_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local part = Object.block() part.Name = 'P' part.Parent = world \
         local look, collider = part:GetComponent(Renderable), part:GetComponent(Collider) \
         look.Reflectance = 2 assert(look.Reflectance == 1) look.Reflectance = 0.25 \
         look.MaterialAsset = 'Set' look.MaterialVariant = 'Mossy' \
         assert(look.MaterialVariant == 'Mossy') \
         look.RenderLayer = Enum.RenderLayer.Viewmodel \
         assert(look.RenderLayer == Enum.RenderLayer.Viewmodel) \
         assert(not pcall(function() look.RenderLayer = Enum.Material.Grass end), 'layer type') \
         look.VisibilityMask = 6 assert(look.VisibilityMask == 6) \
         assert(collider.CollisionGroup == '' or collider.CollisionGroup == 'Default') collider.CollisionGroup = 'Walls' \
         assert(collider.CollisionGroup == 'Walls') \
         collider.Fidelity = Enum.CollisionFidelity.Hull \
         assert(collider.Fidelity == Enum.CollisionFidelity.Hull) \
         assert(collider.CustomPhysicalProperties == nil) \
         collider.CustomPhysicalProperties = PhysicalProperties.new(2, 0.5, 0.25) \
         assert(collider.CustomPhysicalProperties ~= nil) \
         part.Rotation = Vector3.new(0, 90, 0) \
         assert(math.abs(part.Rotation.Y - 90) < 1e-3) \
         assert(not pcall(function() part.Rotation = Vector3.new(0/0, 0, 0) end)) \
         part.Locked = true assert(part.Locked)",
        "surface",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "P")
        .unwrap()
        .id;
    let object = world.object(id).unwrap();
    let look = object.renderable.as_ref().unwrap();
    assert_eq!(look.reflectance, 0.25);
    assert_eq!(look.material_asset.as_deref(), Some("Set"));
    assert_eq!(look.material_variant.as_deref(), Some("Mossy"));
    assert_eq!(look.visibility_mask, 6);
    let collider = object.collider.as_ref().unwrap();
    assert_eq!(collider.collision_group.as_deref(), Some("Walls"));
    assert!(matches!(
        collider.source,
        ColliderSource::FromGeometry {
            fidelity: Fidelity::Hull
        }
    ));
    assert_eq!(collider.custom_physical_properties.unwrap().friction, 0.5);
    let object = read_object(&world, id).unwrap();
    assert!((object.rotation().y - 90.0).abs() < 1e-3);
    assert!(object.locked());
}

#[test]
fn geometry_meshes_and_solids_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local plain = Object.block() plain.Parent = world \
         local shape = plain:GetComponent(Geometry) \
         assert(shape.VertexCount == 0 and not shape.CanSeparate) \
         local p = Object.block() p.Parent = world p.Name = 'Mesh' \
         p:GetComponent(Geometry):MakeEditable() p:GetComponent(Renderable).TextureId = 'example://7' \
         local mesh = p:GetComponent(Geometry) \
         assert(mesh.VertexCount > 0 and mesh.FaceCount > 0 and mesh.TriangleCount > 0) \
         local a = Object.block() a.Name = 'A' a.Parent = world \
         local b = Object.block() b.Position = Vector3.new(1, 0, 0) b.Parent = world \
         local joined = a:Union({ b }) joined.Name = 'Joined' assert(joined:GetComponent(Geometry).CanSeparate) \
         assert(not pcall(function() a:Union({ 'nope' }) end))",
        "surface",
    );
    let mut world = world.borrow_mut();
    let find = |world: &World, name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .unwrap()
            .id
    };
    let mesh = find(&world, "Mesh");
    let object = world.object(mesh).unwrap();
    assert_eq!(
        object.renderable.as_ref().unwrap().texture.as_deref(),
        Some("example://7")
    );
    assert!(object.geometry.as_ref().unwrap().source.mesh().is_some());
    let joined = find(&world, "Joined");
    let handle: Handle<Object> = WorldRead::new(&world).handle(joined).unwrap();
    assert!(
        WorldRead::new(&world)
            .component::<Geometry>(handle)
            .unwrap()
            .can_separate()
    );
    let parts = WorldEdit::new(&mut world)
        .object_mut(handle)
        .unwrap()
        .separate()
        .unwrap();
    assert_eq!(parts.len(), 2);
    assert!(
        world.object(joined).is_none(),
        "separating destroys the union"
    );
}

#[test]
fn body_network_ownership_from_rust() {
    use crate::datamodel::RuntimeContext;
    let mut world = World::new();
    let part = world.spawn(asterune_game_core::world_api::Object::block());
    let handle: Handle<Object> = WorldRead::new(&world).handle(part).unwrap();
    {
        let read = WorldRead::new(&world);
        let body = read.component::<RigidBody>(handle).unwrap();
        assert_eq!(body.network_owner_player(), None);
        assert!(body.network_ownership_auto());
        let object = read.object(handle).unwrap();
        assert!(object.touching().unwrap().is_empty());
        assert!(object.contacts().unwrap().is_empty());
    }
    let mut scene = WorldEdit::new(&mut world);
    let mut body = scene.component_mut::<RigidBody>(handle).unwrap();
    assert!(
        body.set_network_owner(Some(crate::world_api::PlayerId(4242)))
            .is_err(),
        "not here"
    );
    body.set_network_owner(None).unwrap();
    assert!(!body.get().network_ownership_auto());
    body.set_network_ownership_auto().unwrap();
    assert!(body.get().network_ownership_auto());

    let mut client = World::new_with_context(RuntimeContext::Client);
    let part = client.spawn(asterune_game_core::world_api::Object::block());
    let handle: Handle<Object> = WorldRead::new(&client).handle(part).unwrap();
    assert!(matches!(
        WorldEdit::new(&mut client)
            .component_mut::<RigidBody>(handle)
            .unwrap()
            .set_network_owner(None),
        Err(WorldError::Refused { .. })
    ));
}

#[test]
fn touch_event_sides_match_astra() {
    use crate::physics::ContactGeometry;
    let scene = World::new().scene_id();
    let touch = crate::world_api::PartTouch {
        contact: ContactGeometry {
            object0: 1,
            object1: 2,
            position: glam::Vec3::ZERO,
            normal: glam::Vec3::X,
            impulse: 3.0,
        },
        began: true,
    };
    let sides = crate::world_api::TouchSide::of(&touch, scene);
    assert_eq!(sides[0].part.id(), 1);
    assert_eq!(sides[1].part.id(), 2);
    assert_eq!(sides[1].contact.other.id(), 1);
    assert_eq!(sides[1].contact.normal, -glam::Vec3::X);
    let (other, contact) = crate::world_api::ObjectRef::touched(&sides[0]).unwrap();
    assert_eq!(other, crate::world_api::Handle::new(scene, 2));
    assert_eq!(contact.impulse, 3.0);
    assert!(crate::world_api::ObjectRef::touch_ended(&sides[0]).is_none());
}

#[test]
fn video_frame_control_fires_from_world_log() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    let start = world.borrow().video_events().end();
    run_checked(
        &host,
        "local video = Instance.new('VideoFrame') video.Name = 'Clip' \
         local heard = {} \
         for _, name in { 'Played', 'Paused', 'Stopped' } do \
             video[name]:Connect(function() table.insert(heard, name) end) end \
         video:Play() assert(video.Playing) video:Pause() assert(not video.Playing) \
         video:Resume() video:Stop() \
         assert(table.concat(heard, ',') == 'Played,Paused,Played,Stopped', table.concat(heard, ',')) \
         assert(not pcall(function() Instance.new('Frame'):Play() end))",
        "surface",
    );
    let world = world.borrow();
    let events: Vec<_> = world.video_events().since(start).cloned().collect();
    assert_eq!(
        events
            .iter()
            .filter_map(crate::world_api::VideoFrameRef::played)
            .count(),
        2
    );
    assert_eq!(
        events
            .iter()
            .filter_map(crate::world_api::VideoFrameRef::paused)
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter_map(crate::world_api::VideoFrameRef::stopped)
            .count(),
        1
    );
}

#[test]
fn prompt_event_decodes_all_signals() {
    use crate::world_api::PromptsRef;
    let scene = World::new().scene_id();
    let heard = (
        scene,
        crate::world_api::PromptEvent::Triggered {
            prompt: 7,
            player: 3,
        },
    );
    let used = Some((
        crate::world_api::Handle::new(scene, 7),
        crate::world_api::PlayerId(3),
    ));
    assert_eq!(PromptsRef::prompt_triggered(&heard), used);
    assert_eq!(PromptsRef::prompt_button_hold_ended(&heard), used);
    assert!(PromptsRef::prompt_trigger_ended(&heard).is_none());
}

#[test]
fn world_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local w = game:GetService('World') \
         assert(type(w.DistributedGameTime) == 'number') \
         local wall = Object.block() wall.Name = 'Wall' wall:RemoveComponent(RigidBody) \
         wall:GetComponent(Geometry).Size = Vector3.new(4, 4, 1) wall.Position = Vector3.new(0, 10, -5) wall.Parent = w \
         local hit = w:Raycast(Vector3.new(0, 10, 0), Vector3.new(0, 0, -20)) \
         assert(hit and hit.Instance == wall, 'the ray hits the wall') \
         local params = RaycastParams.new() params.FilterType = Enum.RaycastFilterType.Include \
         params.FilterDescendantsInstances = {} \
         assert(w:Raycast(Vector3.new(0, 10, 0), Vector3.new(0, 0, -20), params) == nil) \
         assert(#w:OverlapBox(Transform.new(0, 10, -5), Vector3.new(2, 2, 2)) >= 1) \
         assert(w:GetGravityAt(Vector3.zero).Y < 0)",
        "surface",
    );
    let world = world.borrow();
    let settings = crate::world_api::WorldSettingsRef::of(&world);
    let hit = settings
        .raycast(
            glam::Vec3::new(0.0, 10.0, 0.0),
            glam::Vec3::new(0.0, 0.0, -20.0),
            None,
        )
        .unwrap()
        .expect("Rust's ray hits the wall too");
    assert!((hit.position.z + 4.5).abs() < 0.01);
}

#[test]
fn physics_service_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local physics = game:GetService('Physics') \
         physics:RegisterCollisionGroup('Ghosts') \
         assert(physics:IsCollisionGroupRegistered('Ghosts')) \
         assert(not pcall(function() physics:RegisterCollisionGroup('') end)) \
         physics:CollisionGroupSetCollidable('Ghosts', 'Default', false) \
         assert(not physics:CollisionGroupsAreCollidable('Ghosts', 'Default')) \
         local part = Object.block() part.Name = 'Ghost' part.Parent = world \
         part:GetComponent(Collider).CollisionGroup = 'Ghosts' \
         assert(part:GetComponent(Collider).CollisionGroup == 'Ghosts') \
         assert(not pcall(function() return physics.SetPartCollisionGroup end), 'a collider names its group itself') \
         local found = false \
         for _, group in physics:GetRegisteredCollisionGroups() do \
             if group.name == 'Ghosts' then found = true end end \
         assert(found) \
         physics:UnregisterCollisionGroup('Ghosts') \
         assert(not physics:IsCollisionGroupRegistered('Ghosts'))",
        "surface",
    );
}

fn world_with_settings(json: &str) -> WorldRef {
    let (layers, problems) = crate::project_settings::SettingsLayers::from_project_json(json);
    assert!(problems.is_empty(), "{problems:?}");
    let mut world = World::new();
    world.set_settings_layers(layers);
    WorldRef::new(world)
}

const GHOSTS_AND_WALLS: &str = r#"{ "Physics": {
    "CollisionGroups": ["Ghosts", "Walls"], "Apart": ["Ghosts:Walls"] } }"#;

#[cfg(feature = "physics")]
#[test]
fn settings_collision_groups_govern_scheduled_physics() {
    let world = world_with_settings(GHOSTS_AND_WALLS);
    let host = ScriptHost::new(world.clone(), "Groups").unwrap();
    run_checked(
        &host,
        "local Physics = game:GetService('Physics') \
         assert(Physics:IsCollisionGroupRegistered('Ghosts'), 'known to the first line') \
         assert(not Physics:CollisionGroupsAreCollidable('Ghosts', 'Walls')) \
         assert(Physics:CollisionGroupsAreCollidable('Ghosts', 'Default')) \
         local floor = Object.block({ Physics = 'Static' }) \
         floor:GetComponent(Geometry).Size = Vector3.new(20, 1, 20) \
         floor:GetComponent(Collider).CollisionGroup = 'Walls' floor.Parent = world \
         for index, group in { 'Ghosts', 'Default' } do \
             local body = Object.block() body.Name = group body.Position = Vector3.new(index * 4, 2, 0) \
             body:GetComponent(Collider).CollisionGroup = group body.Parent = world end",
        "start",
    );
    for _ in 0..120 {
        let mut frame = ScheduleFrame::new(1.0 / 60.0, Role::Solo)
            .with_world_step(1.0 / 60.0, crate::SimulationAuthority::Standalone);
        crate::schedule::run_frame(&mut crate::scripting::HeadlessHost(&host), &mut frame);
    }
    run_checked(
        &host,
        "assert(world.Ghosts.Position.Y < -2, 'a ghost falls through a wall') \
         assert(world.Default.Position.Y > 0, 'another body lands on it')",
        "after",
    );
}

#[test]
fn live_setting_change_keeps_scripted_collision_rules() {
    let world = world_with_settings(
        r#"{ "Physics": { "CollisionGroups": ["Ghosts", "Walls", "Cars"], "Apart": ["Ghosts:Walls"] } }"#,
    );
    let host = ScriptHost::new(world, "Groups").unwrap();
    run_checked(
        &host,
        "local Physics = game:GetService('Physics') \
         Physics:CollisionGroupSetCollidable('Ghosts', 'Walls', true) \
         Physics:UnregisterCollisionGroup('Cars') \
         Physics:RegisterCollisionGroup('Boats') \
         game:GetService('Settings').Physics.Gravity = 4 \
         assert(Physics:CollisionGroupsAreCollidable('Ghosts', 'Walls')) \
         assert(not Physics:IsCollisionGroupRegistered('Cars')) \
         assert(Physics:IsCollisionGroupRegistered('Boats'))",
        "rules",
    );
}

#[test]
fn player_families_from_rust() {
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_standing(7, "alice", glam::Vec3::ZERO);
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local player = game:GetService('Players'):GetPlayers()[1] \
         assert(type(player.UserId) == 'number') \
         assert(not player:IsGuest())",
        "surface",
    );
    let mut world = world.borrow_mut();
    crate::world_api::PlayerMut::unchecked(&mut world, 7)
        .kick(Some("bye".into()))
        .unwrap();
    assert_eq!(world.take_kick_requests(), vec![(7, "bye".to_owned())]);
    let mut client = World::new_with_context(crate::datamodel::RuntimeContext::Client);
    client.add_player_standing(9, "Guest", glam::Vec3::ZERO);
    assert!(
        crate::world_api::PlayerMut::unchecked(&mut client, 9)
            .kick(None)
            .is_err()
    );
}

#[test]
fn replication_service_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_standing(7, "alice", glam::Vec3::ZERO);
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local replication = game:GetService('Replication') \
         local player = game:GetService('Players'):GetPlayers()[1] \
         local crate = Instance.new('Folder') crate.Parent = world \
         assert(replication:SetAlwaysRelevant(crate)) assert(replication:IsAlwaysRelevant(crate)) \
         assert(replication:GetAudience(crate) == nil) \
         replication:SetAudience(crate, { player }) \
         assert(#replication:GetAudience(crate) == 1 and replication:GetAudience(crate)[1] == player) \
         local volume = replication:AddInterestVolume(player, Vector3.new(0, 0, 0), 30) \
         assert(replication:RemoveInterestVolume(volume)) \
         replication:SetStreamingRadius(player, 50) \
         assert(not pcall(function() replication:SetStreamingRadius(player, -1) end))",
        "surface",
    );
}

#[test]
fn players_roster_from_rust() {
    let mut world = World::new();
    world.add_player_standing(7, "alice", glam::Vec3::ZERO);
    let roster = crate::world_api::RosterRef::of(&world);
    assert_eq!(roster.num_players(), 1);
    assert_eq!(roster.local_player(), None, "a server has no local player");
    assert_eq!(
        roster.players().unwrap(),
        vec![crate::world_api::PlayerId(7)]
    );
    assert_eq!(
        roster.player_by_user_id(7).unwrap(),
        Some(crate::world_api::PlayerId(7))
    );
    assert_eq!(roster.player_by_user_id(8).unwrap(), None);
    assert!(
        crate::world_api::RosterMut::for_caller(&mut world, false)
            .chat("hi".into())
            .is_err()
    );
}

#[test]
fn players_joining_and_leaving_decode_from_world_log() {
    let mut world = World::new();
    let start = world.player_events().end();
    world.note_player_joined(4);
    world.note_player_leaving(4);
    let events: Vec<_> = world.player_events().since(start).copied().collect();
    assert_eq!(
        crate::world_api::RosterRef::player_added(&events[0]),
        Some((crate::world_api::PlayerId(4),))
    );
    assert!(crate::world_api::RosterRef::player_removing(&events[0]).is_none());
    assert_eq!(
        crate::world_api::RosterRef::player_removing(&events[1]),
        Some((crate::world_api::PlayerId(4),))
    );
}

#[test]
fn time_from_rust() {
    let mut world = World::new();
    let time = crate::world_api::TimeRef::of(&world);
    assert!(time.is_server() && !time.is_client() && !time.is_studio());
    assert!(time.running() && !time.editing());
    world.advance_clock(2.5);
    assert_eq!(crate::world_api::TimeRef::of(&world).now(), world.clock());
    crate::world_api::TimeMut::of(&mut world)
        .set_fixed_tick_rate(500.0)
        .unwrap();
    assert_eq!(crate::world_api::TimeRef::of(&world).fixed_tick_rate(), 240);
    assert!(
        crate::world_api::TimeMut::of(&mut world)
            .set_fixed_tick_rate(0.0)
            .is_err()
    );
}

#[test]
fn data_model_uses_world_identity() {
    let world = WorldRef::new(World::new());
    {
        let mut world = world.borrow_mut();
        world.places_mut().set_place_id(42);
        world.set_server_id("job-1");
        world.set_game_identity(crate::session::GameIdentity {
            game_id: 7,
            place_version: 3,
            private_server_id: "vip".into(),
            private_server_owner_id: 13,
        });
    }
    {
        let world = world.borrow();
        let game = crate::world_api::DataModelRef::of(&world);
        assert_eq!(game.place_id(), 42);
        assert_eq!(game.server_id(), "job-1");
        assert_eq!(game.game_id(), 7);
        assert_eq!(game.place_version(), 3);
        assert_eq!(game.private_server_id(), "vip");
        assert_eq!(game.private_server_owner_id(), 13);
    }
    let host = ScriptHost::new(world, "Test").unwrap();
    run_checked(
        &host,
        r#"
        assert(game.PlaceId == 42 and game.ServerId == "job-1")
        assert(game.GameId == 7 and game.PlaceVersion == 3)
        assert(game.PrivateServerId == "vip" and game.PrivateServerOwnerId == 13)
        assert(not pcall(function() game.GameId = 1 end))
        "#,
        "identity",
    );
}

#[test]
fn gui_service_families_match_frozen_oracle() {
    for family in [
        &crate::world_api::GUI_SERVICE_FOCUS,
        &crate::world_api::GUI_SERVICE_SCREEN,
        &crate::world_api::GUI_SERVICE_QUERIES,
        &crate::world_api::GUI_SERVICE_CORE,
        &crate::world_api::GUI_SERVICE_SIGNALS,
    ] {
        agrees_with_the_oracle(family, "UI");
    }
}

#[test]
fn gui_service_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let (a, b) = {
        let mut world = world.borrow_mut();
        let a = world.create_instance(ClassId::Frame).unwrap();
        let b = world.create_instance(ClassId::Frame).unwrap();
        (a, b)
    };
    {
        let mut world = world.borrow_mut();
        let scene = world.scene_id();
        let mut edit = crate::world_api::WorldEdit::new(&mut world);
        let mut gui = edit.ui_mut().unwrap();
        gui.set_focused_object(Some(crate::world_api::Handle::new(scene, a)))
            .unwrap();
        gui.set_focused_object(Some(crate::world_api::Handle::new(scene, b)))
            .unwrap();
        gui.set_menu_is_open(true).unwrap();
        gui.set_global_gui_inset(0, 36, 0, 0).unwrap();
        let read = edit.read();
        let gui = read.ui().unwrap();
        assert_eq!(gui.focused_object().map(|handle| handle.id()), Some(b));
        assert!(gui.menu_is_open());
        assert_eq!(
            gui.get_gui_inset().unwrap(),
            (glam::Vec2::new(0.0, 36.0), glam::Vec2::ZERO)
        );
        let (events, _) = read.ui_events_since(0);
        use crate::world::GuiServiceEventKind as K;
        assert_eq!(
            events.iter().map(|event| event.kind).collect::<Vec<_>>(),
            [K::MenuOpened]
        );
        use crate::world::gui_input::GuiInputKind as G;
        let (input, _) = read.gui_input_since(0);
        assert_eq!(
            input
                .iter()
                .map(|event| (event.target, event.kind))
                .collect::<Vec<_>>(),
            [
                (a, G::Focused),
                (
                    a,
                    G::FocusLost {
                        enter_pressed: false,
                        cancelled: false
                    }
                ),
                (b, G::Focused),
            ]
        );
    }
    let host = ScriptHost::new(world, "Surface").unwrap();
    run_checked(
        &host,
        r#"
        local gui = game:GetService("UI")
        local opened, closed, gained = 0, 0, 0
        gui.MenuOpened:Connect(function() opened += 1 end)
        gui.MenuClosed:Connect(function() closed += 1 end)
        local hud = Instance.new("ScreenGui")
        local a = Instance.new("Frame")
        a.Parent = hud
        local b = Instance.new("Frame")
        b.Parent = hud
        a.Focused:Connect(function() gained += 1 end)
        gui:SetMenuIsOpen(true)
        gui:SetMenuIsOpen(true)
        gui:SetMenuIsOpen(false)
        assert(opened == 1 and closed == 1, "menu signals fire on a change")
        gui.FocusedObject = a
        assert(gui.FocusedObject == a, "focused")
        assert(gained == 1, "gained " .. gained)
        b.Focusable = true
        gui:FocusFirst(hud)
        assert(gui.FocusedObject == b, "FocusFirst picks the focusable element")
        assert(gui.FocusVisible, "as the keyboard would")
        local top, bottom = gui:GetGuiInset()
        assert(top == Vector2.new(0, 36) and bottom == Vector2.zero)
        assert(typeof(gui:GetScreenResolution()) == "Vector2")
        assert(gui:IsWindows() == false or gui:IsWindows() == true)
        assert(gui:GetBuiltInEnabled(Enum.BuiltInUI.Chat))
        gui:SetBuiltInEnabled(Enum.BuiltInUI.Chat, false)
        assert(not gui:GetBuiltInEnabled(Enum.BuiltInUI.Chat))
        assert(not pcall(function() gui.FocusedObject = Object.block() end))
        assert(not pcall(function() gui.MenuIsOpen = false end))
        assert(not pcall(function() gui:RequestCoreAction("Explode") end))
        assert(not pcall(function() gui:SetCoreSetting("x", 1) end), "core scripts alone")
        "#,
        "gui-service",
    );
}

#[test]
fn instance_families_match_frozen_oracle() {
    for family in [
        &crate::world_api::INSTANCE_IDENTITY,
        &crate::world_api::INSTANCE_QUERIES,
        &crate::world_api::INSTANCE_EDITS,
        &crate::world_api::INSTANCE_SIGNALS,
    ] {
        agrees_with_the_oracle(family, "Folder");
    }
}

#[test]
fn instance_families_match_api_registry() {
    use crate::world_api::{InstanceEvent, InstanceRef};
    let world = WorldRef::new(World::new());
    {
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let root = scene.world_root().upcast::<crate::world_api::Instance>();
        let start = scene.read().instance_events_end();
        let crate_ = scene.spawn(Object::empty(), root).unwrap();
        let lid = scene.spawn(Object::block(), crate_).unwrap();
        {
            let mut instance = scene.instance_mut(crate_).unwrap();
            instance.set_name("Crate".into()).unwrap();
            instance.set_archivable(false).unwrap();
            instance
                .set_attribute("Loot".into(), Variant::Int(3))
                .unwrap();
            instance.add_tag("Breakable".into()).unwrap();
            assert!(
                instance.add_tag(String::new()).is_err(),
                "a tag is non-empty"
            );
        }
        scene
            .instance_mut(lid)
            .unwrap()
            .set_name("Lid".into())
            .unwrap();
        scene.world().drain_instance_events();
        let read = scene.read();
        let instance = read.instance(crate_).unwrap();
        assert_eq!(instance.name(), "Crate");
        assert_eq!(instance.class_name(), "Object");
        assert!(!instance.archivable());
        assert_eq!(instance.parent(), Some(root));
        assert!(instance.is_a("Object".into()).unwrap());
        assert_eq!(
            instance.find_first_child("Lid".into(), None).unwrap(),
            Some(lid.upcast())
        );
        assert_eq!(
            instance
                .find_first_child_which_is_a("Object".into(), None)
                .unwrap(),
            Some(lid.upcast())
        );
        assert_eq!(instance.get_children().unwrap(), [lid.upcast()]);
        assert_eq!(instance.get_full_name().unwrap(), "World.Crate");
        assert_eq!(
            read.instance(lid)
                .unwrap()
                .find_first_ancestor_of_class("Object".into())
                .unwrap(),
            Some(crate_.upcast())
        );
        assert!(instance.is_ancestor_of(Some(lid.upcast())).unwrap());
        assert_eq!(
            instance.get_attribute("Loot".into()).unwrap(),
            Some(Variant::Int(3))
        );
        assert_eq!(instance.get_tags().unwrap(), ["Breakable"]);
        let (events, _) = read.instance_events_since(start);
        let heard: Vec<(String, crate::world_api::Handle<crate::world_api::Instance>)> = events
            .iter()
            .filter_map(|event| {
                InstanceRef::child_added(event)
                    .map(|(child,)| ("ChildAdded".into(), child))
                    .or_else(|| {
                        InstanceRef::descendant_added(event)
                            .map(|(added,)| ("DescendantAdded".into(), added))
                    })
            })
            .collect();
        assert!(heard.contains(&("ChildAdded".into(), lid.upcast())));
        assert!(heard.contains(&("DescendantAdded".into(), lid.upcast())));
        assert!(events.iter().any(|event| {
            InstanceRef::attribute_changed(event).is_some_and(|(name,)| name == "Loot")
        }));
        assert!(
            scene
                .instance_mut(crate_)
                .unwrap()
                .clone_instance()
                .is_err()
        );
        scene.instance_mut(crate_).unwrap().destroy().unwrap();
        scene.world().drain_instance_events();
        let (events, _) = scene.read().instance_events_since(start);
        assert!(
            events
                .iter()
                .any(|event| matches!(event, InstanceEvent::Destroyed { .. })
                    && InstanceRef::destroying(event).is_some())
        );
    }
    let host = ScriptHost::new(world, "Surface").unwrap();
    run_checked(
        &host,
        r#"
        local box = Instance.new("Folder")
        box.Name = "Box"
        local added, descendants, ancestry, attribute, changed = 0, 0, 0, nil, nil
        box.ChildAdded:Connect(function(child) added += 1 end)
        box.DescendantAdded:Connect(function() descendants += 1 end)
        box.AttributeChanged:Connect(function(name) attribute = name end)
        box.Changed:Connect(function(property) changed = property end)
        local inner = Instance.new("Folder")
        inner.AncestryChanged:Connect(function(child, parent) ancestry += 1 end)
        inner.Parent = box
        local leaf = Instance.new("Folder")
        leaf.Name = "Leaf"
        leaf.Parent = inner
        box.Parent = world
        box:SetAttribute("Loot", 5)
        box.Name = "Chest"
        _G.check = function()
        assert(added == 1, "ChildAdded " .. added)
        assert(descendants == 2, "DescendantAdded " .. descendants)
        assert(ancestry >= 1, "AncestryChanged")
        assert(attribute == "Loot" and changed ~= nil)
        assert(box.ClassName == "Folder" and box:IsA("Instance"))
        assert(box:FindFirstChild("Leaf", true) == leaf)
        assert(box:FindFirstDescendant("Leaf") == leaf)
        assert(leaf:FindFirstAncestor("Chest") == box)
        assert(leaf:FindFirstAncestorWhichIsA("Folder") == inner)
        assert(box:FindFirstChildOfClass("Folder") == inner)
        assert(#box:GetChildren() == 1 and #box:GetDescendants() == 2)
        assert(leaf:IsDescendantOf(box) and box:IsAncestorOf(leaf))
        assert(not leaf:IsDescendantOf(nil))
        assert(box:GetFullName() == "World.Chest")
        assert(box:GetAttribute("Loot") == 5 and box:GetAttributes().Loot == 5)
        box:AddTag("Breakable")
        assert(box:HasTag("Breakable") and box:GetTags()[1] == "Breakable")
        box:RemoveTag("Breakable")
        box:AddTag("A") box:ClearTags()
        assert(#box:GetTags() == 0)
        local ok, err = pcall(function() box:SetAttribute("ASTNope", 1) end)
        assert(not ok and string.find(tostring(err), "not a valid attribute name"), tostring(err))
        assert(not pcall(function() box:AddTag("") end))
        assert(not pcall(function() box.Parent = 5 end))
        local copy = box:Clone()
        assert(copy.Name == "Chest" and copy.Parent == nil and copy:FindFirstChild("Leaf", true))
        local destroying = false
        copy.Destroying:Connect(function() destroying = true end)
        copy:Destroy()
        box:ClearAllChildren()
        _G.after = function()
            assert(destroying, "Destroying")
            assert(#box:GetChildren() == 0)
            box.Archivable = false
            assert(box.Archivable == false)
        end
        end
        "#,
        "instance",
    );
    ScriptRuntime::run_script_system(
        &host,
        ScriptSystem::InstanceEvents,
        &mut ScheduleFrame::new(0.0, Role::Solo),
    );
    run_checked(&host, "_G.check()", "instance-heard");
    ScriptRuntime::run_script_system(
        &host,
        ScriptSystem::InstanceEvents,
        &mut ScheduleFrame::new(0.0, Role::Solo),
    );
    run_checked(&host, "_G.after()", "instance-destroyed");
}

#[test]
fn single_member_families_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = Object.block() p:RemoveComponent(RigidBody) p.Parent = world \
         local d = Instance.new('Decal') d.Name = 'Decal' d.Face = Enum.NormalId.Top d.Parent = p \
         assert(d.Face == Enum.NormalId.Top, 'check 1') \
         assert(d.Tiled == false, 'check 2') \
         local t = Instance.new('Decal') t.Name = 'Tiles' t.Tiled = true t.MetersPerTileU = 2 t.MetersPerTileV = -1 t.Parent = p \
         assert(t.MetersPerTileU == 2 and math.abs(t.MetersPerTileV - 0.5) < 1e-6, 'check 3') \
         local k = Instance.new('Keyframe') k.Parent = world local m = Instance.new('KeyframeMarker') m.Name = 'Marker' m.Value = 'step' m.Parent = k \
         assert(m.Value == 'step', 'check 5') \
         local g = Instance.new('AnimationGraph') assert(not pcall(function() g.GraphData = 'nope' end), 'check 6') \
         assert(not pcall(function() return Accessory end) or Accessory == nil, 'check 7') \
         local q = Object.block() q:RemoveComponent(RigidBody) q.Position = Vector3.new(500, 500, 500) q.Parent = world \
         assert(not world:AreTouchingOthers({q}, 0), 'check 10') \
         local rig = Instance.new('Object') rig:AddComponent(Animator) assert(#rig:GetRigJoints() == 0, 'check 11') assert(not pcall(function() return Instance.new('Folder'):GetRigJoints() end), 'check 11b') \
         assert(not pcall(function() return Instance.new('Folder').ResetUIOnSpawn end), 'check 12')",
        "surface",
    );
    let world = world.borrow();
    let find = |name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .unwrap()
            .id
    };
    assert_eq!(
        crate::world_api::DecalRef::of(&world, find("Decal"))
            .unwrap()
            .face(),
        crate::world_api::NormalId::Top
    );
    assert!(
        !crate::world_api::DecalRef::of(&world, find("Decal"))
            .unwrap()
            .tiled()
    );
    let tiles = crate::world_api::DecalRef::of(&world, find("Tiles")).unwrap();
    assert!(tiles.tiled());
    assert_eq!(tiles.meters_per_tile_u(), 2.0);
    assert_eq!(
        crate::world_api::KeyframeMarkerRef::of(&world, find("Marker"))
            .unwrap()
            .value(),
        "step"
    );
}

#[test]
fn explosion_hits_decode_from_world_log() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = Object.block({ Physics = 'Static' }) p.Name = 'Near' p.Position = Vector3.new(1, 0, 0) p.Parent = world \
         local e = Instance.new('Explosion') e.Position = Vector3.zero e.BlastRadius = 4 \
         _G.heard = {} e.Hit:Connect(function(part, distance) table.insert(_G.heard, {part, distance}) end) \
         e.Parent = world",
        "explode",
    );
    world.borrow_mut().step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        "assert(#_G.heard >= 1, 'heard a hit') assert(_G.heard[1][1].Name == 'Near') \
         assert(math.abs(_G.heard[1][2] - 1) < 1e-3)",
        "heard",
    );
    let world = world.borrow();
    let (hits, _) = WorldRead::new(&world).explosion_hits_since(0);
    assert!(hits.iter().any(|hit| (hit.distance - 1.0).abs() < 1e-3));
}

#[cfg(feature = "terrain")]
#[test]
fn terrain_from_rust_and_astra_agree() {
    let world = WorldRef::new(World::new());
    {
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let mut terrain = scene.terrain_mut().unwrap();
        let grass = crate::world_api::Material::named("Grass").unwrap();
        terrain
            .fill_block(
                crate::world_api::Transform::from_position(glam::Vec3::new(0.0, -2.0, 0.0)),
                glam::Vec3::new(8.0, 4.0, 8.0),
                grass.into(),
            )
            .unwrap();
        assert!(
            terrain
                .fill_ball(
                    glam::Vec3::ZERO,
                    2.0,
                    crate::world_api::Material::named("Water").unwrap().into()
                )
                .is_err()
        );
        terrain
            .set_material_color(grass.into(), crate::world_api::Color::new(1.0, 0.0, 0.0))
            .unwrap();
        let copy = scene.read().terrain().unwrap();
        let height = copy.get_height(3.0, 3.0).unwrap();
        assert_eq!(height, Some(0.0));
        let (distance, normal, material) = copy.sample(glam::Vec3::new(1.0, 0.25, 1.0)).unwrap();
        assert!((distance - 0.25).abs() < 0.01, "{distance}");
        assert!(normal.y > 0.99, "{normal}");
        assert_eq!(material, grass);
        let region = copy
            .copy_region(crate::world_api::Region3 {
                min: glam::Vec3::new(0.0, -2.0, 0.0),
                max: glam::Vec3::new(2.0, 1.0, 2.0),
            })
            .unwrap();
        let mut terrain = scene.terrain_mut().unwrap();
        let pasted = terrain
            .paste_region(region, glam::Vec3::new(40.0, 0.0, 40.0), None)
            .unwrap();
        assert!(pasted);
        let job = terrain
            .clear_region_async(crate::world_api::Region3 {
                min: glam::Vec3::new(40.0, 0.0, 40.0),
                max: glam::Vec3::splat(43.0),
            })
            .unwrap();
        scene.world().settle_terrain_jobs();
        assert!(scene.world().terrain_job(job.id()).is_some());
        drop(job);
    }
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local t = world.Terrain \
         assert(t:GetMaterialColor(Enum.Material.Grass) == Color.new(1, 0, 0), 'colour') \
         assert(t:GetHeight(3, 3) == 0, 'height') \
         local distance, _, material = t:Sample(Vector3.new(1, 0.25, 1)) \
         assert(math.abs(distance - 0.25) < 0.01 and material == Enum.Material.Grass, 'sample') \
         assert(not pcall(function() t:FillBall(Vector3.zero, 2, Enum.Material.Water) end), 'water refused') \
         assert(t:Sculpt('Add', Vector3.new(0, 30, 0), 2, { Material = Enum.Material.Mud }), 'sculpt') \
         local job = t:FillRegionAsync(Region3.new(Vector3.new(0, 40, 0), Vector3.new(2.0, 41.0, 2.0)), Enum.Material.Snow) \
         assert(job.Status == Enum.TerrainJobStatus.Running, 'job')",
        "terrain",
    );
}

#[test]
fn vr_service_families_match_frozen_oracle() {
    for family in [
        &crate::world_api::VR_SERVICE_STATE,
        &crate::world_api::VR_SERVICE_SETTINGS,
        &crate::world_api::VR_SERVICE_QUERIES,
        &crate::world_api::VR_SERVICE_ACTIONS,
        &crate::world_api::VR_SERVICE_SIGNALS,
    ] {
        agrees_with_the_oracle(family, "VR");
    }
}

#[test]
fn vr_uses_world_without_vm() {
    let mut world = World::new();
    assert!(world.set_vr_device(Some("Test headset")).is_empty());
    let mut frame = crate::vr::VrFrameInput {
        head: Some((glam::Vec3::new(0.0, 1.6, 0.0), glam::Quat::IDENTITY)),
        ..Default::default()
    };
    frame.hands[1].connected = true;
    frame.hands[1].profile = "Test".into();
    frame.hands[1].pressed = crate::vr::VrButton::Primary.bit();
    let input = world.set_vr_frame(frame);
    assert!(input.iter().any(|(event, _)| event.state == 0), "{input:?}");
    let scene = WorldRead::new(&world);
    let (events, cursor) = scene.vr_events_since(0);
    assert!(events.iter().any(|event| matches!(
        event,
        crate::vr::VrEvent::UserTransformChanged { part: 0, .. }
    )));
    assert!(
        events
            .iter()
            .any(|event| crate::world_api::VrRef::button_down(event)
                == Some((
                    crate::world_api::UserTransform::RightHand,
                    crate::world_api::ControllerButton::Primary
                )))
    );
    assert!(
        events
            .iter()
            .any(|event| crate::world_api::VrRef::controller_connected(event)
                == Some((
                    crate::world_api::UserTransform::RightHand,
                    "Test".to_owned()
                )))
    );
    assert_eq!(scene.vr_events_since(cursor).0.len(), 0);
    let service = scene.vr_service().unwrap();
    assert!(service.vr_enabled());
    assert_eq!(
        service
            .get_user_transform(crate::world_api::UserTransform::Head)
            .unwrap()
            .position
            .y,
        1.6
    );
    let mut scene = WorldEdit::new(&mut world);
    let mut service = scene.vr_service_mut().unwrap();
    service
        .set_turn_mode(crate::world_api::VrTurnMode::Smooth)
        .unwrap();
    assert!(
        service
            .set_dominant_hand(crate::world_api::UserTransform::Head)
            .is_err()
    );
    service.turn(90.0).unwrap();
    service.recenter_user_head().unwrap();
    assert_eq!(world.take_vr_requests().len(), 2);
    assert_eq!(world.vr().comfort.turn_mode, 1);
    assert!(
        world
            .vr()
            .events
            .since(cursor)
            .any(|event| matches!(event, crate::vr::VrEvent::Recentered))
    );
}

#[test]
fn input_service_families_match_frozen_oracle() {
    for family in [
        &crate::world_api::INPUT_SERVICE_DEVICES,
        &crate::world_api::INPUT_SERVICE_QUERIES,
        &crate::world_api::INPUT_SERVICE_GAMEPADS,
        &crate::world_api::INPUT_SERVICE_SIGNALS,
    ] {
        agrees_with_the_oracle(family, "Input");
    }
}

#[test]
fn input_service_uses_world_without_vm() {
    let mut world = World::new();
    world.gamepad_connected(0, "Pad");
    world.dispatch_input(
        crate::input::InputEvent {
            input_type: 8,
            state: 0,
            key_code: 119,
            position: glam::Vec3::ZERO,
            delta: glam::Vec3::ZERO,
        },
        false,
    );
    world.dispatch_touch_tap(glam::Vec2::new(4.0, 5.0), true);
    let scene = WorldRead::new(&world);
    let input = scene.input_settings();
    assert!(
        input
            .is_down(crate::world_api::HeldInput::Key(crate::world_api::KeyCode(
                119
            )))
            .unwrap()
    );
    assert_eq!(input.get_connected_gamepads().unwrap().len(), 1);
    assert_eq!(
        input
            .get_gamepad_name(crate::world_api::InputType(
                crate::enums::USER_INPUT_TYPE_GAMEPAD1
            ))
            .unwrap()
            .as_deref(),
        Some("Pad")
    );
    assert!(
        input
            .get_gamepad_name(crate::world_api::InputType(8))
            .is_err()
    );
    assert_eq!(
        input.get_pressed().unwrap()[0].key_code,
        crate::world_api::KeyCode(119)
    );
    let (records, _) = scene.input_records_since(0);
    assert!(
        records
            .iter()
            .any(|record| crate::world_api::InputRef::gamepad_connected(record).is_some())
    );
    assert!(records.iter().any(|record| {
        crate::world_api::InputRef::began(record).is_some_and(|(object, processed)| {
            object.key_code == crate::world_api::KeyCode(119) && !processed
        })
    }));
    assert!(
        records
            .iter()
            .any(|record| crate::world_api::InputRef::touch_tap(record)
                == Some((vec![glam::Vec2::new(4.0, 5.0)], true)))
    );
    world.rumble(crate::input_actions::Rumble {
        low: 0.5,
        ..Default::default()
    });
    let mut scene = WorldEdit::new(&mut world);
    let mut input = scene.input_settings_mut();
    assert!(
        input
            .set_gamepad_button_map(crate::world_api::KeyCode(119), None)
            .is_err()
    );
    assert_eq!(world.input_mut().take_vibrations().len(), 1);
}

#[test]
fn image_layout_matches_api_registry() {
    agrees_with_the_oracle(&crate::world_api::GUI_OBJECT_IMAGE, "ImageLabel");
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local i = Instance.new('ImageLabel') i.Name = 'Picture' \
         i.ImageTransparency = 2 assert(i.ImageTransparency == 1) \
         i.ImageRectOffset = Vector2.new(-4, 8) assert(i.ImageRectOffset == Vector2.new(0, 8)) \
         i.ScaleType = Enum.ScaleType.Slice i.SliceScale = 40 assert(i.SliceScale == 16) \
         i.SliceCenter = {1, 2, 3, 4} assert(i.SliceCenter == Rect.new(1, 2, 3, 4)) \
         i.ResampleMode = Enum.ResamplerMode.Pixelated i.TileSize = UDim2.fromOffset(16, 16) \
         i.Parent = world \
         assert(not pcall(function() Instance.new('Frame').SliceScale = 2 end))",
        "surface",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Picture")
        .unwrap()
        .id;
    let scene = WorldRead::new(&world);
    let handle: Handle<crate::world_api::GuiObject> = scene.handle(id).unwrap();
    let gui = scene.gui(handle).unwrap();
    assert_eq!(gui.scale_type(), crate::world_api::ScaleType::Slice);
    assert_eq!(
        gui.resample_mode(),
        crate::world_api::ResamplerMode::Pixelated
    );
    assert_eq!(gui.slice_center().max, glam::Vec2::new(3.0, 4.0));
    assert_eq!(gui.tile_size(), crate::world::UDim2::new(0.0, 16, 0.0, 16));
}

#[test]
fn small_services_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local http = game:GetService('Http') http.HttpEnabled = true \
         assert(#http:GenerateGUID(false) == 36 and http:GenerateGUID():sub(1, 1) == '{') \
         assert(http:UrlEncode('a b&c') == 'a%20b%26c') \
         local tween = game:GetService('Tweens') \
         assert(tween:GetValue(0.5, Enum.EasingStyle.Linear, Enum.EasingDirection.In) == 0.5) \
         local p, v = tween:SmoothDamp(Vector3.zero, Vector3.new(10, 0, 0), Vector3.zero, 0.5) \
         assert(p.X > 0 and v.X > 0) \
         local f = Instance.new('Folder') f:AddTag('Loot') f.Parent = world \
         local tags = game:GetService('Tags') \
         assert(#tags:GetTagged('Loot') == 1 and tags:GetTagged('Loot')[1] == f) \
         assert(table.find(tags:GetAllTags(), 'Loot')) \
         assert(f:GetDebugId(2) ~= '') \
         local size = game:GetService('Text'):GetTextSize('Hello', 14, Enum.FontWeight.Regular, Vector2.new(0, 0)) \
         assert(size.X > 0 and size.Y > 0)",
        "surface",
    );
    let world = world.borrow();
    assert!(WorldRead::new(&world).http().unwrap().http_enabled());
    let scene = WorldRead::new(&world);
    let tween = crate::world_api::TweensRef::of(
        &world,
        world.data_model.get_service(ClassId::Tweens).unwrap(),
    )
    .unwrap();
    assert_eq!(
        tween
            .get_value(
                1.0,
                crate::world_api::EasingStyle::Quad,
                crate::world_api::EasingDirection::Out
            )
            .unwrap(),
        1.0
    );
    let tags =
        crate::world_api::TagsRef::of(&world, world.data_model.get_service(ClassId::Tags).unwrap())
            .unwrap();
    assert_eq!(tags.get_tagged("Loot".into()).unwrap().len(), 1);
    let _ = scene;
}

#[test]
fn shader_source_families_match_frozen_oracle() {
    agrees_with_the_oracle(&crate::world_api::SURFACE_SHADER_SOURCE, "SurfaceShader");
    agrees_with_the_oracle(&crate::world_api::SURFACE_SHADER_COMPILE, "SurfaceShader");
    agrees_with_the_oracle(
        &crate::world_api::PARTICLE_OPERATOR_SOURCE,
        "ParticleOperator",
    );
    agrees_with_the_oracle(
        &crate::world_api::PARTICLE_OPERATOR_COMPILE,
        "ParticleOperator",
    );
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local s = Instance.new('SurfaceShader') s.Name = 'Shader' s.Source = 'fn main() {}' \
         assert(s.Source == 'fn main() {}' and s.CompileError == nil and s.Compiled == false) \
         assert(not pcall(function() s.Source = string.rep('x', 70000) end)) s.Parent = world",
        "shader",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Shader")
        .unwrap()
        .id;
    assert_eq!(
        crate::world_api::SurfaceShaderRef::of(&world, id)
            .unwrap()
            .source(),
        "fn main() {}"
    );
    assert!(crate::world_api::ParticleOperatorRef::of(&world, id).is_err());
}

#[test]
fn player_mouse_uses_world_without_vm() {
    let mut world = World::new();
    world.add_player_standing(7, "alice", Vec3::ZERO);
    world.set_local_player_id(Some(7));
    world.set_mouse_position(7, 400.0, 300.0, 800.0, 600.0);
    world.dispatch_input(
        crate::input::InputEvent {
            input_type: 0,
            state: 0,
            key_code: 0,
            position: Vec3::new(400.0, 300.0, 0.0),
            delta: Vec3::ZERO,
        },
        false,
    );
    let scene = WorldRead::new(&world);
    let mouse = scene.mouse(crate::world_api::PlayerId(7));
    assert_eq!((mouse.x(), mouse.view_size_x()), (400.0, 800.0));
    assert!((mouse.unit_ray().direction.length() - 1.0).abs() < 1e-4);
    let (records, _) = scene.input_records_since(0);
    assert!(
        records
            .iter()
            .any(|record| crate::world_api::MouseRef::moved(record).is_some())
    );
    assert!(
        records
            .iter()
            .any(|record| crate::world_api::MouseRef::button1_down(record).is_some())
    );
    let mut scene = WorldEdit::new(&mut world);
    scene
        .mouse_mut(crate::world_api::PlayerId(7))
        .set_icon("example://5".into())
        .unwrap();
    assert_eq!(world.mouse(7).icon, "example://5");
}

fn one_client_link() -> crate::session::NetworkRuntimeStats {
    crate::session::NetworkRuntimeStats {
        port: 0,
        connections: vec![crate::session::NetworkConnectionStats {
            peer: "game-server".into(),
            player_id: Some(7),
            bytes_sent: 9,
            bytes_received: 12,
            ping_ms: 150.0,
            packet_loss_percent: 0.0,
            jitter_ms: 2.0,
            retransmission_percent: 0.0,
        }],
        mode: crate::session::NetworkMode::Client,
        transport: "direct-udp".into(),
        server_time: 3.25,
        connected: true,
    }
}

#[test]
fn network_services_use_world_without_vm() {
    let mut world = World::new();
    assert!(world.set_network_stats(one_client_link()));
    assert!(!world.set_network_stats(one_client_link()));
    let scene = WorldRead::new(&world);
    let service = scene.network().unwrap();
    assert_eq!(service.mode_property(), "Client");
    assert_eq!(service.sent_bytes_property(), 9.0);
    assert_eq!(service.ping_property(), 150.0);
    assert_eq!(
        service.get_connection_quality(None).unwrap().as_deref(),
        Some("Fair")
    );
    assert_eq!(
        service
            .get_connection_quality(Some(crate::world_api::PlayerId(8)))
            .unwrap(),
        None
    );
    let connections = service.get_connections().unwrap();
    assert_eq!(connections[0].player, Some(crate::world_api::PlayerId(7)));
    assert_eq!(service.get_stats().unwrap().received_bytes, 12);
    assert_eq!(scene.network_events_since(0).0, vec![true]);
}

#[test]
fn network_services_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    let mut serving = one_client_link();
    serving.mode = crate::session::NetworkMode::DedicatedServer;
    serving.port = 53640;
    host.set_network_stats(serving);
    run_internal_checked(
        &host,
        "local net = game:GetService('Network') \
         assert(net.Mode == 'DedicatedServer' and net.Transport == 'direct-udp') \
         assert(net.Port == 53640 and net:GetClientCount() == 1) \
         assert(net:GetConnectionQuality() == 'Fair' and net:GetConnectionQuality(7) == 'Fair') \
         assert(net:GetConnections()[1].PlayerId == 7) \
         _G.heard = nil \
         net.ConnectionChanged:Connect(function(up) _G.heard = up end)",
        "surface",
    );
    let mut down = one_client_link();
    down.connected = false;
    down.connections.clear();
    host.set_network_stats(down);
    run_checked(
        &host,
        "assert(_G.heard == false, tostring(_G.heard))",
        "heard",
    );
    assert!(!world.borrow().network_stats().connected);

    let client_world = WorldRef::new(World::new_with_context(
        crate::datamodel::RuntimeContext::Client,
    ));
    let client = ScriptHost::new_client(client_world.clone(), "Surface").unwrap();
    client.set_network_stats(one_client_link());
    run_internal_checked(
        &client,
        "local client = game:GetService('Network') \
         assert(client.IsClient and not client.IsServer) \
         assert(client.Connected and client.Ping == 150 and client.SentBytes == 9) \
         assert(#client:GetConnections() == 1 and client:GetStats().Connected)",
        "client",
    );
    let world = client_world.borrow();
    let scene = WorldRead::new(&world);
    assert_eq!(scene.network().unwrap().ping_property(), 150.0);
}

#[test]
fn stats_use_world_without_vm() {
    let mut world = World::new();
    world.refresh_stats(crate::world::stats::StatsInputs {
        delta_seconds: 1.0 / 60.0,
        ..Default::default()
    });
    let instances = world
        .instances()
        .iter()
        .find(|node| node.class == ClassId::StatsItem && node.name == "Instances")
        .map(|node| node.id);
    let scene = WorldRead::new(&world);
    if let Some(id) = instances {
        let item = crate::world_api::StatsItemRef::of(&world, id).unwrap();
        assert!(item.get_value().unwrap() > 0.0);
    }
    assert!(scene.stats().get_total_memory_usage_mb().unwrap() >= 0.0);
    assert_eq!(scene.stats().get_memory_usage_mb().unwrap(), 0.0);
    let mut edit = WorldEdit::new(&mut world);
    let mut stats = edit.stats_mut();
    stats
        .report("Loot".into(), Some(serde_json::json!({ "gold": 3 })), None)
        .unwrap();
    stats.report("Loot".into(), None, None).unwrap();
    assert!(stats.report(" ".into(), None, None).is_err());
    let reports = world.drain_stats_reports();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].data["gold"], serde_json::json!(3));
}

#[test]
fn stats_match_api_registry() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local item = Instance.new('StatsItem') item.Name = 'Mine' item.Parent = game:GetService('Stats') \
         item.Value = 4 assert(item.StringValue == '4' and item:GetValue() == 4) \
         item.StringValue = 'four' assert(item:GetValueString() == 'four') \
         local stats = game:GetService('Stats') \
         assert(stats:GetMemoryUsageMb() > 0) \
         assert(not pcall(function() stats:Report('Bad', 5) end)) \
         stats:Report('Good', { n = 1 })",
        "surface",
    );
    let mut world = world.borrow_mut();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Mine")
        .unwrap()
        .id;
    assert_eq!(
        crate::world_api::StatsItemRef::of(&world, id)
            .unwrap()
            .string_value(),
        "four"
    );
    assert_eq!(world.drain_stats_reports()[0].category, "Good");
}

#[test]
fn timed_destroy_uses_world_without_vm() {
    let mut world = World::new();
    let root = world_root(&world);
    let (first, second) = {
        let mut scene = WorldEdit::new(&mut world);
        let first = scene.spawn(Object::block(), root).unwrap();
        let second = scene.spawn(Object::block(), root).unwrap();
        let first: Handle<crate::world_api::Instance> = scene.read().handle(first.id()).unwrap();
        let second: Handle<crate::world_api::Instance> = scene.read().handle(second.id()).unwrap();
        scene
            .instance_mut(first)
            .unwrap()
            .destroy_after(1.0)
            .unwrap();
        scene
            .instance_mut(second)
            .unwrap()
            .destroy_after(10.0)
            .unwrap();
        assert!(
            scene
                .instance_mut(second)
                .unwrap()
                .destroy_after(-1.0)
                .is_err()
        );
        (first, second)
    };
    world.advance_clock(1.5);
    assert_eq!(world.expire_timed_destroys(), vec![first.id()]);
    assert!(world.node(first.id()).is_none() && world.node(second.id()).is_some());
    assert!(world.has_timed_destroys());

    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local f = Instance.new('Folder') f.Name = 'Gone' f.Parent = world \
         f:Destroy({ After = 0.01 }) assert(f.Parent == world) \
         local block = Instance.new('Object') block.Name = 'Block' block.Parent = world \
         block:Destroy({ After = 0.01 }) assert(block.Parent == world)",
        "surface",
    );
    host.step(1.0 / 60.0);
    assert!(
        world
            .borrow()
            .instances()
            .iter()
            .all(|node| node.name != "Gone" && node.name != "Block")
    );
}

#[test]
fn translation_tables_match_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local t = Instance.new('TranslationTable') t.Name = 'Strings' t.Parent = world",
        "make",
    );
    {
        let mut world = world.borrow_mut();
        let id = world
            .instances()
            .iter()
            .find(|node| node.name == "Strings")
            .unwrap()
            .id;
        let mut table = crate::world_api::TranslationTableMut::unchecked(&mut world, id);
        table
            .set_entry(
                "hi".into(),
                crate::world_api::TranslationRow::Row(
                    [("EN".to_owned(), "Hello".to_owned())]
                        .into_iter()
                        .collect(),
                ),
                None,
            )
            .unwrap();
        table
            .set_entry(
                "hi".into(),
                crate::world_api::TranslationRow::Locale("de".into()),
                Some("Hallo".into()),
            )
            .unwrap();
        assert!(
            table
                .set_entry(
                    String::new(),
                    crate::world_api::TranslationRow::Locale("de".into()),
                    Some("x".into())
                )
                .is_err()
        );
    }
    run_checked(
        &host,
        "local t = world.Strings \
         assert(t:Get('hi', 'de-AT') == 'Hallo' and t:Get('hi', 'en') == 'Hello') \
         assert(#t:Keys() == 1 and #t:Locales() == 2) \
         t:Set('bye', { fr = 'Salut' }) t:Remove('hi') \
         assert(not pcall(function() t:Set('x', 5) end))",
        "astra",
    );
    let world = world.borrow();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Strings")
        .unwrap()
        .id;
    let table = crate::world_api::TranslationTableRef::of(&world, id).unwrap();
    assert_eq!(table.keys().unwrap(), vec!["bye".to_owned()]);
    assert_eq!(
        table.get("bye".into(), "fr".into()).unwrap().as_deref(),
        Some("Salut")
    );
}

#[test]
fn localization_matches_across_runtimes() {
    let world = WorldRef::new(World::new());
    world.borrow_mut().set_locale("de_AT.UTF-8");
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local service = game:GetService('Localization') \
         assert(service.LocaleId == 'de-at' and service.SystemLocaleId == 'de-at') \
         local t = Instance.new('TranslationTable') t.Parent = service \
         t:Set('bye', 'de', 'Tschuess') \
         assert(service.Translator:Text('bye') == 'Tschuess') \
         assert(service:TranslatorFor('fr').Locale == 'fr') \
         assert(service:TranslatorFor(game:GetService('Players'):GetPlayers()[1] or 'en').Locale ~= nil) \
         assert(not pcall(function() service:TranslatorFor(5) end))",
        "surface",
    );
    let world = world.borrow();
    let scene = WorldRead::new(&world);
    let translator = scene.translator();
    assert_eq!(translator.locale(), "de-at");
    assert_eq!(translator.text(&scene, "bye"), "Tschuess");
    assert_eq!(translator.text(&scene, "SHOP"), "SHOP");
    assert_eq!(
        crate::world_api::Translator::new("FR").find(&scene, "bye"),
        None
    );
}

#[test]
fn gui_input_matches_across_runtimes() {
    use crate::world::gui_input::GuiInputKind as K;
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local gui = Instance.new('ScreenGui') gui.Parent = world \
         local button = Instance.new('TextButton') button.Name = 'Go' button.Parent = gui \
         local box = Instance.new('TextBox') box.Name = 'Say' box.Parent = gui \
         _G.heard = {} \
         button.Activated:Connect(function(input, count) table.insert(_G.heard, 'activated:' .. tostring(input) .. tostring(count)) end) \
         button.PointerEntered:Connect(function(x, y) table.insert(_G.heard, 'entered:' .. x .. ',' .. y) end) \
         button.InputBegan:Connect(function(input) table.insert(_G.heard, 'began:' .. input.UserInputState.Name) end) \
         button.DragBegin:Connect(function(at) table.insert(_G.heard, 'drag:' .. at.X.Offset) end) \
         box.FocusLost:Connect(function(enter) table.insert(_G.heard, 'lost:' .. tostring(enter)) end) \
         box.Pressed:Connect(function(x, y) table.insert(_G.heard, 'pressed:' .. x .. ',' .. y) end) \
         assert(not pcall(function() return Instance.new('Frame').Activated end)) \
         assert(Instance.new('Frame').Focused and button.Focused, 'every element hears its focus')",
        "surface",
    );
    let (button, text_box) = {
        let world = world.borrow();
        let find = |name: &str| {
            world
                .instances()
                .iter()
                .find(|node| node.name == name)
                .unwrap()
                .id
        };
        (find("Go"), find("Say"))
    };
    host.record_gui_input(button, K::PointerEntered { x: 3, y: 4 });
    host.record_gui_input(button, K::Activated);
    host.fire_gui_drag_begin(button);
    host.fire_gui_input_signal(
        button,
        "InputBegan",
        crate::input::InputEvent {
            input_type: 0,
            state: 0,
            key_code: 0,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        },
    );
    host.fire_gui_pointer_signal(text_box, "Pressed", 1, 2);
    host.fire_gui_focus_lost(text_box, true);
    run_checked(
        &host,
        "local h = table.concat(_G.heard, ' ') \
         assert(h == 'entered:3,4 activated:nilnil drag:0 began:Begin pressed:1,2 lost:true', h)",
        "heard",
    );
    let world = world.borrow();
    let scene = WorldRead::new(&world);
    let (events, _) = scene.gui_input_since(0);
    assert_eq!(
        events
            .iter()
            .filter_map(crate::world_api::GuiRef::pointer_entered)
            .collect::<Vec<_>>(),
        vec![(3, 4)]
    );
    assert_eq!(
        events
            .iter()
            .filter_map(crate::world_api::GuiRef::focus_lost)
            .count(),
        1
    );
    assert!(
        events
            .iter()
            .any(|event| crate::world_api::GuiButtonRef::activated(event).is_some())
    );
}

#[test]
fn instance_signals_match_across_runtimes() {
    use crate::instance::object::ComponentKind;
    use crate::world::instance_signals::InstanceSignal;
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local camera = Instance.new('Camera') camera.Name = 'Cam' camera.Parent = world \
         local room = Object.reflectionProbe({ Name = 'Probe', Parent = world }) \
         local volume = room:AddComponent(LightProbeVolume) \
         _G.heard = {} \
         camera.InterpolationFinished:Connect(function() table.insert(_G.heard, 'camera') end) \
         room:GetComponent(ReflectionProbe).BakeCompleted:Connect(function() table.insert(_G.heard, 'probe') end) \
         volume.BakeCompleted:Connect(function() table.insert(_G.heard, 'volume') end) \
         camera:Interpolate(Transform.new(0, 10, 0), Transform.new(0, 0, 0), 0.5)",
        "surface",
    );
    let (camera, probe) = {
        let world = world.borrow();
        let find = |name: &str| {
            world
                .instances()
                .iter()
                .find(|node| node.name == name)
                .unwrap()
                .id
        };
        (find("Cam"), find("Probe"))
    };
    host.step(0.3);
    host.step(0.3);
    host.note_bake_completed((probe, ComponentKind::ReflectionProbe));
    run_checked(
        &host,
        "assert(table.concat(_G.heard, ' ') == 'camera probe', table.concat(_G.heard, ' '))",
        "heard",
    );
    let world = world.borrow();
    let scene = WorldRead::new(&world);
    let (signals, _) = scene.instance_signals_since(0);
    let signals: Vec<_> = signals.into_iter().map(|(h, s)| (h.id(), s)).collect();
    assert!(signals.contains(&(camera, InstanceSignal::InterpolationFinished)));
    assert!(signals.contains(&(
        probe,
        InstanceSignal::BakeCompleted(ComponentKind::ReflectionProbe)
    )));

    let mut world = World::new();
    let root = world_root(&world);
    let id = {
        let mut scene = WorldEdit::new(&mut world);
        let camera = scene.create::<crate::world_api::Camera, _>(root).unwrap();
        scene
            .camera_mut(camera)
            .unwrap()
            .interpolate(
                crate::world_api::Transform::from_position(Vec3::new(0.0, 5.0, 0.0)),
                crate::world_api::Transform::IDENTITY,
                0.1,
            )
            .unwrap();
        camera.id()
    };
    world.step_camera_interpolation(0.2);
    assert_eq!(
        world
            .instance_signals()
            .since(0)
            .copied()
            .collect::<Vec<_>>(),
        vec![(id, InstanceSignal::InterpolationFinished)]
    );
}

#[test]
fn chat_bubbles_match_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local part = Object.block() part.Name = 'Sign' part.Parent = world \
         local chat = game:GetService('Chat') \
         _G.heard = {} \
         chat.Chatted:Connect(function(from, message, color) table.insert(_G.heard, from.Name .. ':' .. message .. ':' .. color.Name) end) \
         chat:Chat(part, 'hi', Enum.BubbleColor.Red) \
         assert(not pcall(function() chat:Chat(Instance.new('Folder'), 'x') end)) \
         assert(not pcall(function() chat:Chat(part, '') end))",
        "surface",
    );
    let sign = {
        let world = world.borrow();
        let scene = WorldRead::new(&world);
        let id = world
            .instances()
            .iter()
            .find(|node| node.name == "Sign")
            .unwrap()
            .id;
        scene.handle::<crate::world_api::Instance>(id).unwrap()
    };
    WorldEdit::new(&mut world.borrow_mut())
        .say_bubble(sign, "from rust", crate::world_api::BubbleColor::Blue)
        .unwrap();
    host.fire_chat_message(sign.id(), "relayed", 1);
    run_checked(
        &host,
        "local h = table.concat(_G.heard, ' ') assert(h == 'Sign:hi:Red Sign:from rust:Blue Sign:relayed:Green', h)",
        "heard",
    );
    let world = world.borrow();
    let (bubbles, _) = WorldRead::new(&world).bubbles_since(0);
    let said: Vec<&str> = bubbles
        .iter()
        .map(|bubble| bubble.message.as_str())
        .collect();
    assert_eq!(said, vec!["hi", "from rust", "relayed"]);
}

#[test]
fn place_moves_match_across_runtimes() {
    let world = WorldRef::new(World::new());
    world.borrow_mut().places_mut().set_game(
        vec![
            crate::session::PlaceDescriptor {
                key: "lobby".into(),
                ..crate::session::PlaceDescriptor::lone("Lobby", 1)
            },
            crate::session::PlaceDescriptor {
                key: "arena".into(),
                tags: vec!["fight".into()],
                ..crate::session::PlaceDescriptor::lone("Arena", 2)
            },
        ],
        "lobby",
    );
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local places = game:GetService('Scenes') \
         assert(places.Current.Key == 'lobby' and #places.All == 2) \
         assert(places:Find('arena').Key == 'arena' and places:Find('nope') == nil) \
         assert(#places:Tagged('fight') == 1) \
         assert(places.Session.Private == false) \
         _G.left = {} \
         places.Leaving:Connect(function(to) table.insert(_G.left, to.Key) end) \
         assert(places:Go('arena', { team = 'red' }, { spawn = 'Red' }) == true) \
         assert(places:Go('lobby') == false) \
         assert(not pcall(function() places:Go(5) end))",
        "surface",
    );
    let service = world
        .borrow()
        .data_model
        .get_service(ClassId::Scenes)
        .unwrap();
    {
        let mut world = world.borrow_mut();
        let mut places = crate::world_api::ScenesMut::unchecked(&mut world, service);
        assert!(
            places
                .go(crate::world_api::PlaceTarget("arena".into()), None, None)
                .unwrap()
        );
    }
    run_checked(
        &host,
        "assert(table.concat(_G.left, ' ') == 'arena', table.concat(_G.left, ' '))",
        "astra heard its own",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        "assert(table.concat(_G.left, ' ') == 'arena arena', table.concat(_G.left, ' '))",
        "and Rust's",
    );
    let world = world.borrow();
    let (departures, _) = WorldRead::new(&world).place_departures_since(0);
    assert_eq!(departures.len(), 2);
    assert_eq!(
        departures[0].data_json.as_deref(),
        Some("{\"team\":\"red\"}")
    );
}

#[test]
fn player_notices_match_across_runtimes() {
    use crate::world::player_notices::PlayerNoticeKind as K;
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .add_player_standing(7, "alice", Vec3::ZERO);
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = game:GetService('Players'):GetPlayers()[1] \
         assert(p:GetJoinPayload() == nil) \
         assert(not pcall(function() return p:IsInGroup(1) end)) \
         assert(not pcall(function() return p:IsFriendsWith(2) end)) \
         assert(type(p:GetJoinData()) == 'table') \
         _G.heard = {} \
         p.OnTeleport:Connect(function(state, place, spawn) table.insert(_G.heard, state.Name .. ':' .. place .. ':' .. spawn) end)",
        "surface",
    );
    world.borrow_mut().note_player(
        7,
        K::Teleport {
            state: crate::world_api::TeleportState::Started,
            place_id: 9,
            spawn: "Red".into(),
        },
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        "assert(table.concat(_G.heard, ' ') == 'Started:9:Red', table.concat(_G.heard, ' '))",
        "heard",
    );
    let world = world.borrow();
    let player = crate::world_api::PlayerRef::of(&world, 7).unwrap();
    assert!(player.get_join_payload().unwrap().is_none());
    assert!(player.is_in_group(1).is_err());
    let (notices, _) = WorldRead::new(&world).player_notices_since(0);
    assert!(
        notices
            .iter()
            .any(|notice| matches!(notice.kind, K::Teleport { place_id: 9, .. }))
    );
}

#[test]
fn remote_events_match_across_runtimes() {
    use asterune_game_protocol::RemoteValue;
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local r = Instance.new('RemoteEvent') r.Name = 'Hit' r.Parent = world \
         r:SetArgumentTypes({ 'number' }) assert(r:GetArgumentTypes()[1] == 'number', 'types') \
         r.Channel = 2 r.Priority = 500 r.DeliveryMode = 'Unreliable' \
         assert(r.Channel == 2, 'channel') assert(r.Priority == 127, 'priority ' .. tostring(r.Priority)) \
         assert(r.DeliveryMode == 'Unreliable', 'mode') \
         local f = Instance.new('RemoteFunction') \
         assert(not pcall(function() f.DeliveryMode = 'Unreliable' end), 'reliable') \
         assert(not pcall(function() f:FireServer(1) end), 'function fires') \
         _G.heard = {} \
         r.OnServerEvent:Connect(function(player, n) table.insert(_G.heard, n) end) \
         r.Rejected:Connect(function(player, why) table.insert(_G.heard, 'rejected') end) \
         r:FireAllClients(5) \
         assert(not pcall(function() r:FireAllClients('x') end))",
        "surface",
    );
    let remote = {
        let world = world.borrow();
        let id = world
            .instances()
            .iter()
            .find(|node| node.name == "Hit")
            .unwrap()
            .id;
        WorldRead::new(&world)
            .handle::<crate::world_api::RemoteEvent>(id)
            .unwrap()
    };
    {
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        assert!(
            scene
                .fire_server(remote, vec![RemoteValue::text("no")])
                .is_err()
        );
        scene
            .fire_server(remote, vec![RemoteValue::Number(1.0)])
            .unwrap();
        let sent = world.drain_remote_messages();
        assert_eq!(
            sent.len(),
            2,
            "Astra's FireAllClients and Rust's FireServer"
        );
    }
    host.fire_remote_event(remote.id(), 7, &[RemoteValue::Number(3.0)])
        .unwrap();
    host.fire_remote_event(remote.id(), 7, &[RemoteValue::text("bad")])
        .unwrap();
    run_checked(
        &host,
        "assert(table.concat(_G.heard, ' ') == '3 rejected', table.concat(_G.heard, ' '))",
        "heard",
    );
    let world = world.borrow();
    let (rejected, _) = WorldRead::new(&world).remote_rejections_since(0);
    assert_eq!(rejected.len(), 1);
    assert_eq!(world.remote_events().since(0).count(), 1);
}

#[test]
fn animators_match_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local model = Instance.new('Object') model.Name = 'Rig' model.Parent = world \
         local animator = model:AddComponent(Animator) \
         local animation = Instance.new('Animation') animation.Name = 'Wave' animation.Parent = model \
         _G.played = nil \
         animator.AnimationPlayed:Connect(function(track) _G.played = track.Name end) \
         local track = animator:LoadAnimation(animation) \
         track:Play() \
         assert(#animator:GetPlayingAnimationTracks() == 1) \
         assert(#animator:GetPlayingGraphs() == 0) \
         assert(not pcall(function() animator:LoadAnimation(model) end))",
        "surface",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        "assert(_G.played == 'Wave', tostring(_G.played))",
        "heard",
    );
    let mut world = world.borrow_mut();
    let find = |world: &World, name: &str| {
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .unwrap()
            .id
    };
    let (controller, animation) = (find(&world, "Rig"), find(&world, "Wave"));
    let scene_id = world.scene_id();
    let mut animator = crate::world_api::AnimatorMut::unchecked(&mut world, controller);
    let track = animator
        .load_animation(crate::world_api::Handle::new(scene_id, animation))
        .unwrap();
    assert_eq!(animator.get_playing_animation_tracks().unwrap().len(), 1);
    assert!(world.animations().track(track).is_some());
}

#[test]
fn animation_clips_match_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local seq = Instance.new('KeyframeSequence') seq.Name = 'Seq' seq.Parent = world \
         local service = game:GetService('Animations') \
         assert(service:Register(seq, 'wave') == 'clip://wave') \
         assert(service:Clip('clip://wave') == seq and #service:Clips() >= 1) \
         assert(not pcall(function() service:Register(seq, 'two words') end)) \
         local a = Instance.new('Animation') a.Name = 'Anim' a.Parent = world \
         a.Clip = seq assert(a.Clip == seq) a.AnimationId = 'clip://wave' \
         assert(not pcall(function() a.Clip = Instance.new('Folder') end))",
        "surface",
    );
    let world = world.borrow();
    let service = world.data_model.get_service(ClassId::Animations).unwrap();
    let service = crate::world_api::AnimationsRef::of(&world, service).unwrap();
    assert!(service.clip("clip://wave".into()).unwrap().is_some());
    let anim = world
        .instances()
        .iter()
        .find(|node| node.name == "Anim")
        .unwrap()
        .id;
    let anim = crate::world_api::AnimationAssetRef::of(&world, anim).unwrap();
    assert_eq!(anim.animation_id(), "clip://wave");
    assert!(anim.clip().is_some());
}

#[test]
fn controller_simulation_values_match_across_runtimes() {
    use asterune_game_protocol::RemoteValue;
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local model = Instance.new('Object') model.Parent = world \
         model.Name = 'Ctl' local c = model:AddComponent(Movement) \
         c:SetInput('boost', 2) c:SetState('mode', 'run') \
         assert(c:GetInput('boost') == 2 and c:GetState('mode') == 'run') \
         c:SetInput('boost', nil) assert(c:GetInput('boost') == nil) \
         _G.heard = nil \
         c.Corrected:Connect(function(reason, offset) _G.heard = reason .. ':' .. offset.Y end)",
        "surface",
    );
    let controller = world
        .borrow()
        .instances()
        .iter()
        .find(|node| node.name == "Ctl")
        .unwrap()
        .id;
    {
        let mut world = world.borrow_mut();
        let mut c = crate::world_api::ControllerMut::unchecked(&mut world, controller);
        c.set_input("jump".into(), Some(RemoteValue::Bool(true)))
            .unwrap();
    }
    {
        let world = world.borrow();
        let c = crate::world_api::ControllerRef::of(&world, controller).unwrap();
        let mode = c.get_state("mode".into()).unwrap().unwrap();
        assert_eq!(mode.as_str(), Some("run"));
        assert_eq!(
            c.get_input("jump".into()).unwrap(),
            Some(RemoteValue::Bool(true))
        );
    }
    world.borrow_mut().note_controller_corrected(
        controller,
        "Prediction",
        Vec3::new(0.0, 2.0, 0.0),
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        "assert(_G.heard == 'Prediction:2', tostring(_G.heard))",
        "heard",
    );
    assert_eq!(world.borrow().controller_events().since(0).count(), 1);
}

#[test]
fn materials_service_reads_world_library() {
    use crate::materials::{MapKind, MaterialDefinition, MaterialLibrary, MaterialManifest};
    let pack = |id: &str, materials: &[&str]| MaterialManifest {
        id: id.into(),
        name: id.into(),
        description: String::new(),
        attribution: Default::default(),
        layer_size: 4,
        mip_levels: 1,
        format: Default::default(),
        materials: materials
            .iter()
            .map(|name| {
                let mut entry = MaterialDefinition::new(*name);
                if *name != "Glass" {
                    entry.maps = vec![MapKind::Color];
                }
                entry
            })
            .collect(),
    };
    let world = WorldRef::new(World::new());
    world
        .borrow_mut()
        .set_material_library(MaterialLibrary::new(
            Some(pack("materials", &["Brick", "Metal", "Glass"])),
            vec![pack("asset://Materials/Moss", &["Moss"])],
        ));
    {
        let world = world.borrow();
        let scene = WorldRead::new(&world);
        let service = scene.materials().expect("the place has a Materials");
        assert_eq!(service.count(), 4);
        let credits = service.credits().unwrap();
        let ids: Vec<_> = credits.iter().map(|pack| pack.id.as_str()).collect();
        assert_eq!(ids, ["materials", "asset://Materials/Moss"]);
        let named = |name| crate::world_api::Material::named(name).unwrap();
        assert!(service.has_pictures(named("Brick"), None).unwrap());
        assert!(!service.has_pictures(named("Glass"), None).unwrap());
        assert!(!service.has_pictures(named("Wood"), None).unwrap());
        assert!(
            service
                .has_pictures(named("Wood"), Some("asset://Materials/Moss".into()))
                .unwrap()
        );
    }
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local m = game:GetService('Materials') \
         assert(m.Count == 4 and #m:GetCredits() == 2 and m:GetCredits()[1].Id == 'materials') \
         assert(m:HasPictures('Brick') and not m:HasPictures(Enum.Material.Glass)) \
         assert(m:HasPictures('Wood', 'asset://Materials/Moss') and not m:HasPictures('Wood')) \
         assert(not pcall(function() m:HasPictures('NotAMaterial') end))",
        "surface",
    );
}

#[test]
fn asset_service_matches_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local a = game:GetService('Assets') \
         assert(a:GetStatus('asset://images/none.png') == Enum.AssetStatus.None) \
         assert(a:GetPendingShaderCount() == 0) \
         local image = a:CreateEditableImage({ Size = Vector2.new(8, 4) }) \
         assert(image.Size == Vector2.new(8, 4)) \
         assert(a:CreateEditableImage().Size == Vector2.new(256, 256)) \
         assert(not pcall(function() a:CreateEditableImage({ Size = Vector2.new(0, 4) }) end))",
        "assets",
    );
    let mut world = world.borrow_mut();
    assert_eq!(
        WorldRead::new(&world)
            .assets()
            .pending_shader_count()
            .unwrap(),
        0
    );
    let mut scene = WorldEdit::new(&mut world);
    let mut assets = scene.assets_mut();
    assert_eq!(
        assets.get_status("asset://images/none.png".into()).unwrap(),
        crate::world_api::AssetStatus::None
    );
    let image = assets
        .create_editable_image(Some(crate::world_api::EditableImageOptions {
            size: Some(glam::Vec2::new(8.0, 4.0)),
        }))
        .unwrap();
    assert_eq!((image.image().width, image.image().height), (8, 4));
    let content = image.content_id();
    assert!(crate::images::by_content(&content).is_some());
    drop(image);
    assert!(
        crate::images::by_content(&content).is_none(),
        "a dropped picture is let go"
    );
    assert!(
        assets
            .create_editable_image(Some(crate::world_api::EditableImageOptions {
                size: Some(glam::Vec2::new(4096.0, 4.0)),
            }))
            .is_err()
    );
}

#[test]
fn geometry_mesh_matches_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = Object.block() p.Name = 'Edited' p.Parent = world \
         local shape = p:GetComponent(Geometry) \
         assert(not pcall(function() shape:GetMesh() end), 'no mesh of its own yet') \
         shape:MakeEditable() shape:MakeEditable() \
         local mesh = shape:GetMesh() \
         assert(mesh.FaceCount == shape.FaceCount and shape.FaceCount > 0) \
         shape:SetMesh(Mesh.box(Vector3.new(2, 6, 2))) \
         assert(shape.Size == Vector3.new(2, 6, 2), tostring(shape.Size)) \
         assert(not pcall(function() shape:SetMesh(Mesh.new()) end), 'an empty mesh is refused') \
         local plain = Object.block():GetComponent(Geometry) \
         plain:SetMesh(Mesh.box(Vector3.new(3, 1, 1))) \
         assert(plain.FaceCount == 6 and plain.Size == Vector3.new(3, 1, 1), 'a primitive given a mesh is that mesh')",
        "mesh",
    );
    let mut world = world.borrow_mut();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Edited")
        .map(|node| node.id)
        .unwrap();
    let edited = Handle::<Object>::new(world.scene_id(), id);
    let faces = WorldRead::new(&world)
        .component::<Geometry>(edited)
        .unwrap()
        .mesh()
        .unwrap()
        .face_count();
    assert_eq!(faces, 6);
    let mut scene = WorldEdit::new(&mut world);
    let mut shape = scene.component_mut::<Geometry>(edited).unwrap();
    shape
        .set_mesh(asterune_geometry::part_mesh(
            crate::instance::geometry::GeometryShape::Wedge,
            Vec3::splat(4.0),
        ))
        .unwrap();
    assert_eq!(shape.edit_mesh(|mesh| mesh.face_count()).unwrap(), 5);
    let root = scene.world_root();
    let made = scene.spawn(Object::block(), root).unwrap();
    scene
        .component_mut::<Geometry>(made)
        .unwrap()
        .make_editable()
        .unwrap();
    assert!(scene.component::<Geometry>(made).unwrap().mesh().is_some());
}

#[test]
fn sound_samples_match_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local s = Instance.new('Sound') s.Name = 'Beep' s.Parent = world \
         s:SetPcm({ 0, 0.5, 2, -1 }, 8000, 1) \
         assert(not pcall(function() s:SetPcm({ 0 }, 10) end), 'rate too low') \
         assert(not pcall(function() s:SetPcm({ 0 }, 8000, 3) end), 'three channels') \
         local stream = s:CreateStream(44100, 2) \
         assert(stream.SampleRate == 44100 and stream.Channels == 2) \
         s:SetPcm({ 0, 0.5, 2, -1 }, 8000)",
        "pcm",
    );
    let mut world = world.borrow_mut();
    let id = world
        .instances()
        .iter()
        .find(|node| node.name == "Beep")
        .map(|node| node.id)
        .unwrap();
    {
        let sound = world
            .instances()
            .component::<crate::instance::SoundComponent>(id)
            .unwrap();
        let pcm = sound.pcm.as_ref().expect("Astra set samples");
        assert_eq!(&pcm.samples[..], &[0.0, 0.5, 1.0, -1.0], "clamped");
        assert!(sound.stream.is_none());
    }
    let handle = Handle::<crate::world_api::Sound>::new(world.scene_id(), id);
    let mut scene = WorldEdit::new(&mut world);
    let stream = scene
        .sound_mut(handle)
        .unwrap()
        .create_stream(None, None)
        .unwrap();
    assert_eq!((stream.sample_rate, stream.channels), (48_000, 1));
    assert!(
        scene
            .sound_mut(handle)
            .unwrap()
            .create_stream(Some(1.0), None)
            .is_err()
    );
    scene
        .sound_mut(handle)
        .unwrap()
        .set_pcm(None, None, None)
        .unwrap();
    let sound = world
        .instances()
        .component::<crate::instance::SoundComponent>(id)
        .unwrap();
    assert!(sound.pcm.is_none() && sound.stream.is_none());
}

#[test]
fn store_open_matches_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local storage = game:GetService('Storage') \
         local store = storage:Open('Scores', 'season1') \
         assert(store ~= nil) \
         assert(not pcall(function() storage:Open('') end), 'an empty name') \
         assert(not pcall(function() storage:Open(string.rep('x', 51)) end), 'too long')",
        "storage",
    );
    let mut world = world.borrow_mut();
    let store = WorldRead::new(&world)
        .storage()
        .unwrap()
        .open("Scores".into(), Some("season1".into()))
        .unwrap();
    assert_eq!(store.scope, "season1");
    assert!(
        WorldRead::new(&world)
            .storage()
            .unwrap()
            .open(String::new(), None)
            .is_err()
    );
    let call = store.set(
        &mut WorldEdit::new(&mut world),
        "alice",
        serde_json::json!(12),
    );
    let requests = world.drain_data_store_requests();
    let request = requests
        .iter()
        .find(|request| request.call_id == call)
        .unwrap();
    assert_eq!(
        (
            request.store_name.as_str(),
            request.scope.as_str(),
            request.key.as_str()
        ),
        ("Scores", "season1", "alice")
    );
    let client = World::new_with_context(crate::datamodel::RuntimeContext::Client);
    assert!(
        WorldRead::new(&client)
            .storage()
            .unwrap()
            .open("Scores".into(), None)
            .is_err(),
        "a client refuses"
    );
}

#[cfg(feature = "navigation")]
#[cfg(feature = "navigation")]
#[test]
fn path_creation_matches_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local pathfinding = game:GetService('Navigation') \
         local path = pathfinding:CreatePath({ AgentRadius = 2, Costs = { Water = 4 } }) \
         assert(path.Status == Enum.PathStatus.NoPath or path.Status ~= nil) \
         assert(not pcall(function() pathfinding:CreatePath({ AgentRadius = -1 }) end)) \
         assert(not pcall(function() pathfinding:CreatePath({ Costs = { Lava = -2 } }) end)) \
         assert(not pcall(function() (world.Environment or Instance.new('Environment', world)):CreatePath() end), 'Lighting has no paths') \
         assert(not pcall(function() (world.Environment or Instance.new('Environment', world)):GetStatus('x') end)) \
         assert(not pcall(function() (world.Environment or Instance.new('Environment', world)):CreateEditableImage() end))",
        "paths",
    );
    let mut world = world.borrow_mut();
    let mut scene = WorldEdit::new(&mut world);
    let agent = crate::world::navigation::NavAgent {
        radius: 0.0,
        spacing: Some(0.1),
        ..Default::default()
    };
    let path = scene.pathfinding_mut().create_path(Some(agent)).unwrap();
    let made = scene.path(path).expect("the path is the World's");
    assert_eq!(made.agent.radius, 0.05, "clamped");
    assert_eq!(made.agent.spacing, Some(0.5));
    let bad = crate::world::navigation::NavAgent {
        height: f32::NAN,
        ..Default::default()
    };
    assert!(scene.pathfinding_mut().create_path(Some(bad)).is_err());
}

#[test]
fn tween_creation_matches_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    run_checked(
        &host,
        "local p = Object.block() p.Name = 'Mover' p:GetComponent(Renderable).Transparency = 0 p.Parent = world \
         local t = game:GetService('Tweens'):Create(p:GetComponent(Renderable), TweenInfo.new(1, Enum.EasingStyle.Linear), { Transparency = 1 }) \
         assert(t.PlaybackState.Name == 'Begin') \
         t:Play() \
         assert(t.PlaybackState.Name == 'Playing')",
        "tween",
    );
    world.borrow_mut().step_tweens(0.5);
    let mut world = world.borrow_mut();
    let mover = world
        .instances()
        .iter()
        .find(|node| node.name == "Mover")
        .map(|node| node.id)
        .unwrap();
    let transparency = world
        .object(mover)
        .unwrap()
        .renderable
        .as_ref()
        .unwrap()
        .transparency;
    assert!((transparency - 0.5).abs() < 0.01, "{transparency}");
    let handle = Handle::<crate::world_api::Instance>::new(world.scene_id(), mover);
    let mut scene = WorldEdit::new(&mut world);
    let info = crate::world::tweens::TweenInfo {
        time: 1.0,
        style: "Linear",
        ..Default::default()
    };
    let tween = scene
        .tweens_mut()
        .unwrap()
        .create(
            handle,
            info,
            vec![(
                "Renderable.Transparency".into(),
                crate::world::tweens::TweenValue::Number(0.0),
            )],
        )
        .unwrap();
    assert!(
        scene
            .tweens_mut()
            .unwrap()
            .create(
                handle,
                info,
                vec![(
                    "Renderable.Transparency".into(),
                    crate::world::tweens::TweenValue::Vec3(Vec3::ONE)
                )],
            )
            .is_err(),
        "a goal of the wrong kind"
    );
    world.step_tweens(0.5);
    let before = world
        .object(mover)
        .unwrap()
        .renderable
        .as_ref()
        .unwrap()
        .transparency;
    assert!(
        (before - 1.0).abs() < 0.01,
        "not playing yet, Astra's played on: {before}"
    );
    let mut scene = WorldEdit::new(&mut world);
    scene.play_tween(tween).unwrap();
    scene.release_tween(tween);
    world.step_tweens(0.25);
    let after = world
        .object(mover)
        .unwrap()
        .renderable
        .as_ref()
        .unwrap()
        .transparency;
    assert!(
        (after - 0.75).abs() < 0.01,
        "played from where it was: {after}"
    );
}

#[test]
fn http_requests_share_queue_across_runtimes() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Surface").unwrap();
    {
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let request = crate::world_api::HttpRequest {
            url: "https://example.com/a".into(),
            ..Default::default()
        };
        assert!(
            scene.http().unwrap().request(request.clone()).is_err(),
            "HttpEnabled is off"
        );
        scene.http().unwrap().set_http_enabled(true).unwrap();
        let waits = scene.http().unwrap().request(request).unwrap();
        assert_eq!(
            waits.until.map(|wait| wait.kind),
            Some(crate::world_api::WaitKind::Http)
        );
        assert!(
            scene
                .http()
                .unwrap()
                .request(crate::world_api::HttpRequest {
                    url: "ftp://example.com".into(),
                    ..Default::default()
                })
                .is_err()
        );
    }
    run_checked(
        &host,
        "task.spawn(function() \
             local res = game:GetService('Http'):Request({ Url = 'https://example.com/b', Method = 'post', Body = '{}' }) \
             _G.body = res.Body \
         end)",
        "http",
    );
    let requests: Vec<_> = world
        .borrow_mut()
        .drain_http_ops()
        .into_iter()
        .filter_map(|op| match op {
            crate::session::HttpOp::Request(request) => Some(request),
            _ => None,
        })
        .collect();
    assert_eq!(requests.len(), 2, "both languages' requests, one queue");
    let astra = requests
        .iter()
        .find(|request| request.url.ends_with("/b"))
        .unwrap();
    assert_eq!(astra.method, "POST");
    assert!(astra.headers.iter().any(|(name, _)| name == "Content-Type"));
    for request in &requests {
        world.borrow_mut().complete_http_request(
            request.call_id,
            Ok(crate::session::HttpResponse {
                status_code: 200,
                status_message: "OK".into(),
                headers: Vec::new(),
                body: request.url.clone(),
            }),
        );
    }
    host.resume_http_requests();
    run_checked(
        &host,
        "assert(_G.body == 'https://example.com/b', tostring(_G.body))",
        "heard",
    );
    let world = world.borrow();
    let (answers, _) = WorldRead::new(&world).http_results_since(0);
    assert_eq!(answers.len(), 2);
}

#[test]
fn point_object_movers_move_attached_body() {
    let world = WorldRef::new(World::new());
    world.borrow_mut().add_floor();
    let host = ScriptHost::new(world.clone(), "Movers").unwrap();
    run_checked(
        &host,
        "local function point(on) local a = Instance.new('Object') a.Parent = on return a end \
         local sledge = Object.block({ Name = 'Sledge', Size = Vector3.new(3, 1, 2), Position = Vector3.new(0, 0.5, 0) }) \
         sledge.Parent = world \
         local push = Instance.new('LinearVelocity') push.Attachment0 = point(sledge) \
         push.VectorVelocity = Vector3.new(0, 0, 6) push.MaxForce = 1e5 \
         push.RelativeTo = Enum.ActuatorRelativeTo.World push.Parent = sledge \
         local top = Object.cylinder({ Name = 'Top', Size = Vector3.new(1, 4, 4), Position = Vector3.new(20, 2, 0) }) \
         top.Parent = world \
         local spin = Instance.new('AngularVelocity') spin.Attachment0 = point(top) \
         spin.AngularVelocity = Vector3.new(10, 0, 0) spin.MaxTorque = 1e5 \
         spin.RelativeTo = Enum.ActuatorRelativeTo.Attachment0 spin.Parent = top \
         local anchor = Object.block({ Name = 'Anchor', Physics = 'Static', Position = Vector3.new(40, 8, 0) }) \
         anchor.Parent = world \
         local magnet = Object.ball({ Name = 'Magnet', Size = Vector3.new(2, 2, 2), Position = Vector3.new(46, 1, 0) }) \
         magnet.Parent = world \
         local pull = Instance.new('LineForce') pull.Attachment0 = point(magnet) pull.Attachment1 = point(anchor) \
         pull.Magnitude = 50 pull.MaxForce = 1e5 pull.ApplyAtCenterOfMass = true pull.Parent = magnet",
        "movers",
    );
    let find = |name: &str| {
        let world = world.borrow();
        world
            .instances()
            .iter()
            .find(|node| node.name == name)
            .map(|node| node.id)
            .unwrap()
    };
    let (sledge, top, magnet, anchor) =
        (find("Sledge"), find("Top"), find("Magnet"), find("Anchor"));
    let at = |id| world.borrow().world_pose(id).unwrap().position;
    let (sledge_start, gap_start) = (at(sledge), (at(magnet) - at(anchor)).length());
    for _ in 0..90 {
        world.borrow_mut().step(1.0 / 60.0);
    }
    let pushed = (at(sledge) - sledge_start).z;
    assert!(
        pushed > 3.0,
        "the LinearVelocity pushed the sledge {pushed} m"
    );
    let spin = world
        .borrow()
        .object(top)
        .unwrap()
        .body
        .as_ref()
        .unwrap()
        .angular_velocity
        .length();
    assert!(spin > 3.0, "the AngularVelocity spins the top at {spin}");
    let gap = (at(magnet) - at(anchor)).length();
    assert!(
        gap < gap_start,
        "the LineForce pulled the magnet from {gap_start} to {gap}"
    );
}

#[test]
fn specs_compose_components_and_children_in_one_spawn() {
    use crate::gui::GuiLayoutKind;
    let mut world = World::new();
    let root = world_root(&world);
    let mut scene = WorldEdit::new(&mut world);
    let cart = scene
        .spawn(
            Object::empty()
                .named("Cart")
                .at(Vec3::new(0.0, 2.0, 0.0))
                .with(Geometry::block(Vec3::new(2.0, 0.5, 3.0)))
                .with(Renderable::default())
                .with(Collider::from_geometry())
                .with(RigidBody::dynamic().mass(40.0))
                .child(
                    Object::empty()
                        .named("Bumper")
                        .at(Vec3::new(0.0, 2.0, 1.6))
                        .with(Collider::boxed(Vec3::new(2.0, 0.4, 0.2))),
                )
                .child(Folder::named("Loot").child(Folder::named("Coins"))),
            root,
        )
        .unwrap();
    let hud = scene.spawn(ScreenGui::named("Hud"), root).unwrap();
    let card = scene
        .spawn(
            Frame::named("Card")
                .with(Corner::radius(8))
                .with(Padding::all(12))
                .with(Layout::column().gap(6))
                .child(TextLabel::named("Title")),
            hud,
        )
        .unwrap();
    let before = scene.world().instances().iter().count();
    let refused = scene.spawn(
        Object::empty()
            .named("Half")
            .child(Folder::named("Wrong").with(Corner::radius(4))),
        root,
    );
    assert!(refused.is_err(), "a Corner cannot go on a Folder");
    assert_eq!(
        scene.world().instances().iter().count(),
        before,
        "nothing of it is left"
    );

    let object = world.object(cart.id()).unwrap();
    assert_eq!(object.body.as_ref().unwrap().mass, Some(40.0));
    assert_eq!(
        object.geometry.as_ref().unwrap().size,
        Vec3::new(2.0, 0.5, 3.0)
    );
    assert!(object.collider.as_ref().unwrap().needs_geometry());
    let instances = world.instances();
    let bumper = instances
        .find_first_child(cart.id(), "Bumper", false)
        .unwrap();
    assert!(
        !world
            .object(bumper)
            .unwrap()
            .collider
            .as_ref()
            .unwrap()
            .needs_geometry()
    );
    let loot = instances
        .find_first_child(cart.id(), "Loot", false)
        .unwrap();
    assert!(instances.find_first_child(loot, "Coins", false).is_some());
    let components = instances.gui_components(card.id()).unwrap();
    assert_eq!(
        components
            .get(GuiLayoutKind::Corner)
            .unwrap()
            .corner_radius
            .offset,
        8
    );
    assert_eq!(
        components
            .get(GuiLayoutKind::Padding)
            .unwrap()
            .padding_top
            .offset,
        12
    );
    assert_eq!(components.get(GuiLayoutKind::Layout).unwrap().gap.offset, 6);
    assert!(
        instances
            .find_first_child(card.id(), "Title", false)
            .is_some()
    );
}

#[test]
fn rust_recipe_spawn_matches_insert() {
    use crate::instance::object::Recipe;
    let mut world = World::new();
    let root = world_root(&world);
    let mut scene = WorldEdit::new(&mut world);
    let zone = scene
        .spawn(
            Object::recipe(Recipe::TriggerZone).at(Vec3::new(0.0, 2.0, 0.0)),
            root,
        )
        .unwrap();
    assert_eq!(world.node(zone.id()).unwrap().name, "TriggerZone");
    let zone = world.object(zone.id()).unwrap();
    assert!(zone.collider.as_ref().unwrap().sensor);
    assert!(zone.renderable.is_none());
}

#[test]
fn compound_body_touches_floor_once() {
    use crate::schedule::{Frame, FrameHost, HostSystem, run_frame};
    struct Bare(WorldRef);
    impl FrameHost for Bare {
        fn scripts(&self) -> Option<&dyn crate::schedule::ScriptRuntime> {
            None
        }
        fn world(&self) -> &WorldRef {
            &self.0
        }
        fn run(&mut self, _: HostSystem, _: &mut Frame) {}
    }
    let world = WorldRef::new(World::new());
    let (floor, body, follower) = {
        let mut world = world.borrow_mut();
        let root = world_root(&world);
        let mut scene = WorldEdit::new(&mut world);
        let floor = scene
            .spawn(
                Object::block()
                    .anchored()
                    .size(Vec3::new(40.0, 1.0, 40.0))
                    .at(Vec3::ZERO),
                root,
            )
            .unwrap();
        let body = scene
            .spawn(Object::block().at(Vec3::new(0.0, 1.0, 0.0)), root)
            .unwrap();
        let follower = scene
            .spawn(
                Object::block().anchored().at(Vec3::new(2.0, 1.0, 0.0)),
                body,
            )
            .unwrap();
        (floor.id(), body.id(), follower.id())
    };
    let mut host = Bare(world.clone());
    let mut cursor = 0;
    let mut heard = Vec::new();
    let mut frames = |host: &mut Bare, count: usize, heard: &mut Vec<PartTouch>| {
        for _ in 0..count {
            let mut frame = Frame::new(1.0 / 60.0, Role::Solo)
                .with_world_step(1.0 / 60.0, crate::world::SimulationAuthority::Standalone);
            run_frame(host, &mut frame);
            let (touches, next) = WorldRead::new(&host.0.borrow()).touch_events_since(cursor);
            cursor = next;
            heard.extend(touches);
        }
    };
    let body_floor = |heard: &[PartTouch], began: bool| {
        heard
            .iter()
            .filter(|touch| {
                matches!(touch, PartTouch { contact, began: b }
                if *b == began
                    && ((contact.object0, contact.object1) == (body, floor)
                        || (contact.object0, contact.object1) == (floor, body)))
            })
            .count()
    };
    frames(&mut host, 60, &mut heard);
    assert_eq!(body_floor(&heard, true), 1, "one touch begins: {heard:?}");
    {
        let mut world = world.borrow_mut();
        let root = world.world_root_id();
        world
            .instances_mut()
            .set_parent(follower, Some(root))
            .unwrap();
        world.instances_mut().set_world_frame(
            body,
            crate::instance::object::Pose::at(Vec3::new(0.0, 30.0, 0.0)),
        );
    }
    frames(&mut host, 5, &mut heard);
    assert_eq!(body_floor(&heard, false), 1, "and ends once: {heard:?}");
}
