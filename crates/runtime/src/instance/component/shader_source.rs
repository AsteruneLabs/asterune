use serde::{Deserialize, Serialize};

use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use crate::shaders::MAX_SHADER_SOURCE;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShaderSourceComponent {
    pub source: String,
}

pub const SURFACE_SHADER_TEMPLATE: &str = "fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {\n    var out = base;\n    return out;\n}\n";

pub const GUI_SHADER_TEMPLATE: &str =
    "fn shade(input: EffectInput) -> vec4<f32> {\n    return input.base;\n}\n";

pub const PARTICLE_OPERATOR_TEMPLATE: &str = "fn operate(particle: ParticleState) -> ParticleState {\n    var out = particle;\n    return out;\n}\n";

impl ShaderSourceComponent {
    pub fn for_class(class: ClassId) -> Self {
        Self {
            source: match class {
                ClassId::ParticleOperator => PARTICLE_OPERATOR_TEMPLATE,
                ClassId::GuiShader => GUI_SHADER_TEMPLATE,
                _ => SURFACE_SHADER_TEMPLATE,
            }
            .to_owned(),
        }
    }

    pub fn sanitized(mut self) -> Self {
        if self.source.len() > MAX_SHADER_SOURCE {
            let mut end = MAX_SHADER_SOURCE;
            while !self.source.is_char_boundary(end) {
                end -= 1;
            }
            self.source.truncate(end);
        }
        self
    }
}

pub fn effective_source<'a>(
    arena: &'a InstanceArena,
    shader: Option<InstanceId>,
    class: ClassId,
    inline: &'a str,
) -> &'a str {
    shader
        .and_then(|id| arena.get(id))
        .filter(|node| node.class == class)
        .and_then(|node| match &node.component {
            InstanceComponent::ShaderSource(shader) => Some(shader.source.as_str()),
            _ => None,
        })
        .unwrap_or(inline)
}
