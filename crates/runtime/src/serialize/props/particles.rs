use super::value::{
    get_bool, get_color, get_content, get_f32, get_i32, get_ref, get_string, get_u32, get_vector2,
    get_vector3,
};
use super::{PropMap, PropVal};
use crate::instance::ClassId;
use crate::place::{Component, Record};

pub(super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        ParticleEmitter => {
            let mut value =
                crate::instance::ParticleComponent::for_class(class).unwrap_or_else(|| {
                    crate::instance::ParticleComponent::for_class(ParticleEmitter).unwrap()
                });
            value.enabled = get_bool(p, "Enabled").unwrap_or(value.enabled);
            value.texture = get_content(p, "Texture").unwrap_or(value.texture);
            value.mesh = get_content(p, "Mesh")
                .filter(|mesh| !mesh.is_empty())
                .map(Box::new);
            value.color = get_color(p, "Color").unwrap_or(value.color);
            value.secondary_color = get_color(p, "SecondaryColor").unwrap_or(value.secondary_color);
            value.light_emission = get_f32(p, "LightEmission").unwrap_or(value.light_emission);
            value.rate = get_f32(p, "Rate").unwrap_or(value.rate);
            value.lifetime = get_f32(p, "Lifetime").unwrap_or(value.lifetime);
            value.speed = get_f32(p, "Speed").unwrap_or(value.speed);
            value.velocity_spread = get_f32(p, "VelocitySpread").unwrap_or(value.velocity_spread);
            value.acceleration = get_vector3(p, "Acceleration").unwrap_or(value.acceleration);
            value.z_offset = get_f32(p, "ZOffset").unwrap_or(value.z_offset);
            value.velocity_inheritance =
                get_f32(p, "VelocityInheritance").unwrap_or(value.velocity_inheritance);
            value.drag = get_f32(p, "Drag").unwrap_or(value.drag);
            value.locked_to_object =
                get_bool(p, "LockedToObject").unwrap_or(value.locked_to_object);
            value.emission_direction = get_u32(p, "EmissionDirection")
                .unwrap_or(u32::from(value.emission_direction))
                as u8;
            value.size = get_f32(p, "Size").unwrap_or(value.size);
            value.heat = get_f32(p, "Heat").unwrap_or(value.heat);
            value.opacity = get_f32(p, "Opacity").unwrap_or(value.opacity);
            value.rise_velocity = get_f32(p, "RiseVelocity").unwrap_or(value.rise_velocity);
            if let Some(sequence) = get_string(p, "Color").and_then(|v| parse_color_sequence(&v)) {
                value.color = sequence.first().map(|key| key.value).unwrap_or(value.color);
                value.color_sequence = sequence;
            }
            if let Some(sequence) = get_string(p, "Size").and_then(|v| parse_number_sequence(&v)) {
                value.size = sequence.first().map(|key| key.value).unwrap_or(value.size);
                value.size_sequence = sequence;
            }
            if let Some(sequence) =
                get_string(p, "Transparency").and_then(|v| parse_number_sequence(&v))
            {
                value.transparency_sequence = sequence;
            }
            if let Some(range) = get_string(p, "Lifetime").and_then(|v| parse_number_range(&v)) {
                value.lifetime = (range.min + range.max) * 0.5;
                value.lifetime_range = range;
            }
            if let Some(range) = get_string(p, "Speed").and_then(|v| parse_number_range(&v)) {
                value.speed = (range.min + range.max) * 0.5;
                value.speed_range = range;
            }
            if let Some(range) = get_string(p, "Rotation").and_then(|v| parse_number_range(&v)) {
                value.rotation_range = range;
            }
            if let Some(range) = get_string(p, "RotSpeed").and_then(|v| parse_number_range(&v)) {
                value.rot_speed_range = range;
            }
            value.time_scale = get_f32(p, "TimeScale").unwrap_or(value.time_scale);
            value.light_influence = get_f32(p, "LightInfluence").unwrap_or(value.light_influence);
            value.orientation = get_u32(p, "Orientation")
                .unwrap_or(u32::from(value.orientation))
                .min(3) as u8;
            value.shape = get_u32(p, "Shape").unwrap_or(u32::from(value.shape)).min(3) as u8;
            value.shape_style = get_u32(p, "ShapeStyle")
                .unwrap_or(u32::from(value.shape_style))
                .min(1) as u8;
            value.shape_in_out = get_u32(p, "ShapeInOut")
                .unwrap_or(u32::from(value.shape_in_out))
                .min(2) as u8;
            value.shape_partial = get_f32(p, "ShapePartial").unwrap_or(value.shape_partial);
            value.spread_angle = get_vector2(p, "SpreadAngle").unwrap_or(value.spread_angle);
            value.preset = get_u32(p, "Preset")
                .unwrap_or(u32::from(value.preset))
                .min(4) as u8;
            value.brightness = get_f32(p, "Brightness")
                .unwrap_or(value.brightness)
                .max(0.0);
            value.flipbook_layout = get_u32(p, "FlipbookLayout")
                .unwrap_or(u32::from(value.flipbook_layout))
                .min(3) as u8;
            value.flipbook_mode = get_u32(p, "FlipbookMode")
                .unwrap_or(u32::from(value.flipbook_mode))
                .min(3) as u8;
            if let Some(range) =
                get_string(p, "FlipbookFramerate").and_then(|v| parse_number_range(&v))
            {
                value.flipbook_framerate = range;
            }
            value.flipbook_start_random =
                get_bool(p, "FlipbookStartRandom").unwrap_or(value.flipbook_start_random);
            value.collision_mode = get_u32(p, "CollisionMode")
                .unwrap_or(u32::from(value.collision_mode))
                .min(3) as u8;
            value.bounciness = get_f32(p, "Bounciness")
                .unwrap_or(value.bounciness)
                .clamp(0.0, 1.0);
            value.collision_friction = get_f32(p, "CollisionFriction")
                .unwrap_or(value.collision_friction)
                .clamp(0.0, 1.0);
            value.sub_emitter = get_ref(p, "SubEmitter");
            value.sub_emitter_trigger = get_u32(p, "SubEmitterTrigger")
                .unwrap_or(u32::from(value.sub_emitter_trigger))
                .min(1) as u8;
            value.sub_emitter_count = get_u32(p, "SubEmitterCount")
                .unwrap_or(value.sub_emitter_count)
                .clamp(1, 64);
            value.volumetric_emission = get_f32(p, "VolumetricEmission")
                .unwrap_or(value.volumetric_emission)
                .max(0.0);
            value.seed = get_i32(p, "Seed").map_or(0, |seed| seed as u32);
            value.world_collision = get_bool(p, "WorldCollision").unwrap_or(false);
            value.cast_shadow = get_bool(p, "CastShadow").unwrap_or(true);
            value.emit_from_surface = get_bool(p, "EmitFromSurface").unwrap_or(false);
            value.shader = get_ref(p, "Shader");
            value.operator = get_string(p, "Operator").unwrap_or_default();
            value.operator_params = get_string(p, "OperatorParameters")
                .and_then(|json| serde_json::from_str::<Vec<[f32; 4]>>(&json).ok())
                .map(|mut params| {
                    params.truncate(crate::shaders::PARTICLE_OPERATOR_PARAMETERS);
                    params
                })
                .unwrap_or_default();
            if let Some(sequence) = get_string(p, "Squash").and_then(|v| parse_number_sequence(&v))
            {
                value.squash = sequence;
            }
            Component::Particle(value)
        }
        Beam => {
            let sequence = |name| get_string(p, name).and_then(|v| parse_number_sequence(&v));
            Component::Beam(crate::instance::BeamComponent {
                attachment0: get_ref(p, "Attachment0"),
                attachment1: get_ref(p, "Attachment1"),
                enabled: get_bool(p, "Enabled").unwrap_or(true),
                color: get_color(p, "Color").unwrap_or([1.0; 3]),
                transparency: get_f32(p, "Transparency").unwrap_or(0.0).clamp(0.0, 1.0),
                width0: get_f32(p, "Width0").unwrap_or(0.25).max(0.0),
                width1: get_f32(p, "Width1").unwrap_or(0.25).max(0.0),
                texture: get_content(p, "Texture").unwrap_or_default(),
                texture_speed: get_f32(p, "TextureSpeed").unwrap_or(0.0),
                color_sequence: get_string(p, "ColorSequence")
                    .and_then(|v| parse_color_sequence(&v))
                    .unwrap_or_default(),
                transparency_sequence: sequence("TransparencySequence").unwrap_or_default(),
                curve_size0: get_f32(p, "CurveSize0").unwrap_or(0.0),
                curve_size1: get_f32(p, "CurveSize1").unwrap_or(0.0),
                segments: get_u32(p, "Segments").unwrap_or(10).clamp(1, 1000),
                face_camera: get_bool(p, "FaceCamera").unwrap_or(false),
                texture_length: get_f32(p, "TextureLength").unwrap_or(1.0).max(0.001),
                texture_mode: get_u32(p, "TextureMode").unwrap_or(0).min(2) as u8,
                light_emission: get_f32(p, "LightEmission").unwrap_or(0.0).clamp(0.0, 1.0),
                light_influence: get_f32(p, "LightInfluence").unwrap_or(0.0).clamp(0.0, 1.0),
                brightness: get_f32(p, "Brightness").unwrap_or(1.0).max(0.0),
                z_offset: get_f32(p, "ZOffset").unwrap_or(0.0),
                curve: get_ref(p, "Curve"),
            })
        }
        Trail => {
            let sequence = |name| get_string(p, name).and_then(|v| parse_number_sequence(&v));
            Component::Trail(crate::instance::TrailComponent {
                attachment0: get_ref(p, "Attachment0"),
                attachment1: get_ref(p, "Attachment1"),
                enabled: get_bool(p, "Enabled").unwrap_or(true),
                lifetime: get_f32(p, "Lifetime").unwrap_or(2.0).max(0.0),
                color: get_color(p, "Color").unwrap_or([1.0; 3]),
                transparency: get_f32(p, "Transparency").unwrap_or(0.0).clamp(0.0, 1.0),
                min_length: get_f32(p, "MinLength").unwrap_or(0.028).max(0.0),
                color_sequence: get_string(p, "ColorSequence")
                    .and_then(|v| parse_color_sequence(&v))
                    .unwrap_or_default(),
                transparency_sequence: sequence("TransparencySequence").unwrap_or_default(),
                width_scale: sequence("WidthScale").unwrap_or_default(),
                texture: get_content(p, "Texture").unwrap_or_default(),
                texture_length: get_f32(p, "TextureLength").unwrap_or(1.0).max(0.001),
                texture_mode: get_u32(p, "TextureMode").unwrap_or(0).min(2) as u8,
                light_emission: get_f32(p, "LightEmission").unwrap_or(0.0).clamp(0.0, 1.0),
                light_influence: get_f32(p, "LightInfluence").unwrap_or(0.0).clamp(0.0, 1.0),
                brightness: get_f32(p, "Brightness").unwrap_or(1.0).max(0.0),
                face_camera: get_bool(p, "FaceCamera").unwrap_or(false),
                max_length: get_f32(p, "MaxLength").unwrap_or(0.0).max(0.0),
            })
        }
        _ => unreachable!("class routed to the particles property codec"),
    }
}

