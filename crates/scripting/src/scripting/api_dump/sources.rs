use crate::scripting::api_dump::source_scan::{fn_body, impl_body};

pub struct SourceFile {
    #[cfg_attr(not(test), allow(dead_code))]
    pub path: &'static str,
    pub text: &'static str,
    pub types: &'static [&'static str],
}

macro_rules! source {
    ($path:literal, [$($ty:literal),* $(,)?]) => {
        SourceFile { path: $path, text: include_str!($path), types: &[$($ty),*] }
    };
}

pub const SOURCES: &[SourceFile] = &[
    source!("../instances/api.rs", ["LuaTreeInstance"]),
    source!("../objects/userdata.rs", ["LuaObject"]),
    source!("../characters/animation.rs", ["LuaAnimationTrack"]),
    source!(
        "../characters/animation_graph.rs",
        ["LuaAnimationGraph", "LuaAnimationGraphLayer"]
    ),
    source!(
        "../characters/controller.rs",
        ["LuaMovement", "LuaMovementGoal"]
    ),
    source!("../characters/player.rs", ["LuaPlayer"]),
    source!("../signals.rs", ["LuaConnection", "LuaSignal"]),
    source!("../input.rs", ["LuaInputObject"]),
    source!("../services/vr_controller.rs", ["LuaVrController"]),
    source!("../services/players.rs", ["LuaPlayers"]),
    source!("../mouse.rs", ["LuaMouse"]),
    source!("../services/runtime.rs", ["LuaRenderBinding", "LuaTime"]),
    source!("../services/world.rs", ["LuaWorld"]),
    source!("../services/settings.rs", ["LuaSettingsCategory"]),
    source!("../input_actions.rs", ["LuaInputAction"]),
    source!("../services/datastore.rs", ["LuaStore"]),
    source!("../services/game.rs", ["LuaGame"]),
    source!("../services/path.rs", ["LuaPath", "LuaPathRequest"]),
    source!("../http.rs", ["LuaHttpStream", "LuaWebSocket"]),
    source!(
        "../system.rs",
        ["LuaFileHandle", "LuaFilePath", "LuaFileWatch"]
    ),
    source!("../system/sockets.rs", ["LuaTcpSocket", "LuaUdpSocket"]),
    source!("../services/sound.rs", ["LuaAudio"]),
    source!("../services/testing.rs", ["LuaTestInput"]),
    source!("../services/tween.rs", ["LuaTween"]),
    source!("../services/object/members.rs", ["LuaServiceObject"]),
    source!(
        "../components/api.rs",
        ["LuaComponentDef", "LuaComponentHandle"]
    ),
    source!("../components/query.rs", ["LuaQuery"]),
    source!("../systems/define.rs", ["LuaSystemDefinition"]),
    source!(
        "../bindings/entities.rs",
        ["LuaEntityQuery", "LuaEventStream", "LuaRecipe"]
    ),
    source!("../bindings/entities/values.rs", ["LuaEntityComponent"]),
    source!("../bindings/entities/systems.rs", ["LuaSystemBuilder"]),
    source!("../bindings/geometry.rs", ["LuaMesh"]),
    source!("../bindings/terrain_jobs.rs", ["LuaTerrainJob"]),
    source!("../bindings/scenes.rs", ["LuaScene", "LuaSceneHandle"]),
    source!("../bindings/audio.rs", ["LuaAudioStream"]),
    source!("../bindings/images.rs", ["LuaEditableImage"]),
    source!("../bindings/shader_effect.rs", ["LuaShaderEffect"]),
    source!(
        "../bindings/shader_source.rs",
        ["LuaGuiShader", "LuaParticleOperator", "LuaSurfaceShader"]
    ),
    source!("../bindings/navigation.rs", ["LuaPathfindingLink"]),
    source!("../values/transform.rs", ["LuaTransform"]),
    source!("../values/color.rs", ["LuaColor"]),
    source!(
        "../values/dimensions.rs",
        ["LuaUDim", "LuaUDim2", "LuaVec2"]
    ),
    source!(
        "../values/identity.rs",
        ["LuaEnumItem", "LuaPhysicalProperties"]
    ),
    source!("../values/spatial.rs", ["LuaRay", "LuaRegion3", "LuaVec3"]),
    source!(
        "../values/query.rs",
        ["LuaOverlapParams", "LuaRaycastParams", "LuaRaycastResult"]
    ),
    source!(
        "../values/random_time.rs",
        ["LuaDateTime", "LuaRandom", "LuaRect", "LuaVec2int16"]
    ),
    source!(
        "../values/geometry.rs",
        [
            "LuaAxes",
            "LuaFaces",
            "LuaRegion2",
            "LuaRegion3int16",
            "LuaVec3int16"
        ]
    ),
    source!(
        "../values/misc.rs",
        ["LuaFont", "LuaPathWaypoint", "LuaTweenInfo"]
    ),
    source!(
        "../values/sequences.rs",
        [
            "LuaColorSequence",
            "LuaColorSequenceKeypoint",
            "LuaNumberRange",
            "LuaNumberSequence",
            "LuaNumberSequenceKeypoint",
        ]
    ),
];

