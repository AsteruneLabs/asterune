use super::constraints::{
    constraint_from_props, constraint_props, part_link_from_props, part_link_props,
};
use super::{
    PropMap, PropVal, animation, appearance, audio, characters, data, effects, entities, gui,
    interaction, lighting, particles, physics, scene, scripts, settings,
};
use crate::instance::ClassId;
use crate::place::{Component, Record};

pub(super) fn build_component(class: ClassId, p: &PropMap) -> Component {
    let held;
    let p = match held_to_ranges(class, p) {
        Some(props) => {
            held = props;
            &held
        }
        None => p,
    };
    build_component_in_range(class, p)
}

fn held_to_ranges(class: ClassId, p: &PropMap) -> Option<PropMap> {
    let mut held: Option<PropMap> = None;
    for (name, min, max) in crate::reflection::number_ranges(class) {
        let Some((key, value)) = p.get_key_value(name) else {
            continue;
        };
        let next = match value {
            PropVal::Float(v) if !v.is_finite() => None,
            PropVal::Float(v) => Some(PropVal::Float(v.clamp(min, max))),
            PropVal::Double(v) if !v.is_finite() => None,
            PropVal::Double(v) => Some(PropVal::Double(v.clamp(f64::from(min), f64::from(max)))),
            PropVal::Int(v) => Some(PropVal::Int(
                (*v as f32).clamp(min, max.min(i32::MAX as f32)).round() as i32,
            )),
            _ => continue,
        };
        if next.as_ref() == Some(value) {
            continue;
        }
        let props = held.get_or_insert_with(|| p.clone());
        match next {
            Some(next) => props.insert(key, next),
            None => props.remove(key),
        };
    }
    held
}

fn build_component_in_range(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        Object => Component::Object(Box::new(super::objects::object_record_from_props(p))),
        Terrain | Camera => scene::decode(class, p),
        Decal | MaterialVariant => appearance::decode(class, p),
        Players => characters::decode(class, p),
        Motor6D | PathfindingLink => physics::decode(class, p),
        ClassId::Environment
        | PointLight
        | SpotLight
        | SurfaceLight
        | AreaLight
        | LightingScenario => lighting::decode(class, p),
        SurfaceShader | ParticleOperator | GuiShader | ShaderEffect => effects::decode(class, p),
        ParticleEmitter | Beam | Trail => particles::decode(class, p),
        Audio
        | Sound
        | SoundGroup
        | ChorusSoundEffect
        | EchoSoundEffect
        | EqualizerSoundEffect
        | FlangeSoundEffect
        | PitchShiftSoundEffect
        | TremoloSoundEffect
        | DistortionSoundEffect
        | CompressorSoundEffect => audio::decode(class, p),
        Animation | KeyframeSequence | Keyframe | KeyframeMarker | AnimationGraph
        | RetargetProfile | IKControl | LookAtControl | FootPlacementControl | SpringControl
        | Pose => animation::decode(class, p),
        ScreenGui | BillboardGui | SurfaceGui => gui::layers::decode(class, p),
        Frame | ImageLabel | ImageButton | TextLabel | TextButton | TextBox | ScrollingFrame
        | SceneFrame | VideoFrame => gui::objects::decode(class, p),
        Prompts | Chat => interaction::decode(class, p),
        TranslationTable | StatsItem => data::decode(class, p),
        RemoteEvent | RemoteFunction | Script | ModuleScript | ComponentDefinition | System
        | ExecutionGroup => scripts::decode(class, p),
        Foliage => entities::decode(class, p),
        World | Physics | Network => settings::decode(class, p),
        BallSocketConstraint
        | UniversalConstraint
        | HingeConstraint
        | RodConstraint
        | RopeConstraint
        | SpringConstraint
        | PrismaticConstraint
        | CylindricalConstraint
        | TorsionSpringConstraint
        | PlaneConstraint
        | AlignPosition
        | AlignOrientation
        | LinearVelocity
        | AngularVelocity
        | VectorForce
        | Torque
        | LineForce => match constraint_from_props(class, p) {
            Some(constraint) => Component::Constraint(constraint),
            None => Component::None,
        },
        Weld | NoCollisionConstraint => match part_link_from_props(class, p) {
            Some(link) => Component::PartLink(link),
            None => Component::None,
        },
        _ => Component::None,
    }
}

pub(super) fn fill_component_props(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::Object(object) => super::objects::object_props(object, p),
        Component::Terrain(..) | Component::Camera(..) => scene::encode(record, p),
        Component::MaterialVariant(..) | Component::FaceAppearance { .. } => {
            appearance::encode(record, p)
        }
        Component::PlayersService(..) => characters::encode(record, p),
        Component::Joint { .. } | Component::Pathfinding(..) => physics::encode(record, p),
        Component::Environment(..) | Component::Light(..) | Component::LightingScenario(..) => {
            lighting::encode(record, p)
        }
        Component::ShaderSource(..) | Component::ShaderEffect(..) => effects::encode(record, p),
        Component::Particle(..) | Component::Beam(..) | Component::Trail(..) => {
            particles::encode(record, p)
        }
        Component::Audio { .. }
        | Component::Sound(..)
        | Component::SoundGroup(..)
        | Component::SoundEffect(..) => audio::encode(record, p),
        Component::Animation(..)
        | Component::KeyframeSequence(..)
        | Component::Keyframe(..)
        | Component::KeyframeMarker(..)
        | Component::AnimationGraph(..)
        | Component::RetargetProfile(..)
        | Component::RigControl(..)
        | Component::Pose(..) => animation::encode(record, p),
        Component::GuiLayer { .. } => gui::layers::encode(record, p),
        Component::GuiObject { .. } => gui::objects::encode(record, p),
        Component::Prompts(..) | Component::Chat(..) => interaction::encode(record, p),
        Component::StatsItem(..) | Component::TranslationTable(..) => data::encode(record, p),
        Component::Remote(..) | Component::Script(..) | Component::ExecutionGroup(..) => {
            scripts::encode(record, p)
        }
        Component::Foliage(..) => entities::encode(record, p),
        Component::WorldSettings(..)
        | Component::PhysicsSettings(..)
        | Component::NetworkSettings(..) => settings::encode(record, p),
        Component::None => {}
        Component::Constraint(constraint) => constraint_props(constraint, p),
        Component::PartLink(link) => part_link_props(link, p),
    }
}
