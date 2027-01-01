use crate::instance::ClassId;
use crate::reflection::registry::descriptors::{MemberDescriptor, declared, event};

pub(super) fn add_members_effects(id: ClassId, members: &mut Vec<MemberDescriptor>) {
    use ClassId::*;
    if id == ParticleEmitter {
        let emission = crate::world_api::particle_emitter_emission_reflection(id);
        let appearance = crate::world_api::particle_emitter_appearance_reflection(id);
        let collision = crate::world_api::particle_emitter_collision_reflection(id);
        let operator = crate::world_api::particle_emitter_operator_reflection(id);
        let state = crate::world_api::particle_emitter_operator_state_reflection(id);
        members.extend([
            declared(&emission, "Enabled"),
            declared(&appearance, "Color"),
            declared(&emission, "Rate"),
            declared(&emission, "Lifetime"),
            declared(&emission, "Speed"),
            declared(&appearance, "Size"),
            declared(&appearance, "Texture"),
            declared(&appearance, "Mesh"),
            declared(&appearance, "CastShadow"),
            declared(&appearance, "LightEmission"),
            declared(&emission, "VelocitySpread"),
            declared(&emission, "Acceleration"),
            declared(&appearance, "ZOffset"),
            declared(&emission, "VelocityInheritance"),
            declared(&emission, "Drag"),
            declared(&emission, "LockedToObject"),
            declared(&emission, "EmissionDirection"),
            event("OnEmitRequested"),
        ]);
        members.extend(crate::world_api::particle_emitter_bursts_reflection(id));
        members.extend([
            declared(&appearance, "Preset"),
            declared(&appearance, "Brightness"),
            declared(&appearance, "LightInfluence"),
            declared(&appearance, "Orientation"),
            declared(&appearance, "FlipbookLayout"),
            declared(&appearance, "FlipbookMode"),
            declared(&appearance, "FlipbookFramerate"),
            declared(&appearance, "FlipbookStartRandom"),
            declared(&collision, "CollisionMode"),
            declared(&collision, "Bounciness"),
            declared(&collision, "CollisionFriction"),
            declared(&collision, "SubEmitter"),
            declared(&collision, "SubEmitterTrigger"),
            declared(&collision, "SubEmitterCount"),
            declared(&appearance, "VolumetricEmission"),
            declared(&emission, "Seed"),
            declared(&collision, "WorldCollision"),
            declared(&emission, "EmitFromSurface"),
            declared(&operator, "Shader"),
            declared(&operator, "Operator"),
            declared(&state, "OperatorError"),
            declared(&state, "OperatorParameters"),
            declared(&operator, "SetOperatorParameter"),
            declared(&state, "GetOperatorParameter"),
        ]);
    }
    if id == Foliage {
        let streaming = crate::world_api::foliage_streaming_reflection(id);
        let counts = crate::world_api::foliage_counts_reflection(id);
        members.extend([
            declared(&streaming, "StreamDistance"),
            declared(&counts, "FoliageCount"),
            declared(&counts, "EntityCount"),
            declared(&streaming, "Promote"),
        ]);
    }
    if id == Beam {
        let ribbon = crate::world_api::beam_ribbon_reflection(id);
        let shape = crate::world_api::beam_shape_reflection(id);
        members.extend([
            declared(&ribbon, "Attachment0"),
            declared(&ribbon, "Attachment1"),
            declared(&ribbon, "Enabled"),
            declared(&ribbon, "Color"),
            declared(&ribbon, "ColorSequence"),
            declared(&ribbon, "Transparency"),
            declared(&ribbon, "TransparencySequence"),
            declared(&ribbon, "Brightness"),
            declared(&ribbon, "LightEmission"),
            declared(&ribbon, "LightInfluence"),
            declared(&shape, "Width0"),
            declared(&shape, "Width1"),
            declared(&shape, "CurveSize0"),
            declared(&shape, "CurveSize1"),
            declared(&shape, "Segments"),
            declared(&ribbon, "FaceCamera"),
            declared(&shape, "ZOffset"),
            declared(&shape, "Curve"),
            declared(&ribbon, "Texture"),
            declared(&ribbon, "TextureLength"),
            declared(&ribbon, "TextureMode"),
            declared(&shape, "TextureSpeed"),
        ]);
    }
    if id == Trail {
        let ribbon = crate::world_api::trail_ribbon_reflection(id);
        let shape = crate::world_api::trail_shape_reflection(id);
        members.extend([
            declared(&ribbon, "Attachment0"),
            declared(&ribbon, "Attachment1"),
            declared(&ribbon, "Enabled"),
            declared(&shape, "Lifetime"),
            declared(&ribbon, "Color"),
            declared(&ribbon, "ColorSequence"),
            declared(&ribbon, "Transparency"),
            declared(&ribbon, "TransparencySequence"),
            declared(&shape, "WidthScale"),
            declared(&ribbon, "Brightness"),
            declared(&ribbon, "LightEmission"),
            declared(&ribbon, "LightInfluence"),
            declared(&shape, "MinLength"),
            declared(&shape, "MaxLength"),
            declared(&ribbon, "FaceCamera"),
            declared(&ribbon, "Texture"),
            declared(&ribbon, "TextureLength"),
            declared(&ribbon, "TextureMode"),
        ]);
    }
}