pub const TREE_INSTANCE_FAMILIES: &[&str] = &[
    include_str!("../bindings/camera.rs"),
    include_str!("../bindings/sound.rs"),
    include_str!("../bindings/scripts.rs"),
    include_str!("../bindings/animation.rs"),
    include_str!("../bindings/joints.rs"),
    include_str!("../bindings/explosions.rs"),
    include_str!("../bindings/remotes.rs"),
    include_str!("../bindings/gui.rs"),
    include_str!("../bindings/shared.rs"),
    include_str!("../bindings/stats_items.rs"),
];

pub fn registry_bodies(source: &SourceFile, type_name: &str, registry: &str) -> Vec<&'static str> {
    let own = impl_body(source.text, type_name).and_then(|body| fn_body(body, registry));
    let families: &[&str] = if type_name == "LuaTreeInstance" {
        TREE_INSTANCE_FAMILIES
    } else {
        &[]
    };
    let families = families.iter().filter_map(|text| fn_body(text, registry));
    own.into_iter().chain(families).collect()
}

pub const INSTANCE_FIELD_SOURCES: &[(&str, &str, &str)] = &[
    (
        include_str!("../gui_instances.rs"),
        "add_gui_fields",
        "GuiObject",
    ),
    (
        include_str!("../gui_instances/fields_core.rs"),
        "add_gui_fields_core",
        "GuiObject",
    ),
    (
        include_str!("../gui_instances/fields_core.rs"),
        "add_gui_layer_fields",
        "ScreenGui",
    ),
    (
        include_str!("../gui_instances/fields_text.rs"),
        "add_gui_fields_text",
        "GuiObject",
    ),
    (
        include_str!("../gui_instances/fields_text.rs"),
        "add_gui_fields_text_modern",
        "GuiObject",
    ),
    (
        include_str!("../gui_instances/fields_ui.rs"),
        "add_gui_fields_ui",
        "GuiObject",
    ),
    (
        include_str!("../gui_instances/fields_scene.rs"),
        "add_gui_fields_scene",
        "GuiObject",
    ),
    (
        include_str!("../gui_instances/fields_video.rs"),
        "add_gui_fields_video",
        "GuiObject",
    ),
    (
        include_str!("../bindings/terrain.rs"),
        "add_terrain_methods",
        "Terrain",
    ),
    (
        include_str!("../bindings/camera_view.rs"),
        "add_camera_projection_fields",
        "Camera",
    ),
    (
        include_str!("../bindings/camera_view.rs"),
        "add_camera_projection_methods",
        "Camera",
    ),
    (
        include_str!("../bindings/terrain.rs"),
        "add_terrain_fields",
        "Terrain",
    ),
    (
        include_str!("../bindings/environment.rs"),
        "add_environment_fields",
        "Atmosphere",
    ),
    (
        include_str!("../bindings/environment.rs"),
        "add_environment_methods",
        "Environment",
    ),
    (
        include_str!("../bindings/material.rs"),
        "add_material_fields",
        "MaterialVariant",
    ),
    (
        include_str!("../bindings/material.rs"),
        "add_material_methods",
        "MaterialVariant",
    ),
    (
        include_str!("../bindings/vfx.rs"),
        "add_vfx_fields",
        "ParticleEmitter",
    ),
    (
        include_str!("../bindings/vfx.rs"),
        "add_vfx_methods",
        "ParticleEmitter",
    ),
    (
        include_str!("../bindings/vfx.rs"),
        "add_particle_emitter_fields",
        "ParticleEmitter",
    ),
    (
        include_str!("../bindings/vfx.rs"),
        "add_ribbon_fields",
        "Beam",
    ),
    (
        include_str!("../bindings/translation.rs"),
        "add_translation_table_methods",
        "TranslationTable",
    ),
    (
        include_str!("../parallel/library.rs"),
        "add_execution_group_fields",
        "ExecutionGroup",
    ),
    (
        include_str!("../parallel/library.rs"),
        "add_execution_group_methods",
        "ExecutionGroup",
    ),
];