pub(super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::Particle(v) => {
            p.insert("Enabled", PropVal::Bool(v.enabled));
            p.insert("Texture", PropVal::Content(v.texture.clone()));
            p.insert(
                "Mesh",
                PropVal::Content(v.mesh.as_deref().cloned().unwrap_or_default()),
            );
            p.insert("Color", PropVal::Color(v.color));
            p.insert("SecondaryColor", PropVal::Color(v.secondary_color));
            p.insert("LightEmission", PropVal::Float(v.light_emission));
            p.insert("Rate", PropVal::Float(v.rate));
            p.insert("Lifetime", PropVal::Float(v.lifetime));
            p.insert("Speed", PropVal::Float(v.speed));
            p.insert("VelocitySpread", PropVal::Float(v.velocity_spread));
            p.insert("Acceleration", PropVal::Vector3(v.acceleration));
            p.insert("ZOffset", PropVal::Float(v.z_offset));
            p.insert(
                "VelocityInheritance",
                PropVal::Float(v.velocity_inheritance),
            );
            p.insert("Drag", PropVal::Float(v.drag));
            p.insert("LockedToObject", PropVal::Bool(v.locked_to_object));
            p.insert(
                "EmissionDirection",
                PropVal::Token(u32::from(v.emission_direction)),
            );
            p.insert("Size", PropVal::Float(v.size));
            p.insert("Heat", PropVal::Float(v.heat));
            p.insert("Opacity", PropVal::Float(v.opacity));
            p.insert("RiseVelocity", PropVal::Float(v.rise_velocity));
            if record.class == "ParticleEmitter" {
                p.insert(
                    "Color",
                    PropVal::String(color_sequence_string(&v.color_sequence)),
                );
                p.insert(
                    "Size",
                    PropVal::String(number_sequence_string(&v.size_sequence)),
                );
                p.insert(
                    "Transparency",
                    PropVal::String(number_sequence_string(&v.transparency_sequence)),
                );
                p.insert(
                    "Lifetime",
                    PropVal::String(number_range_string(v.lifetime_range)),
                );
                p.insert("Speed", PropVal::String(number_range_string(v.speed_range)));
                p.insert(
                    "Rotation",
                    PropVal::String(number_range_string(v.rotation_range)),
                );
                p.insert(
                    "RotSpeed",
                    PropVal::String(number_range_string(v.rot_speed_range)),
                );
                p.insert("Squash", PropVal::String(number_sequence_string(&v.squash)));
                p.insert("TimeScale", PropVal::Float(v.time_scale));
                p.insert("LightInfluence", PropVal::Float(v.light_influence));
                p.insert("Orientation", PropVal::Token(u32::from(v.orientation)));
                p.insert("Shape", PropVal::Token(u32::from(v.shape)));
                p.insert("ShapeStyle", PropVal::Token(u32::from(v.shape_style)));
                p.insert("ShapeInOut", PropVal::Token(u32::from(v.shape_in_out)));
                p.insert("ShapePartial", PropVal::Float(v.shape_partial));
                p.insert("SpreadAngle", PropVal::Vector2(v.spread_angle));
                p.insert("Preset", PropVal::Token(u32::from(v.preset)));
                p.insert("Brightness", PropVal::Float(v.brightness));
                p.insert(
                    "FlipbookLayout",
                    PropVal::Token(u32::from(v.flipbook_layout)),
                );
                p.insert("FlipbookMode", PropVal::Token(u32::from(v.flipbook_mode)));
                p.insert(
                    "FlipbookFramerate",
                    PropVal::String(number_range_string(v.flipbook_framerate)),
                );
                p.insert(
                    "FlipbookStartRandom",
                    PropVal::Bool(v.flipbook_start_random),
                );
                p.insert("CollisionMode", PropVal::Token(u32::from(v.collision_mode)));
                p.insert("Bounciness", PropVal::Float(v.bounciness));
                p.insert("CollisionFriction", PropVal::Float(v.collision_friction));
                p.insert("SubEmitter", PropVal::Ref(v.sub_emitter));
                p.insert(
                    "SubEmitterTrigger",
                    PropVal::Token(u32::from(v.sub_emitter_trigger)),
                );
                p.insert("SubEmitterCount", PropVal::Int(v.sub_emitter_count as i32));
                p.insert("VolumetricEmission", PropVal::Float(v.volumetric_emission));
                p.insert("Seed", PropVal::Int(v.seed as i32));
                p.insert("WorldCollision", PropVal::Bool(v.world_collision));
                p.insert("CastShadow", PropVal::Bool(v.cast_shadow));
                p.insert("EmitFromSurface", PropVal::Bool(v.emit_from_surface));
                p.insert("Shader", PropVal::Ref(v.shader));
                p.insert("Operator", PropVal::String(v.operator.clone()));
                if let Ok(json) = serde_json::to_string(&v.operator_params) {
                    p.insert("OperatorParameters", PropVal::String(json));
                }
            }
        }
        Component::Beam(v) => {
            p.insert("Attachment0", PropVal::Ref(v.attachment0));
            p.insert("Attachment1", PropVal::Ref(v.attachment1));
            p.insert("Enabled", PropVal::Bool(v.enabled));
            p.insert("Color", PropVal::Color(v.color));
            p.insert("Transparency", PropVal::Float(v.transparency));
            p.insert("Width0", PropVal::Float(v.width0));
            p.insert("Width1", PropVal::Float(v.width1));
            p.insert("Texture", PropVal::Content(v.texture.clone()));
            p.insert("TextureSpeed", PropVal::Float(v.texture_speed));
            p.insert(
                "ColorSequence",
                PropVal::String(color_sequence_string(&v.color_sequence)),
            );
            p.insert(
                "TransparencySequence",
                PropVal::String(number_sequence_string(&v.transparency_sequence)),
            );
            p.insert("CurveSize0", PropVal::Float(v.curve_size0));
            p.insert("CurveSize1", PropVal::Float(v.curve_size1));
            p.insert("Segments", PropVal::Int(v.segments as i32));
            p.insert("FaceCamera", PropVal::Bool(v.face_camera));
            p.insert("TextureLength", PropVal::Float(v.texture_length));
            p.insert("TextureMode", PropVal::Token(u32::from(v.texture_mode)));
            p.insert("LightEmission", PropVal::Float(v.light_emission));
            p.insert("LightInfluence", PropVal::Float(v.light_influence));
            p.insert("Brightness", PropVal::Float(v.brightness));
            p.insert("ZOffset", PropVal::Float(v.z_offset));
            p.insert("Curve", PropVal::Ref(v.curve));
        }
        Component::Trail(v) => {
            p.insert("Attachment0", PropVal::Ref(v.attachment0));
            p.insert("Attachment1", PropVal::Ref(v.attachment1));
            p.insert("Enabled", PropVal::Bool(v.enabled));
            p.insert("Lifetime", PropVal::Float(v.lifetime));
            p.insert("Color", PropVal::Color(v.color));
            p.insert("Transparency", PropVal::Float(v.transparency));
            p.insert("MinLength", PropVal::Float(v.min_length));
            p.insert(
                "ColorSequence",
                PropVal::String(color_sequence_string(&v.color_sequence)),
            );
            p.insert(
                "TransparencySequence",
                PropVal::String(number_sequence_string(&v.transparency_sequence)),
            );
            p.insert(
                "WidthScale",
                PropVal::String(number_sequence_string(&v.width_scale)),
            );
            p.insert("Texture", PropVal::Content(v.texture.clone()));
            p.insert("TextureLength", PropVal::Float(v.texture_length));
            p.insert("TextureMode", PropVal::Token(u32::from(v.texture_mode)));
            p.insert("LightEmission", PropVal::Float(v.light_emission));
            p.insert("LightInfluence", PropVal::Float(v.light_influence));
            p.insert("Brightness", PropVal::Float(v.brightness));
            p.insert("FaceCamera", PropVal::Bool(v.face_camera));
            p.insert("MaxLength", PropVal::Float(v.max_length));
        }
        _ => unreachable!("component routed to the particles property codec"),
    }
}

