use super::WorldError;
use super::component_view::component_view;
use crate::instance::ShaderEffectComponent;
use crate::shaders::SHADER_PARAMETERS;

component_view!(
    ShaderEffectRef,
    ShaderEffectMut,
    ShaderEffectComponent,
    "ShaderEffect",
    shader_effect,
    shader_effect_mut
);

const MAX_SOURCE: usize = 64 * 1024;

fn slot(index: i64) -> Result<usize, WorldError> {
    if !(0..SHADER_PARAMETERS as i64).contains(&index) {
        return Err(WorldError::Invalid {
            property: "index",
            reason: format!(
                "of a ShaderEffect's parameter is 0 to {}",
                SHADER_PARAMETERS - 1
            ),
        });
    }
    Ok(index as usize)
}

impl ShaderEffectRef<'_> {
    pub fn enabled(&self) -> bool {
        self.component.enabled
    }
    pub fn priority(&self) -> i64 {
        i64::from(self.component.priority)
    }
    pub fn source(&self) -> String {
        self.component.source.clone()
    }
}

impl ShaderEffectMut<'_> {
    fn edit(
        &mut self,
        member: &'static str,
        change: impl FnOnce(&mut ShaderEffectComponent),
    ) -> Result<(), WorldError> {
        let id = self.id;
        let Some(effect) = self
            .world
            .instances_mut()
            .component_mut::<ShaderEffectComponent>(id)
        else {
            return Err(super::component_view::wrong(self.world, id, "ShaderEffect"));
        };
        let before = effect.clone();
        change(effect);
        *effect = effect.clone().sanitized();
        if *effect != before {
            self.world.instances_mut().notify_changed(id, member);
        }
        Ok(())
    }
}

#[asterune_macros::api(class = "ShaderEffect", family = "shader_effect.pass", read = ShaderEffectRef)]
impl ShaderEffectMut<'_> {
    /// Whether it runs.
    #[api(
        property = "Enabled", get = enabled, replicate, changed,
        reflect = property("Enabled", Variant::Bool(true))
    )]
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.edit("Enabled", |effect| effect.enabled = enabled)
    }

    /// Its place among the frame's passes (lower runs first; 32 bits).
    #[api(
        property = "Priority", get = priority, replicate, changed,
        reflect = property("Priority", Variant::Int(0))
    )]
    pub fn set_priority(&mut self, priority: i64) -> Result<(), WorldError> {
        let priority = i32::try_from(priority).map_err(|_| WorldError::Invalid {
            property: "Priority",
            reason: format!("{priority} does not fit 32 bits"),
        })?;
        self.edit("Priority", |effect| effect.priority = priority)
    }

    /// Its WGSL (at most 64 KB).
    #[api(
        property = "Source", get = source, replicate, changed,
        reflect = property("Source", Variant::String(crate::instance::ShaderEffectComponent::default().source))
    )]
    pub fn set_source(&mut self, source: String) -> Result<(), WorldError> {
        if source.len() > MAX_SOURCE {
            return Err(WorldError::Invalid {
                property: "Source",
                reason: "is at most 64 KB".into(),
            });
        }
        self.edit("Source", |effect| effect.source = source)
    }

    /// Sets the parameter its shader reads as `param(index)`.
    #[api(
        method = "SetParameter",
        arg_types = "number, number | boolean | Vector2 | Vector3 | Color | { number }",
        parallel = "SerialOnly", reflect = method("SetParameter")
    )]
    pub fn set_parameter(
        &mut self,
        index: i64,
        value: crate::world_api::ShaderParameter,
    ) -> Result<(), WorldError> {
        let index = slot(index)?;
        self.edit("Parameters", |effect| {
            effect.params.resize(SHADER_PARAMETERS, [0.0; 4]);
            effect.params[index] = value.0;
        })
    }
}

#[asterune_macros::api(class = "ShaderEffect", family = "shader_effect.state", read = ShaderEffectRef)]
impl ShaderEffectRef<'_> {
    /// Why its source failed to compile, or nil (also before it has been
    /// tried).
    #[api(
        property = "CompileError", read_only, ty = "string?",
        reflect = property("CompileError", Variant::String(String::new())).read_only()
    )]
    pub fn compile_error(&self) -> Option<String> {
        self.world
            .shader_reports()
            .compile_result(&self.component.source)
            .flatten()
    }

    /// Whether its source compiled.
    #[api(
        property = "Compiled", read_only,
        reflect = property("Compiled", Variant::Bool(false)).read_only()
    )]
    pub fn compiled(&self) -> bool {
        matches!(
            self.world
                .shader_reports()
                .compile_result(&self.component.source),
            Some(None)
        )
    }

    /// What `SetParameter` stored, as it is saved (JSON).
    #[api(
        property = "Parameters", read_only, ty = "string",
        reflect = property(
            "Parameters",
            Variant::String(serde_json::to_string(&crate::instance::ShaderEffectComponent::default().params).unwrap_or_default()),
        ).saved_read_only()
    )]
    pub fn parameters(&self) -> String {
        serde_json::to_string(&self.component.params).unwrap_or_default()
    }

    /// The parameter its shader reads as `param(index)`, as four numbers.
    #[api(
        method = "GetParameter", returns = "(number, number, number, number)",
        parallel = "ReadParallel", reflect = method("GetParameter")
    )]
    pub fn get_parameter(&self, index: i64) -> Result<(f32, f32, f32, f32), WorldError> {
        let index = slot(index)?;
        let [x, y, z, w] = self
            .component
            .params
            .get(index)
            .copied()
            .unwrap_or([0.0; 4]);
        Ok((x, y, z, w))
    }
}