pub const INSTANCE_UNIVERSAL_SOURCES: &[(&str, &str)] = &[
    (
        include_str!("../instances/universal.rs"),
        "add_universal_instance_fields",
    ),
    (
        include_str!("../instances/universal.rs"),
        "add_universal_instance_methods",
    ),
];

pub const INSTANCE_HELPER_SOURCES: &[&str] = &[
    include_str!("../instances/tree.rs"),
    include_str!("../bindings/translation.rs"),
    include_str!("../services/stats.rs"),
    include_str!("../services/tween.rs"),
    include_str!("../bindings/terrain.rs"),
    include_str!("../bindings/environment.rs"),
    include_str!("../bindings/material.rs"),
    include_str!("../bindings/vfx.rs"),
    include_str!("../gui_instances/fields_scene.rs"),
    include_str!("../gui_instances/fields_video.rs"),
];

#[cfg(test)]
pub const SHADOWED_INSTANCE_PROPERTIES: &[(&str, &str)] = &[];

#[cfg(test)]
pub const SHADOWED_PART_PROPERTIES: &[(&str, &str)] = &[];

pub const INSTANCE_INDEX_FALLBACK: &[(&str, &[&str])] = &[
    ("InvokeServer", &["RemoteFunction"]),
    ("InvokeClient", &["RemoteFunction"]),
    ("Invoke", &["BindableFunction"]),
    ("WaitForChild", &["Instance"]),
];

pub const INSTANCE_RECEIVER_GUARDS: &[&str] = &[
    "baked_read",
    "baked_edit",
    "surface_override_of",
    "edit_surface_override",
    "surface_appearance_map_of",
    "edit_surface_appearance_map",
    "normal_map_of",
    "edit_normal_map",
    "translation_table",
    "edit_translation_table",
    "tool_guard",
    "terrain_of",
    "edit_terrain",
    "scene_read",
    "scene_write",
    "depth_of_field",
    "model_lod_of",
    "edit_model_lod",
    "particle_of",
    "edit_particle",
    "beam_of",
    "edit_beam",
    "trail_of",
    "edit_trail",
    "surface_gui_number",
    "edit_surface_gui_number",
    "clear_particles",
];

#[cfg(test)]
pub const INSTANCE_IGNORED_GUARDS: &[(&str, &str)] = &[
    (
        "add_translation_table_methods",
        "a registering body of its own, scanned as one",
    ),
    (
        "parent_id",
        "resolves the instance being assigned to `Parent`, not the receiver",
    ),
    (
        "instance_value",
        "wraps any id as its userdata; the classes are its output types",
    ),
    ("is_player_value", "asks whether an *argument* is a Player"),
    (
        "gui_absolute_layout",
        "walks ancestors for the ScreenGui; names no receiver class",
    ),
    (
        "add_gui_fields_core",
        "a registering body of its own, scanned as one",
    ),
    (
        "add_gui_fields_text",
        "a registering body of its own, scanned as one",
    ),
    (
        "add_gui_fields_text_modern",
        "a registering body of its own, scanned as one",
    ),
    (
        "add_terrain_fields",
        "a registering body of its own, scanned as one",
    ),
    (
        "add_environment_fields",
        "a registering body of its own, scanned as one",
    ),
    (
        "add_material_fields",
        "a registering body of its own, scanned as one",
    ),
    (
        "add_material_methods",
        "a registering body of its own, scanned as one",
    ),
    (
        "add_vfx_fields",
        "a registering body of its own, scanned as one",
    ),
    (
        "add_vfx_methods",
        "a registering body of its own, scanned as one",
    ),
    (
        "add_particle_emitter_fields",
        "a registering body of its own, scanned as one",
    ),
    (
        "add_ribbon_fields",
        "a registering body of its own, scanned as one",
    ),
    (
        "add_gui_fields_scene",
        "a registering body of its own, scanned as one",
    ),
    (
        "add_gui_fields_video",
        "a registering body of its own, scanned as one",
    ),
    (
        "camera_argument",
        "validates a Camera passed as an argument to CurrentCamera",
    ),
];

