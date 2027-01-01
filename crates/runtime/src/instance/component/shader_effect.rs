use serde::{Deserialize, Serialize};

use crate::shaders::SHADER_PARAMETERS;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShaderEffectComponent {
    pub enabled: bool,
    pub priority: i32,
    pub source: String,
    pub params: Vec<[f32; 4]>,
}

impl Default for ShaderEffectComponent {
    fn default() -> Self {
        Self {
            enabled: true,
            priority: 0,
            source:
                "fn effect(uv: vec2<f32>, color: vec4<f32>) -> vec4<f32> {\n    return color;\n}\n"
                    .to_owned(),
            params: vec![[0.0; 4]; SHADER_PARAMETERS],
        }
    }
}

impl ShaderEffectComponent {
    pub fn sanitized(mut self) -> Self {
        self.params.resize(SHADER_PARAMETERS, [0.0; 4]);
        for value in self.params.iter_mut().flatten() {
            if !value.is_finite() {
                *value = 0.0;
            }
        }
        if self.source.len() > 64 * 1024 {
            self.source.truncate(64 * 1024);
        }
        self
    }
}