pub(super) fn number_range_string(value: crate::instance::NumberRangeComponent) -> String {
    format!("{} {}", value.min, value.max)
}

fn parse_number_range(value: &str) -> Option<crate::instance::NumberRangeComponent> {
    let mut parts = value.split_whitespace().map(str::parse::<f32>);
    let min = parts.next()?.ok()?;
    let max = parts.next().and_then(Result::ok).unwrap_or(min);
    Some(crate::instance::NumberRangeComponent { min, max })
}

pub(super) fn number_sequence_string(value: &crate::instance::NumberSequenceComponent) -> String {
    value
        .iter()
        .map(|key| format!("{} {} {}", key.time, key.value, key.envelope))
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_number_sequence(value: &str) -> Option<crate::instance::NumberSequenceComponent> {
    let numbers: Vec<f32> = value
        .split_whitespace()
        .map(str::parse::<f32>)
        .collect::<Result<_, _>>()
        .ok()?;
    if numbers.len() < 6 || !numbers.len().is_multiple_of(3) {
        return None;
    }
    Some(
        numbers
            .as_chunks::<3>()
            .0
            .iter()
            .map(|key| crate::instance::NumberSequenceKeypointComponent {
                time: key[0],
                value: key[1],
                envelope: key[2],
            })
            .collect(),
    )
}

pub(super) fn color_sequence_string(value: &crate::instance::ColorSequenceComponent) -> String {
    value
        .iter()
        .map(|key| {
            format!(
                "{} {} {} {} {}",
                key.time, key.value[0], key.value[1], key.value[2], key.envelope
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_color_sequence(value: &str) -> Option<crate::instance::ColorSequenceComponent> {
    let numbers: Vec<f32> = value
        .split_whitespace()
        .map(str::parse::<f32>)
        .collect::<Result<_, _>>()
        .ok()?;
    if numbers.len() < 10 || !numbers.len().is_multiple_of(5) {
        return None;
    }
    Some(
        numbers
            .as_chunks::<5>()
            .0
            .iter()
            .map(|key| crate::instance::ColorSequenceKeypointComponent {
                time: key[0],
                value: [key[1], key[2], key[3]],
                envelope: key[4],
            })
            .collect(),
    )
}
