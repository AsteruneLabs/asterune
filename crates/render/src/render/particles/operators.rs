use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use asterune_runtime::shaders;

use crate::render::materials::surface_shaders::{
    check_module, declared_names, refuse_declarations, rename,
};

pub(crate) const MAX_OPERATORS: usize = 255;

const STAND_IN: &str = "fn particle_operator(index: u32, particle: ParticleState) -> ParticleState {\n    return particle;\n}\n";

#[derive(Default)]
struct Registry {
    sources: Vec<String>,
    refused: HashMap<u64, String>,
    generated: HashMap<u64, Arc<String>>,
    current: u64,
}

fn registry() -> std::sync::MutexGuard<'static, Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn operator_index(source: &str) -> Result<u32, String> {
    let hash = shaders::source_hash(source);
    {
        let registry = registry();
        if let Some(index) = registry.sources.iter().position(|known| known == source) {
            return Ok(index as u32 + 1);
        }
        if let Some(error) = registry.refused.get(&hash) {
            return Err(error.clone());
        }
        if registry.sources.len() >= MAX_OPERATORS {
            return Err(format!(
                "at most {MAX_OPERATORS} different particle operators can run"
            ));
        }
    }
    let verdict = validate(source);
    crate::render::shader_reports::report(source, verdict.clone().err());
    let mut registry = registry();
    match verdict {
        Ok(()) => {
            if let Some(index) = registry.sources.iter().position(|known| known == source) {
                return Ok(index as u32 + 1);
            }
            registry.sources.push(source.to_owned());
            let code = generate(&registry.sources);
            let hash = shaders::source_hash(&code).max(1);
            registry.generated.insert(hash, Arc::new(code));
            registry.current = hash;
            Ok(registry.sources.len() as u32)
        }
        Err(error) => {
            tracing::warn!("ParticleEmitter operator failed: {error}");
            if registry.refused.len() > 1024 {
                registry.refused.clear();
            }
            registry.refused.insert(hash, error.clone());
            Err(error)
        }
    }
}

pub(crate) fn current() -> u64 {
    registry().current
}

pub(crate) fn with_operators(source: &str, operators: u64) -> String {
    let Some(code) = registry().generated.get(&operators).cloned() else {
        return source.to_owned();
    };
    debug_assert!(source.contains(STAND_IN));
    source.replacen(STAND_IN, &code, 1)
}

fn generate(sources: &[String]) -> String {
    let mut code = String::new();
    let mut dispatch = String::from(
        "fn particle_operator(index: u32, particle: ParticleState) -> ParticleState {\n    switch index {\n",
    );
    for (position, source) in sources.iter().enumerate() {
        let index = position + 1;
        let suffix = format!("__operator{index}");
        code.push_str(&format!("// particle operator {index}\n"));
        code.push_str(&rename(source, &declared_names(source), &suffix));
        code.push('\n');
        dispatch.push_str(&format!(
            "        case {index}u: {{ return operate{suffix}(particle); }}\n"
        ));
    }
    dispatch.push_str("        default: { return particle; }\n    }\n}\n");
    code.push_str(&dispatch);
    code
}

pub(crate) fn validate(source: &str) -> Result<(), String> {
    refuse_declarations(source, "an Operator")?;
    if !declared_names(source).contains("operate") {
        return Err(
            "an Operator defines fn operate(particle: ParticleState) -> ParticleState".into(),
        );
    }
    let code = generate(std::slice::from_ref(&source.to_owned()));
    let template = super::gpu_particles::GPU_PARTICLE_SIMULATE_SOURCE;
    let offset = template
        .find(STAND_IN)
        .expect("the simulate shader has the operator stand-in");
    let full = template.replacen(STAND_IN, &code, 1);
    check_module(&full, offset + code.find('\n').map_or(0, |end| end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operators_compile_in_simulate_shader() {
        let swirl = "fn operate(particle: ParticleState) -> ParticleState {\n    var out = particle;\n    out.velocity += cross(vec3<f32>(0.0, 1.0, 0.0), particle.position) * param(0u).x * particle.dt;\n    return out;\n}\n";
        assert_eq!(validate(swirl), Ok(()));
        let error =
            validate("fn operate(particle: ParticleState) -> ParticleState {\n    return 3;\n}\n")
                .unwrap_err();
        assert!(
            error.starts_with("line 2:") && error.contains("ParticleState"),
            "{error}"
        );
        assert!(
            validate("fn other() {}")
                .unwrap_err()
                .contains("fn operate")
        );
        let code = generate(&[swirl.to_owned(), swirl.replace("0u", "1u")]);
        let full =
            super::super::gpu_particles::GPU_PARTICLE_SIMULATE_SOURCE.replacen(STAND_IN, &code, 1);
        check_module(&full, 0).unwrap();
    }
}
