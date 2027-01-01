use super::WorldError;
use crate::instance::{ClassId, InstanceComponent, InstanceId, ShaderSourceComponent};
use crate::world::World;

macro_rules! shader_source {
    ($read:ident, $write:ident, $class:ident, $class_name:literal, family = $family:literal, compile_family = $compile:literal) => {
        #[doc = concat!("Read-only access to `", $class_name, "`.")]
        #[derive(Clone, Copy)]
        pub struct $read<'w> {
            world: &'w World,
            shader: &'w ShaderSourceComponent,
        }

        impl<'w> $read<'w> {
            #[doc = concat!("Returns a view if `id` identifies a `", $class_name, "`.")]
            #[doc(hidden)]
            pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
                match world.node(id) {
                    Some(node) if node.class == ClassId::$class => match &node.component {
                        InstanceComponent::ShaderSource(shader) => Ok(Self { world, shader }),
                        _ => Err(super::component_view::wrong(world, id, $class_name)),
                    },
                    _ => Err(super::component_view::wrong(world, id, $class_name)),
                }
            }

            pub fn source(&self) -> String {
                self.shader.source.clone()
            }

            pub fn compile_error(&self) -> Option<String> {
                if self.shader.source.is_empty() {
                    return None;
                }
                self.world
                    .shader_reports()
                    .compile_result(&self.shader.source)
                    .flatten()
            }

            pub fn compiled(&self) -> bool {
                matches!(
                    self.world
                        .shader_reports()
                        .compile_result(&self.shader.source),
                    Some(None)
                )
            }
        }

        #[doc = concat!("Mutable access to `", $class_name, "`.")]
        pub struct $write<'w> {
            world: &'w mut World,
            id: InstanceId,
        }

        impl<'w> $write<'w> {
            #[doc = concat!("Each operation verifies that `id` still identifies a `", $class_name, "`.")]
            #[doc(hidden)]
            pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
                Self { world, id }
            }
        }

        #[asterune_macros::api(class = $class_name, family = $family, read = $read)]
        impl $write<'_> {
            /// Its WGSL (at most 64 KB); the engine compiles it when it is
            /// next drawn.
            #[api(property = "Source", get = source, replicate, changed)]
            pub fn set_source(&mut self, source: String) -> Result<(), WorldError> {
                $read::of(self.world, self.id)?;
                if source.len() > crate::shaders::MAX_SHADER_SOURCE {
                    return Err(WorldError::Invalid {
                        property: "Source",
                        reason: format!("a {}'s Source is at most 64 KB", $class_name),
                    });
                }
                let id = self.id;
                if let Some(InstanceComponent::ShaderSource(shader)) =
                    self.world.node_mut(id).map(|node| &mut node.component)
                {
                    shader.source = source;
                }
                self.world.instances_mut().notify_changed(id, "Source");
                Ok(())
            }
        }

        #[asterune_macros::api(class = $class_name, family = $compile, read = $read)]
        impl $read<'_> {
            /// Why its code did not compile (nil while it compiled or has
            /// not been tried).
            #[api(property = "CompileError", read_only, ty = "string?")]
            pub fn compile_error_property(&self) -> Option<String> {
                self.compile_error()
            }

            /// Whether its code compiled.
            #[api(property = "Compiled", read_only)]
            pub fn compiled_property(&self) -> bool {
                self.compiled()
            }
        }
    };
}

shader_source!(
    SurfaceShaderRef,
    SurfaceShaderMut,
    SurfaceShader,
    "SurfaceShader",
    family = "surface_shader.source",
    compile_family = "surface_shader.compile"
);
shader_source!(
    ParticleOperatorRef,
    ParticleOperatorMut,
    ParticleOperator,
    "ParticleOperator",
    family = "particle_operator.source",
    compile_family = "particle_operator.compile"
);
shader_source!(
    GuiShaderRef,
    GuiShaderMut,
    GuiShader,
    "GuiShader",
    family = "gui_shader.source",
    compile_family = "gui_shader.compile"
);
