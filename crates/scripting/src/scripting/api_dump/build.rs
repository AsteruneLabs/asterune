use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, anyhow};

use crate::api;
use crate::instance::superclass_of;
use crate::reflection::{
    EnumValue, MemberDescriptor, MemberKind, Mutability, ReflectionRegistry, Serialization, Variant,
};
use crate::scripting::api_dump::astra_types::{
    astra_parameter_types, astra_return_type, astra_type,
};
use crate::scripting::api_dump::instance_attribution::{InstanceSurface, scan_instance_surface};
use crate::scripting::api_dump::parameter_names::{
    ParameterNames, reconcile, scan_parameter_names,
};
use crate::scripting::api_dump::probe::{ProbedKind, ProbedMember, probe, probe_with};
use crate::scripting::api_dump::service_attribution::{
    ServiceSurface, scan_data_type_index_fallback, scan_service_surface,
};
use crate::scripting::api_dump::sources::{INSTANCE_INDEX_FALLBACK, SOURCES};
use crate::scripting::api_dump::types::{
    API_SCHEMA_VERSION, ApiAttribution, ApiClass, ApiDataType, ApiEnum, ApiEnumItem, ApiGlobal,
    ApiMember, ApiMemberKind, ApiParameter, ApiSource, ApiSurface,
};
use crate::scripting::api_dump::verify::{drop_refused_guesses, file_where_answered};
use crate::scripting::api_dump::vm_walk::walk;
use crate::scripting::bindings::audio::LuaAudioStream;
use crate::scripting::bindings::entities::systems::LuaSystemBuilder;
use crate::scripting::bindings::entities::values::LuaEntityComponent;
use crate::scripting::bindings::entities::{LuaEntityQuery, LuaEventStream, LuaRecipe};
use crate::scripting::bindings::geometry::LuaMesh;
use crate::scripting::bindings::images::LuaEditableImage;
use crate::scripting::bindings::navigation::LuaPathfindingLink;
use crate::scripting::bindings::scenes::{LuaScene, LuaSceneHandle};
use crate::scripting::bindings::shader_effect::LuaShaderEffect;
use crate::scripting::bindings::shader_source::{
    LuaGuiShader, LuaParticleOperator, LuaSurfaceShader,
};
use crate::scripting::bindings::terrain_jobs::LuaTerrainJob;
use crate::scripting::characters::animation::LuaAnimationTrack;
use crate::scripting::characters::animation_graph::{LuaAnimationGraph, LuaAnimationGraphLayer};
use crate::scripting::characters::controller::{LuaMovement, LuaMovementGoal};
use crate::scripting::characters::player::LuaPlayer;
use crate::scripting::components::api::LuaComponentDef;
use crate::scripting::components::api::documented::LuaComponentHandle;
use crate::scripting::components::query::LuaQuery;
use crate::scripting::http::{LuaHttpStream, LuaWebSocket};
use crate::scripting::input::LuaInputObject;
use crate::scripting::input_actions::LuaInputAction;
use crate::scripting::instances::tree::LuaTreeInstance;
use crate::scripting::mouse::LuaMouse;
use crate::scripting::objects::object::LuaObject;
use crate::scripting::services::game::LuaGame;
use crate::scripting::services::object::LuaServiceObject;
use crate::scripting::services::players::LuaPlayers;
use crate::scripting::services::runtime::{LuaRenderBinding, LuaTime};
use crate::scripting::services::settings::LuaSettingsCategory;
use crate::scripting::services::sound::LuaAudio;
use crate::scripting::services::testing::LuaTestInput;
#[cfg(feature = "navigation")]
use crate::scripting::services::types::{LuaPath, LuaPathRequest};
use crate::scripting::services::types::{LuaStore, LuaTween};
use crate::scripting::services::vr_controller::LuaVrController;
use crate::scripting::services::world::LuaWorld;
use crate::scripting::signals::{LuaConnection, LuaSignal};
use crate::scripting::system::{
    LuaFileHandle, LuaFilePath, LuaFileWatch, LuaTcpSocket, LuaUdpSocket,
};
use crate::scripting::systems::define::LuaSystemDefinition;
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::dimensions::{LuaUDim, LuaUDim2, LuaVec2};
use crate::scripting::values::geometry::{
    LuaAxes, LuaFaces, LuaRegion2, LuaRegion3int16, LuaVec3int16,
};
use crate::scripting::values::identity::{
    LuaEnumItem, LuaPhysicalProperties, enum_item_fields, enum_item_methods,
};
use crate::scripting::values::misc::{LuaFont, LuaPathWaypoint};
use crate::scripting::values::query::{LuaOverlapParams, LuaRaycastParams, LuaRaycastResult};
use crate::scripting::values::random_time::{LuaDateTime, LuaRandom, LuaRect, LuaVec2int16};
use crate::scripting::values::sequences::{
    LuaColorSequence, LuaColorSequenceKeypoint, LuaNumberRange, LuaNumberSequence,
    LuaNumberSequenceKeypoint, LuaTweenInfo,
};
use crate::scripting::values::spatial::documented::LuaVec3;
use crate::scripting::values::spatial::{LuaRay, LuaRegion3};
use crate::scripting::values::transform::LuaTransform;