pub struct ServiceSource {
    #[cfg_attr(not(test), allow(dead_code))]
    pub path: &'static str,
    pub text: &'static str,
    pub function: Option<&'static str>,
}

macro_rules! service_source {
    ($path:literal, $function:expr) => {
        ServiceSource {
            path: $path,
            text: include_str!($path),
            function: $function,
        }
    };
}

pub const SERVICE_SOURCES: &[ServiceSource] = &[
    service_source!(
        "../services/object/methods_core.rs",
        Some("add_service_methods_core")
    ),
    service_source!(
        "../services/object/methods_components.rs",
        Some("add_service_methods_components")
    ),
    service_source!(
        "../services/object/methods_gui.rs",
        Some("add_service_methods_gui")
    ),
    service_source!(
        "../services/object/methods_interaction.rs",
        Some("add_service_methods_interaction")
    ),
    service_source!(
        "../services/object/methods_misc.rs",
        Some("add_service_methods_misc")
    ),
    service_source!(
        "../services/object/network.rs",
        Some("add_network_service_methods")
    ),
    service_source!(
        "../services/object/network.rs",
        Some("add_network_service_fields")
    ),
    service_source!(
        "../services/object/engine_ui.rs",
        Some("add_engine_ui_methods")
    ),
    service_source!("../input_actions.rs", Some("add_input_action_methods")),
    service_source!(
        "../services/replication.rs",
        Some("add_replication_service_methods")
    ),
    service_source!("../services/place.rs", Some("add_place_service_methods")),
    service_source!("../system.rs", Some("add_system_service_fields")),
    service_source!("../system.rs", Some("add_system_service_methods")),
    service_source!(
        "../services/history.rs",
        Some("add_history_service_methods")
    ),
    service_source!("../services/history.rs", Some("add_history_service_fields")),
    service_source!("../services/log.rs", Some("add_log_service_methods")),
    service_source!("../services/log.rs", Some("add_log_service_fields")),
    service_source!("../services/testing.rs", Some("add_test_service_methods")),
    service_source!("../services/testing.rs", Some("add_test_service_fields")),
    service_source!(
        "../services/material.rs",
        Some("add_material_service_methods")
    ),
    service_source!(
        "../services/reflection.rs",
        Some("add_reflection_service_methods")
    ),
    service_source!("../services/place.rs", Some("add_place_service_fields")),
    service_source!(
        "../services/material.rs",
        Some("add_material_service_fields")
    ),
    service_source!("../input.rs", Some("add_user_input_methods")),
    service_source!("../input.rs", Some("add_touch_fields")),
    service_source!("../services/gui.rs", Some("add_gui_service_fields")),
    service_source!("../services/gui.rs", Some("add_gui_service_methods")),
    service_source!("../services/vr.rs", Some("add_vr_service_fields")),
    service_source!("../services/vr.rs", Some("add_vr_service_methods")),
    service_source!("../services/devices.rs", Some("add_policy_service_methods")),
    service_source!(
        "../services/devices.rs",
        Some("add_localization_service_fields")
    ),
    service_source!(
        "../services/devices.rs",
        Some("add_localization_service_methods")
    ),
    service_source!("../services/object/members.rs", None),
];

#[cfg(test)]
pub const SHARED_SERVICE_ROOT: &str = include_str!("../services/object.rs");