type EnumTree = BTreeMap<String, Vec<(String, u32)>>;

macro_rules! probe_all {
    ($($(#[$meta:meta])* $ty:ident),* $(,)?) => {{
        let mut probed: BTreeMap<&'static str, Vec<ProbedMember>> = BTreeMap::new();
        $($(#[$meta])* probed.insert(stringify!($ty), probe::<$ty>());)*
        probed.insert(
            "LuaTreeInstance",
            probe_with::<LuaTreeInstance>(
                |probe| crate::scripting::instances::probe_tree_fields(probe),
                |probe| crate::scripting::instances::probe_tree_methods(probe),
            ),
        );
        probed.insert(
            "LuaServiceObject",
            probe_with::<LuaServiceObject>(
                |probe| <LuaServiceObject as mlua::UserData>::add_fields(probe),
                |probe| crate::scripting::services::object::probe_service_methods(probe),
            ),
        );
        probed.insert(
            "LuaEnumItem",
            probe_with::<LuaEnumItem>(
                |probe| enum_item_fields(probe),
                |probe| enum_item_methods(probe),
            ),
        );
        probed
    }};
}

pub(super) fn probe_every_type() -> BTreeMap<&'static str, Vec<ProbedMember>> {
    probe_all![
        LuaObject,
        LuaMesh,
        LuaPathfindingLink,
        LuaPlayer,
        LuaMouse,
        LuaMovement,
        LuaMovementGoal,
        LuaAnimationTrack,
        LuaAnimationGraph,
        LuaAnimationGraphLayer,
        LuaInputObject,
        LuaVrController,
        LuaSignal,
        LuaConnection,
        LuaGame,
        LuaWorld,
        LuaSettingsCategory,
        LuaInputAction,
        LuaPlayers,
        LuaTime,
        LuaAudio,
        LuaStore,
        LuaTween,
        #[cfg(feature = "navigation")]
        LuaPath,
        #[cfg(feature = "navigation")]
        LuaPathRequest,
        LuaTerrainJob,
        LuaScene,
        LuaSceneHandle,
        LuaHttpStream,
        LuaWebSocket,
        LuaFilePath,
        LuaFileHandle,
        LuaFileWatch,
        LuaUdpSocket,
        LuaTcpSocket,
        LuaAudioStream,
        LuaEditableImage,
        LuaShaderEffect,
        LuaSurfaceShader,
        LuaParticleOperator,
        LuaGuiShader,
        LuaVec2,
        LuaVec3,
        LuaVec3int16,
        LuaUDim,
        LuaUDim2,
        LuaColor,
        LuaTransform,
        LuaRay,
        LuaRegion2,
        LuaRegion3,
        LuaRegion3int16,
        LuaFaces,
        LuaAxes,
        LuaNumberRange,
        LuaNumberSequence,
        LuaNumberSequenceKeypoint,
        LuaColorSequence,
        LuaColorSequenceKeypoint,
        LuaTweenInfo,
        LuaPathWaypoint,
        LuaFont,
        LuaPhysicalProperties,
        LuaRaycastParams,
        LuaOverlapParams,
        LuaRaycastResult,
        LuaRenderBinding,
        LuaRandom,
        LuaDateTime,
        LuaRect,
        LuaVec2int16,
        LuaTestInput,
        LuaComponentDef,
        LuaComponentHandle,
        LuaQuery,
        LuaSystemDefinition,
        LuaEntityComponent,
        LuaEntityQuery,
        LuaSystemBuilder,
        LuaEventStream,
        LuaRecipe,
    ]
}

fn probed_member(
    type_name: &str,
    probed: &ProbedMember,
    names: &ParameterNames,
) -> Result<Option<ApiMember>> {
    if matches!(probed.kind, ProbedKind::Meta | ProbedKind::MetaField) {
        return Ok(None);
    }

    let kind = match probed.kind {
        ProbedKind::Method => ApiMemberKind::Method,
        ProbedKind::Function => ApiMemberKind::Function,
        ProbedKind::StaticField => ApiMemberKind::Constant,
        ProbedKind::FieldGet | ProbedKind::FieldSet => ApiMemberKind::Property,
        ProbedKind::Meta | ProbedKind::MetaField => unreachable!("filtered above"),
    };

    let mut member = ApiMember::bare(&probed.name, kind, ApiSource::Probe);

    let described =
        |what: &str, error: String| anyhow!("{type_name}.{}: {what}: {error}", probed.name);

    match probed.kind {
        ProbedKind::Method | ProbedKind::Function => {
            let types = probed
                .argument_type
                .map(astra_parameter_types)
                .transpose()
                .map_err(|error| described("argument type", error))?
                .unwrap_or_default();
            let named = reconcile(names, type_name, &probed.name, types.len());
            member.parameters = Some(
                types
                    .into_iter()
                    .enumerate()
                    .map(|(index, r#type)| ApiParameter {
                        name: named.as_ref().and_then(|list| list.get(index).cloned()),
                        r#type,
                    })
                    .collect(),
            );
            member.returns = probed
                .return_type
                .map(astra_return_type)
                .transpose()
                .map_err(|error| described("return type", error))?
                .flatten();
        }
        ProbedKind::FieldGet | ProbedKind::StaticField => {
            member.value_type = probed
                .return_type
                .map(astra_type)
                .transpose()
                .map_err(|error| described("value type", error))?
                .filter(|rendered| !rendered.is_empty());
            member.read_only = true;
            if member.value_type.as_deref() == Some(SIGNAL_TYPE) {
                member.kind = ApiMemberKind::Event;
                member.value_type = None;
            }
        }
        ProbedKind::FieldSet => {
            member.value_type = probed
                .argument_type
                .map(astra_type)
                .transpose()
                .map_err(|error| described("value type", error))?
                .filter(|rendered| !rendered.is_empty());
        }
        ProbedKind::Meta | ProbedKind::MetaField => unreachable!("filtered above"),
    }

    Ok(Some(member))
}

const SIGNAL_TYPE: &str = "AstScriptSignal";

fn probed_operators(members: &[ProbedMember]) -> Vec<String> {
    let mut operators: BTreeSet<String> = BTreeSet::new();
    for member in members {
        if matches!(member.kind, ProbedKind::Meta | ProbedKind::MetaField) {
            operators.insert(member.name.clone());
        }
    }
    operators.into_iter().collect()
}

pub(super) fn fold_probed(
    type_name: &str,
    members: &[ProbedMember],
    names: &ParameterNames,
) -> Result<Vec<ApiMember>> {
    let mut folded: Vec<ApiMember> = Vec::new();
    for probed in members {
        let Some(member) = probed_member(type_name, probed, names)? else {
            continue;
        };
        match folded
            .iter_mut()
            .find(|existing| existing.name == member.name)
        {
            Some(existing) if existing.kind == ApiMemberKind::Property => {
                existing.read_only = existing.read_only && member.read_only;
                if existing.value_type.is_none() {
                    existing.value_type = member.value_type;
                }
            }
            Some(_) => {}
            None => folded.push(member),
        }
    }
    Ok(folded)
}

fn reflected_member(descriptor: &MemberDescriptor, enums: &EnumTree) -> ApiMember {
    ApiMember {
        name: descriptor.name.to_owned(),
        summary: None,
        kind: match descriptor.kind {
            MemberKind::Property => ApiMemberKind::Property,
            MemberKind::Method => ApiMemberKind::Method,
            MemberKind::Event => ApiMemberKind::Event,
        },
        value_type: descriptor.default.as_ref().map(variant_type),
        parameters: None,
        returns: None,
        default: descriptor
            .default
            .as_ref()
            .map(|value| render_variant(value, enums)),
        alias_for: descriptor.alias_for.map(str::to_owned),
        read_only: descriptor.kind == MemberKind::Property
            && descriptor.mutability == Mutability::ReadOnly,
        deprecated: descriptor.deprecated,
        security: format!("{:?}", descriptor.security),
        category: Some(format!("{:?}", descriptor.category)),
        replicated: descriptor.replicated,
        serialized: descriptor.serialization == Serialization::Always,
        scriptable: descriptor.functionality.is_scriptable,
        sources: vec![ApiSource::Reflection],
        attribution: Some(ApiAttribution::Reflection),
        thread_safety: None,
    }
}

fn variant_type(default: &Variant) -> String {
    match default {
        Variant::Nil => "any?",
        Variant::Bool(_) => "boolean",
        Variant::Int(_) | Variant::Float(_) => "number",
        Variant::String(_) => "string",
        Variant::Vector2(_) => "Vector2",
        Variant::Vector3(_) => "Vector3",
        Variant::Color(_) => "Color",
        Variant::Transform(_) => "Transform",
        Variant::UDim(_) => "UDim",
        Variant::UDim2(_) => "UDim2",
        Variant::Rect(_) => "Rect",
        Variant::Ray { .. } => "Ray",
        Variant::Enum(value) => return format!("Enum.{}", value.enum_name),
        Variant::ContentId(_) => "Content",
        Variant::PhysicalProperties(_) => "PhysicalProperties",
        Variant::NumberRange(_) => "NumberRange",
        Variant::NumberSequence(_) => "NumberSequence",
        Variant::ColorSequence(_) => "ColorSequence",
        Variant::Array(_) => "{any}",
        Variant::Map(_) => "{[string]: any}",
        Variant::Instance(_) => "Instance?",
    }
    .to_owned()
}

fn render_variant(default: &Variant, enums: &EnumTree) -> String {
    let number = |value: f32| {
        if value.fract() == 0.0 && value.abs() < 1e9 {
            format!("{}", value as i64)
        } else {
            format!("{value}")
        }
    };
    let list = |values: &[f32]| {
        values
            .iter()
            .copied()
            .map(number)
            .collect::<Vec<_>>()
            .join(", ")
    };

    match default {
        Variant::Nil => "nil".to_owned(),
        Variant::Bool(value) => value.to_string(),
        Variant::Int(value) => value.to_string(),
        Variant::Float(value) => number(*value as f32),
        Variant::String(value) if value.is_empty() => "\"\"".to_owned(),
        Variant::String(value) => format!("\"{value}\""),
        Variant::Vector2(v) => format!("Vector2.new({})", list(v)),
        Variant::Vector3(v) => format!("Vector3.new({})", list(v)),
        Variant::Color(c) => format!("Color.new({})", list(c)),
        Variant::Transform(value) => format!("Transform.new({})", list(&value.position)),
        Variant::UDim(value) => format!("UDim.new({}, {})", number(value.scale), value.offset),
        Variant::UDim2(axes) => format!(
            "UDim2.new({}, {}, {}, {})",
            number(axes[0].scale),
            axes[0].offset,
            number(axes[1].scale),
            axes[1].offset
        ),
        Variant::Rect(r) => format!("Rect.new({})", list(r)),
        Variant::Ray { origin, direction } => {
            format!(
                "Ray.new(Vector3.new({}), Vector3.new({}))",
                list(origin),
                list(direction)
            )
        }
        Variant::Enum(value) => {
            format!("Enum.{}.{}", value.enum_name, enum_item_name(value, enums))
        }
        Variant::ContentId(value) if value.is_empty() => "\"\"".to_owned(),
        Variant::ContentId(value) => format!("\"{value}\""),
        Variant::PhysicalProperties(_) => "PhysicalProperties.new(...)".to_owned(),
        Variant::NumberRange(range) => format!("NumberRange.new({})", list(range)),
        Variant::NumberSequence(_) => "NumberSequence.new(...)".to_owned(),
        Variant::ColorSequence(_) => "ColorSequence.new(...)".to_owned(),
        Variant::Array(values) if values.is_empty() => "{}".to_owned(),
        Variant::Array(_) => "{...}".to_owned(),
        Variant::Map(values) if values.is_empty() => "{}".to_owned(),
        Variant::Map(_) => "{...}".to_owned(),
        Variant::Instance(_) => "nil".to_owned(),
    }
}

fn enum_item_name(value: &EnumValue, enums: &EnumTree) -> String {
    enums
        .get(value.enum_name)
        .and_then(|items| items.iter().find(|(_, number)| *number == value.value))
        .map(|(name, _)| name.clone())
        .unwrap_or_else(|| value.value.to_string())
}

pub fn dump() -> Result<ApiSurface> {
    dump_reporting().map(|(surface, _)| surface)
}

pub(super) fn dump_reporting() -> Result<(ApiSurface, Vec<String>)> {
    let registry = ReflectionRegistry::standard();
    let vm = walk()?;
    let surface = scan_service_surface();
    let instances = scan_instance_surface(registry);
    let names = scan_parameter_names();
    let probed = probe_every_type();

    let mut classes: BTreeMap<String, ApiClass> = BTreeMap::new();

    for descriptor in registry.classes() {
        let mut members = Vec::new();
        for member in &descriptor.members {
            merge_member(&mut members, reflected_member(member, &vm.enums));
        }
        classes.insert(
            descriptor.name.to_owned(),
            ApiClass {
                name: descriptor.name.to_owned(),
                superclass: descriptor.superclass.map(str::to_owned),
                creatable: descriptor.creatable,
                service: descriptor.service,
                replication: format!("{:?}", descriptor.replication_level),
                members,
            },
        );
    }

    let mut pending: Vec<String> = classes
        .values()
        .filter_map(|class| class.superclass.clone())
        .collect();
    while let Some(name) = pending.pop() {
        if classes.contains_key(&name) {
            continue;
        }
        let superclass = superclass_of(&name).map(str::to_owned);
        if let Some(parent) = &superclass {
            pending.push(parent.clone());
        }
        classes.insert(
            name.clone(),
            ApiClass {
                name,
                superclass,
                creatable: false,
                service: false,
                replication: "Standard".to_owned(),
                members: Vec::new(),
            },
        );
    }

    let mut data_types: BTreeMap<String, ApiDataType> = BTreeMap::new();

    for (type_name, registrations) in &probed {
        let owner = astra_type(type_name)
            .map_err(|error| anyhow!("{type_name} has no Astra name: {error}"))?;
        let members = fold_probed(type_name, registrations, &names)?;

        let is_instance = classes.contains_key(&owner);
        let (universal, members): (Vec<ApiMember>, Vec<ApiMember>) = members
            .into_iter()
            .partition(|member| is_instance && instances.universal.contains(&member.name));
        if !universal.is_empty() {
            attribute_universal_members(&mut classes, &universal);
        }

        if *type_name == "LuaServiceObject" {
            attribute_service_members(&mut classes, &surface, &members);
            continue;
        }

        if *type_name == "LuaTreeInstance" {
            attribute_instance_members(&mut classes, &instances, &members);
            continue;
        }

        if let Some(class) = classes.get_mut(&owner) {
            for mut member in members {
                member.attribution = Some(ApiAttribution::Guard);
                merge_member(&mut class.members, member);
            }
            continue;
        }

        let entry = data_types
            .entry(owner.clone())
            .or_insert_with(|| ApiDataType {
                name: owner.clone(),
                constructors: Vec::new(),
                members: Vec::new(),
                operators: Vec::new(),
            });
        for member in members {
            let target = match member.kind {
                ApiMemberKind::Function | ApiMemberKind::Constant => &mut entry.constructors,
                _ => &mut entry.members,
            };
            merge_member(target, member);
        }
        entry.operators = probed_operators(registrations);
    }

    for (member, owners) in INSTANCE_INDEX_FALLBACK {
        for owner in *owners {
            let Some(class) = classes.get_mut(*owner) else {
                continue;
            };
            let mut declared = ApiMember::bare(*member, ApiMemberKind::Method, ApiSource::Probe);
            declared.attribution = Some(if *owner == "Instance" {
                ApiAttribution::Universal
            } else {
                ApiAttribution::Guard
            });
            merge_member(&mut class.members, declared);
        }
    }

    for source in SOURCES {
        for rust_type in source.types {
            let Ok(astra) = astra_type(rust_type) else {
                continue;
            };
            let Some(entry) = data_types.get_mut(&astra) else {
                continue;
            };
            for name in scan_data_type_index_fallback(source.text, rust_type) {
                let mut member = ApiMember::bare(&name, ApiMemberKind::Method, ApiSource::Probe);
                member.attribution = Some(ApiAttribution::Guard);
                merge_member(&mut entry.members, member);
            }
        }
    }

    for (class, members) in &surface.dynamic {
        let Some(entry) = classes.get_mut(class) else {
            continue;
        };
        for name in members {
            let mut member = ApiMember::bare(name, ApiMemberKind::Method, ApiSource::Probe);
            member.attribution = Some(ApiAttribution::Guard);
            member.parameters = surface.parameter_names.get(name).map(|list| {
                list.iter()
                    .map(|name| ApiParameter {
                        name: Some(name.clone()),
                        r#type: "any".to_owned(),
                    })
                    .collect()
            });
            merge_member(&mut entry.members, member);
        }
    }

    drop_refused_guesses(&mut classes)?;
    for line in file_where_answered(&mut classes)? {
        if std::env::var_os("ASTERUNE_API_DUMP_REPORT").is_some() {
            eprintln!("api dump: {line}");
        }
    }

    let mut globals: Vec<ApiGlobal> = Vec::new();
    for (name, global) in &vm.globals {
        if global.lua_type != "userdata"
            && let Some(entry) = data_types.get_mut(name)
        {
            for field in &global.fields {
                if !entry
                    .constructors
                    .iter()
                    .any(|member| &member.name == field)
                    && !entry.members.iter().any(|member| &member.name == field)
                {
                    entry.constructors.push(ApiMember::bare(
                        field,
                        ApiMemberKind::Function,
                        ApiSource::Vm,
                    ));
                }
            }
            continue;
        }

        globals.push(ApiGlobal {
            name: name.clone(),
            kind: global.lua_type.clone(),
            fields: global.fields.iter().cloned().collect(),
            links_to: global_link(name, &classes),
            server_only: global.server && !global.client,
            client_only: global.client && !global.server,
        });
    }

    let enums = vm
        .enums
        .iter()
        .map(|(name, items)| ApiEnum {
            name: name.clone(),
            items: items
                .iter()
                .map(|(name, value)| ApiEnumItem {
                    name: name.clone(),
                    value: *value,
                })
                .collect(),
        })
        .collect();

    for class in classes.values_mut() {
        mark_aliases(&mut class.members);
    }
    for data_type in data_types.values_mut() {
        mark_aliases(&mut data_type.members);
        mark_aliases(&mut data_type.constructors);
    }

    for class in classes.values_mut() {
        let name = class.name.clone();
        for member in &mut class.members {
            let kind = match member.kind {
                ApiMemberKind::Property | ApiMemberKind::Constant => {
                    crate::api::MemberKind::Property
                }
                ApiMemberKind::Event | ApiMemberKind::Callback => crate::api::MemberKind::Event,
                ApiMemberKind::Method | ApiMemberKind::Function => crate::api::MemberKind::Method,
            };
            member.thread_safety = Some(
                api::thread_safety(&name, &member.name, kind)
                    .name()
                    .to_owned(),
            );
        }
    }

    for builtin in super::builtins::builtin_types() {
        match data_types.get_mut(&builtin.name) {
            Some(probed) => {
                for member in builtin.members {
                    merge_member(&mut probed.members, member);
                }
                if probed.operators.is_empty() {
                    probed.operators = builtin.operators;
                }
            }
            None => {
                data_types.insert(builtin.name.clone(), builtin);
            }
        }
    }

    let mut signatures =
        super::signatures::parse(super::signatures::SIGNATURES).map_err(|error| anyhow!(error))?;
    signatures.extend(super::signatures::declared().map_err(|error| anyhow!(error))?);
    let stale = super::signatures::apply(&mut classes, &mut data_types, &signatures);

    let mut classes: Vec<ApiClass> = classes.into_values().collect();
    for class in &mut classes {
        class.members.sort_by(|a, b| a.name.cmp(&b.name));
    }
    let mut data_types: Vec<ApiDataType> = data_types.into_values().collect();
    for data_type in &mut data_types {
        data_type.constructors.sort_by(|a, b| a.name.cmp(&b.name));
        data_type.members.sort_by(|a, b| a.name.cmp(&b.name));
    }

    Ok((
        ApiSurface {
            schema: API_SCHEMA_VERSION,
            // The SDK (`YY.R`) of the workspace, not of this build: a commit
            // or channel change must not rebuild scripting.
            generator: concat!(
                "asterune-game-core ",
                env!("CARGO_PKG_VERSION_MAJOR"),
                ".",
                env!("CARGO_PKG_VERSION_MINOR")
            )
            .to_owned(),
            classes,
            data_types,
            enums,
            globals,
        },
        stale,
    ))
}

fn global_link(name: &str, classes: &BTreeMap<String, ApiClass>) -> Option<String> {
    let class = match name {
        "game" => "DataModel",
        "world" => "World",
        "script" => "Script",
        other => other,
    };
    classes.contains_key(class).then(|| class.to_owned())
}

fn attribute_service_members(
    classes: &mut BTreeMap<String, ApiClass>,
    surface: &ServiceSurface,
    members: &[ApiMember],
) {
    let services: Vec<String> = classes
        .values()
        .filter(|class| class.service)
        .map(|class| class.name.clone())
        .collect();

    for member in members {
        let targets: Vec<String> = match surface.services_for(&member.name) {
            Some(guarded) => guarded.iter().cloned().collect(),
            None => services.clone(),
        };
        let attribution = if surface.services_for(&member.name).is_some() {
            ApiAttribution::Guard
        } else {
            ApiAttribution::Universal
        };
        for target in targets {
            if let Some(class) = classes.get_mut(&target) {
                let mut attributed = member.clone();
                attributed.attribution = Some(attribution);
                merge_member(&mut class.members, attributed);
            }
        }
    }
}

fn attribute_universal_members(classes: &mut BTreeMap<String, ApiClass>, members: &[ApiMember]) {
    let Some(class) = classes.get_mut("Instance") else {
        return;
    };
    for member in members {
        let mut attributed = member.clone();
        attributed.attribution = Some(ApiAttribution::Universal);
        merge_member(&mut class.members, attributed);
    }
}

fn attribute_instance_members(
    classes: &mut BTreeMap<String, ApiClass>,
    instances: &InstanceSurface,
    members: &[ApiMember],
) {
    for member in members {
        let targets: Vec<String> = match instances.classes_for(&member.name) {
            Some(guarded) => guarded.iter().cloned().collect(),
            None => vec!["Instance".to_owned()],
        };
        for target in targets {
            if let Some(class) = classes.get_mut(&target) {
                if class.members.iter().any(|existing| {
                    existing.name == member.name
                        && existing.kind != member.kind
                        && existing.sources.contains(&ApiSource::Reflection)
                }) {
                    continue;
                }
                let mut attributed = member.clone();
                attributed.attribution = Some(if target == "Instance" {
                    ApiAttribution::Universal
                } else {
                    ApiAttribution::Guard
                });
                let declared_read_only = class.members.iter().any(|existing| {
                    existing.name == member.name
                        && existing.read_only
                        && existing.sources.contains(&ApiSource::Reflection)
                        && existing.sources.contains(&ApiSource::Probe)
                });
                if declared_read_only || instances.read_only_on(&member.name, &target) {
                    attributed.read_only = true;
                }
                merge_member(&mut class.members, attributed);
            }
        }
    }
}

pub(super) fn merge_member(members: &mut Vec<ApiMember>, incoming: ApiMember) {
    let Some(existing) = members
        .iter_mut()
        .find(|member| member.name == incoming.name)
    else {
        members.push(incoming);
        return;
    };

    for source in incoming.sources {
        if !existing.sources.contains(&source) {
            existing.sources.push(source);
        }
    }

    if attribution_rank(incoming.attribution) > attribution_rank(existing.attribution) {
        existing.attribution = incoming.attribution;
    }

    if existing.kind != incoming.kind && incoming.kind != ApiMemberKind::Property {
        existing.kind = incoming.kind;
    }

    if incoming.parameters.is_some() {
        existing.parameters = incoming.parameters;
    }
    if incoming.returns.is_some() {
        existing.returns = incoming.returns;
    }
    if incoming.value_type.as_deref().is_some_and(|incoming| {
        !is_generic_probe_type(incoming)
            || existing
                .value_type
                .as_deref()
                .is_none_or(is_generic_probe_type)
    }) {
        existing.value_type = incoming.value_type;
    }
    if !incoming.read_only && incoming.kind == ApiMemberKind::Property {
        existing.read_only = false;
    }
}

fn attribution_rank(attribution: Option<ApiAttribution>) -> u8 {
    match attribution {
        Some(ApiAttribution::Reflection) => 3,
        Some(ApiAttribution::Universal) => 2,
        Some(ApiAttribution::Guard) => 1,
        None => 0,
    }
}

fn is_generic_probe_type(value_type: &str) -> bool {
    matches!(value_type, "any" | "any?" | "EnumItem")
}

fn mark_aliases(members: &mut [ApiMember]) {
    let pascal: BTreeSet<String> = members
        .iter()
        .filter(|member| member.name.starts_with(char::is_uppercase))
        .map(|member| member.name.clone())
        .collect();

    for member in members.iter_mut() {
        let mut chars = member.name.chars();
        let Some(first) = chars.next() else { continue };
        if !first.is_lowercase() {
            continue;
        }
        let candidate: String = first.to_uppercase().chain(chars).collect();
        if pascal.contains(&candidate) {
            member.deprecated = true;
            member.alias_for = Some(candidate);
        }
    }
}
