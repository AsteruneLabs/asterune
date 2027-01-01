use super::component_view::component_view;
use super::finite;
use super::math::Color;
use super::particles::ShaderParameter;
use super::{Handle, Material, SurfaceShader, WorldError};
use crate::instance::MaterialVariantComponent;
use crate::materials::MaterialChannels;
use crate::shaders::{MATERIAL_SHADER_PARAMETERS, MAX_SHADER_SOURCE};

component_view!(
    MaterialVariantRef,
    MaterialVariantMut,
    MaterialVariantComponent,
    "MaterialVariant",
    material_variant,
    material_variant_mut
);

fn override_value(property: &'static str, value: f32) -> Result<f32, WorldError> {
    let value = finite(property, value)?;
    Ok(if value < 0.0 { -1.0 } else { value.min(1.0) })
}

macro_rules! channels {
    ($read:ident, $write:ident, $component:ty, $class:literal, family = $family:literal) => {
        impl $read<'_> {
            pub fn roughness(&self) -> f32 {
                self.component.roughness
            }
            pub fn metalness(&self) -> f32 {
                self.component.metalness
            }
            pub fn channels(&self) -> MaterialChannels {
                self.component.channels
            }
            pub fn clearcoat(&self) -> f32 {
                self.component.channels.clearcoat
            }
            pub fn clearcoat_roughness(&self) -> f32 {
                self.component.channels.clearcoat_roughness
            }
            pub fn anisotropy(&self) -> f32 {
                self.component.channels.anisotropy
            }
            pub fn anisotropy_direction(&self) -> f32 {
                self.component.channels.anisotropy_direction
            }
            pub fn sheen(&self) -> f32 {
                self.component.channels.sheen
            }
            pub fn sheen_color(&self) -> Color {
                Color::from_array(self.component.channels.sheen_color)
            }
            pub fn sheen_roughness(&self) -> f32 {
                self.component.channels.sheen_roughness
            }
            pub fn specular_tint(&self) -> Color {
                Color::from_array(self.component.channels.specular_tint)
            }
            pub fn transmission(&self) -> f32 {
                self.component.channels.transmission
            }
            pub fn thickness(&self) -> f32 {
                self.component.channels.thickness
            }
            pub fn ior(&self) -> f32 {
                self.component.channels.ior
            }
            pub fn subsurface(&self) -> f32 {
                self.component.channels.subsurface
            }
            pub fn subsurface_color(&self) -> Color {
                Color::from_array(self.component.channels.subsurface_color)
            }
            pub fn emissive_color(&self) -> Color {
                Color::from_array(self.component.channels.emissive_color)
            }
            pub fn emissive_strength(&self) -> f32 {
                self.component.channels.emissive_strength
            }
            pub fn diffuse_roughness(&self) -> f32 {
                self.component.channels.diffuse_roughness
            }
        }

        impl $write<'_> {
            fn channel(
                &mut self,
                member: &'static str,
                change: impl FnOnce(&mut MaterialChannels),
            ) -> Result<(), WorldError> {
                let id = self.id;
                let Some(component) = self.world.instances_mut().component_mut::<$component>(id)
                else {
                    return Err(super::component_view::wrong(self.world, id, $class));
                };
                let mut channels = component.channels;
                change(&mut channels);
                let channels = channels.clamped();
                if channels != component.channels {
                    component.channels = channels;
                    self.world.instances_mut().notify_changed(id, member);
                }
                Ok(())
            }
        }

        #[asterune_macros::api(class = $class, family = $family, read = $read)]
        impl $write<'_> {
            /// How rough it is (0 to 1; below 0 keeps the material's own).
            #[api(
                property = "Roughness", get = roughness, replicate, changed,
                reflect = appearance("Roughness", Variant::Float(-1.0))
            )]
            pub fn set_roughness(&mut self, roughness: f32) -> Result<(), WorldError> {
                let roughness = override_value("Roughness", roughness)?;
                self.set("Roughness", roughness, |surface| &mut surface.roughness)
            }

            /// How metallic it is (0 to 1; below 0 keeps the material's own).
            #[api(
                property = "Metalness", get = metalness, replicate, changed,
                reflect = appearance("Metalness", Variant::Float(-1.0))
            )]
            pub fn set_metalness(&mut self, metalness: f32) -> Result<(), WorldError> {
                let metalness = override_value("Metalness", metalness)?;
                self.set("Metalness", metalness, |surface| &mut surface.metalness)
            }

            /// How thick a clear lacquer over it is, 0 (none) to 1.
            #[api(
                property = "Clearcoat", get = clearcoat, replicate, changed,
                reflect = appearance("Clearcoat", Variant::Float(f64::from(crate::materials::MaterialChannels::default().clearcoat)))
            )]
            pub fn set_clearcoat(&mut self, clearcoat: f32) -> Result<(), WorldError> {
                let clearcoat = finite("Clearcoat", clearcoat)?;
                self.channel("Clearcoat", |channels| channels.clearcoat = clearcoat)
            }

            /// How rough the lacquer is, 0 to 1.
            #[api(
                property = "ClearcoatRoughness", get = clearcoat_roughness, replicate, changed,
                reflect = appearance("ClearcoatRoughness", Variant::Float(f64::from(crate::materials::MaterialChannels::default().clearcoat_roughness)))
            )]
            pub fn set_clearcoat_roughness(&mut self, roughness: f32) -> Result<(), WorldError> {
                let roughness = finite("ClearcoatRoughness", roughness)?;
                self.channel("ClearcoatRoughness", |channels| {
                    channels.clearcoat_roughness = roughness
                })
            }

            /// How far its highlights stretch along one direction, 0 to 1.
            #[api(
                property = "Anisotropy", get = anisotropy, replicate, changed,
                reflect = appearance("Anisotropy", Variant::Float(f64::from(crate::materials::MaterialChannels::default().anisotropy)))
            )]
            pub fn set_anisotropy(&mut self, anisotropy: f32) -> Result<(), WorldError> {
                let anisotropy = finite("Anisotropy", anisotropy)?;
                self.channel("Anisotropy", |channels| channels.anisotropy = anisotropy)
            }

            /// Which direction its highlights stretch along, in degrees
            /// (wrapped into 0..360).
            #[api(
                property = "AnisotropyDirection", get = anisotropy_direction, replicate, changed,
                reflect = appearance("AnisotropyDirection", Variant::Float(f64::from(crate::materials::MaterialChannels::default().anisotropy_direction)))
            )]
            pub fn set_anisotropy_direction(&mut self, degrees: f32) -> Result<(), WorldError> {
                let degrees = finite("AnisotropyDirection", degrees)?;
                self.channel("AnisotropyDirection", |channels| {
                    channels.anisotropy_direction = degrees
                })
            }

            /// How much cloth-like sheen it has, 0 to 1.
            #[api(
                property = "Sheen", get = sheen, replicate, changed,
                reflect = appearance("Sheen", Variant::Float(f64::from(crate::materials::MaterialChannels::default().sheen)))
            )]
            pub fn set_sheen(&mut self, sheen: f32) -> Result<(), WorldError> {
                let sheen = finite("Sheen", sheen)?;
                self.channel("Sheen", |channels| channels.sheen = sheen)
            }

            /// The sheen's colour.
            #[api(
                property = "SheenColor", get = sheen_color, replicate, changed,
                reflect = appearance("SheenColor", Variant::Color(crate::materials::MaterialChannels::default().sheen_color))
            )]
            pub fn set_sheen_color(&mut self, color: Color) -> Result<(), WorldError> {
                self.channel("SheenColor", |channels| channels.sheen_color = color.to_array())
            }

            /// How rough the sheen is, 0 to 1.
            #[api(
                property = "SheenRoughness", get = sheen_roughness, replicate, changed,
                reflect = appearance("SheenRoughness", Variant::Float(f64::from(crate::materials::MaterialChannels::default().sheen_roughness)))
            )]
            pub fn set_sheen_roughness(&mut self, roughness: f32) -> Result<(), WorldError> {
                let roughness = finite("SheenRoughness", roughness)?;
                self.channel("SheenRoughness", |channels| channels.sheen_roughness = roughness)
            }

            /// A colour on a dielectric's reflection; white is none.
            #[api(
                property = "SpecularTint", get = specular_tint, replicate, changed,
                reflect = appearance("SpecularTint", Variant::Color(crate::materials::MaterialChannels::default().specular_tint))
            )]
            pub fn set_specular_tint(&mut self, tint: Color) -> Result<(), WorldError> {
                self.channel("SpecularTint", |channels| channels.specular_tint = tint.to_array())
            }

            /// How much light passes through it, 0 to 1.
            #[api(
                property = "Transmission", get = transmission, replicate, changed,
                reflect = appearance("Transmission", Variant::Float(f64::from(crate::materials::MaterialChannels::default().transmission)))
            )]
            pub fn set_transmission(&mut self, transmission: f32) -> Result<(), WorldError> {
                let transmission = finite("Transmission", transmission)?;
                self.channel("Transmission", |channels| channels.transmission = transmission)
            }

            /// How thick its transmissive body is, in metres (0 to 100): how
            /// far a refracted ray travels and how much colour it takes on.
            #[api(
                property = "Thickness", get = thickness, replicate, changed,
                reflect = appearance("Thickness", Variant::Float(f64::from(crate::materials::MaterialChannels::default().thickness)))
            )]
            pub fn set_thickness(&mut self, thickness: f32) -> Result<(), WorldError> {
                let thickness = finite("Thickness", thickness)?;
                self.channel("Thickness", |channels| channels.thickness = thickness)
            }

            /// Its index of refraction (1 to 3).
            #[api(
                property = "IOR", get = ior, replicate, changed,
                reflect = appearance("IOR", Variant::Float(f64::from(crate::materials::MaterialChannels::default().ior)))
            )]
            pub fn set_ior(&mut self, ior: f32) -> Result<(), WorldError> {
                let ior = finite("IOR", ior)?;
                self.channel("IOR", |channels| channels.ior = ior)
            }

            /// How rough its diffuse surface is below the eye's scale, 0 (a
            /// Lambert surface, as smooth plastic) to 1 (as rough as dry clay:
            /// lit flat, brighter toward the light behind the viewer); below
            /// 0 the material's own (EON, Portsmouth et al. 2025).
            #[api(
                property = "DiffuseRoughness", get = diffuse_roughness, replicate, changed,
                reflect = appearance("DiffuseRoughness", Variant::Float(f64::from(crate::materials::MaterialChannels::default().diffuse_roughness)))
            )]
            pub fn set_diffuse_roughness(&mut self, roughness: f32) -> Result<(), WorldError> {
                let roughness = finite("DiffuseRoughness", roughness)?;
                self.channel("DiffuseRoughness", |channels| {
                    channels.diffuse_roughness = roughness
                })
            }

            /// How much light scatters under its surface, 0 to 1.
            #[api(
                property = "Subsurface", get = subsurface, replicate, changed,
                reflect = appearance("Subsurface", Variant::Float(f64::from(crate::materials::MaterialChannels::default().subsurface)))
            )]
            pub fn set_subsurface(&mut self, subsurface: f32) -> Result<(), WorldError> {
                let subsurface = finite("Subsurface", subsurface)?;
                self.channel("Subsurface", |channels| channels.subsurface = subsurface)
            }

            /// The colour light takes on under its surface.
            #[api(
                property = "SubsurfaceColor", get = subsurface_color, replicate, changed,
                reflect = appearance("SubsurfaceColor", Variant::Color(crate::materials::MaterialChannels::default().subsurface_color))
            )]
            pub fn set_subsurface_color(&mut self, color: Color) -> Result<(), WorldError> {
                self.channel("SubsurfaceColor", |channels| {
                    channels.subsurface_color = color.to_array()
                })
            }

            /// The colour it glows.
            #[api(
                property = "EmissiveColor", get = emissive_color, replicate, changed,
                reflect = appearance("EmissiveColor", Variant::Color(crate::materials::MaterialChannels::default().emissive_color))
            )]
            pub fn set_emissive_color(&mut self, color: Color) -> Result<(), WorldError> {
                self.channel("EmissiveColor", |channels| {
                    channels.emissive_color = color.to_array()
                })
            }

            /// How strongly it glows (0 to a million).
            #[api(
                property = "EmissiveStrength", get = emissive_strength, replicate, changed,
                reflect = appearance("EmissiveStrength", Variant::Float(f64::from(crate::materials::MaterialChannels::default().emissive_strength)))
            )]
            pub fn set_emissive_strength(&mut self, strength: f32) -> Result<(), WorldError> {
                let strength = finite("EmissiveStrength", strength)?;
                self.channel("EmissiveStrength", |channels| {
                    channels.emissive_strength = strength
                })
            }
        }
    };
}

channels!(
    MaterialVariantRef,
    MaterialVariantMut,
    MaterialVariantComponent,
    "MaterialVariant",
    family = "material_variant.channels"
);

impl MaterialVariantRef<'_> {
    pub fn base_material(&self) -> Material {
        Material::from_index(self.component.base_material)
    }

    pub fn material_asset(&self) -> String {
        self.component.material_asset.clone()
    }
    pub fn meters_per_tile(&self) -> f32 {
        self.component.metres_per_tile
    }
    pub fn parallax_depth(&self) -> f32 {
        self.component.channels.parallax_depth
    }
    pub fn tiling_break(&self) -> f32 {
        self.component.channels.tiling_break
    }
    pub fn shader(&self) -> Option<Handle<SurfaceShader>> {
        let id = self.component.shader?;
        self.world
            .node(id)
            .map(|_| Handle::new(self.world.scene_id(), id))
    }
    pub fn surface_shader(&self) -> String {
        self.component.surface_shader.clone()
    }
}

#[asterune_macros::api(class = "MaterialVariant", family = "material_variant.look", read = MaterialVariantRef)]
impl MaterialVariantMut<'_> {
    /// The material it varies: parts naming the variant draw as this.
    #[api(
        property = "BaseMaterial", get = base_material, ty = "Enum.Material", replicate, changed,
        reflect = property("BaseMaterial", Variant::Enum(EnumValue {
            enum_name: "Material",
            value: crate::enums::MATERIALS[usize::from(crate::instance::MaterialVariantComponent::default().base_material)].1,
        }))
    )]
    pub fn set_base_material(&mut self, material: Material) -> Result<(), WorldError> {
        self.set("BaseMaterial", material.index(), |variant| {
            &mut variant.base_material
        })
    }

    /// The project material whose pictures it draws with; empty for its
    /// BaseMaterial's built-in pictures.
    #[api(
        property = "MaterialAsset", get = material_asset, replicate, changed,
        reflect = appearance("MaterialAsset", Variant::String(String::new()))
    )]
    pub fn set_material_asset(&mut self, asset: String) -> Result<(), WorldError> {
        self.set("MaterialAsset", asset, |variant| {
            &mut variant.material_asset
        })
    }

    /// How many metres one tile of its maps covers (0 or less: the pack's
    /// own; else at least 0.1).
    #[api(
        property = "MetersPerTile", get = meters_per_tile, replicate, changed,
        reflect = appearance("MetersPerTile", Variant::Float(f64::from(crate::instance::MaterialVariantComponent::default().metres_per_tile)))
    )]
    pub fn set_meters_per_tile(&mut self, metres: f32) -> Result<(), WorldError> {
        let metres = finite("MetersPerTile", metres)?;
        let metres = if metres <= 0.0 { 0.0 } else { metres.max(0.1) };
        self.set("MetersPerTile", metres, |variant| {
            &mut variant.metres_per_tile
        })
    }

    /// How deep its relief looks, in tiles (0 to 4; needs a height map).
    #[api(
        property = "ParallaxDepth", get = parallax_depth, replicate, changed,
        reflect = appearance("ParallaxDepth", Variant::Float(f64::from(crate::materials::MaterialChannels::default().parallax_depth)))
    )]
    pub fn set_parallax_depth(&mut self, depth: f32) -> Result<(), WorldError> {
        let depth = finite("ParallaxDepth", depth)?;
        self.channel("ParallaxDepth", |channels| channels.parallax_depth = depth)
    }

    /// How much its tiles are broken up so repeats don't show, 0 to 1.
    #[api(
        property = "TilingBreak", get = tiling_break, replicate, changed,
        reflect = appearance("TilingBreak", Variant::Float(f64::from(crate::materials::MaterialChannels::default().tiling_break)))
    )]
    pub fn set_tiling_break(&mut self, tiling_break: f32) -> Result<(), WorldError> {
        let tiling_break = finite("TilingBreak", tiling_break)?;
        self.channel("TilingBreak", |channels| {
            channels.tiling_break = tiling_break
        })
    }
}

fn shader_slot(index: i64) -> Result<usize, WorldError> {
    let count = MATERIAL_SHADER_PARAMETERS;
    if !(0..count as i64).contains(&index) {
        return Err(WorldError::Invalid {
            property: "index",
            reason: format!("of a SurfaceShader's parameter is 0 to {}", count - 1),
        });
    }
    Ok(index as usize)
}

#[asterune_macros::api(class = "MaterialVariant", family = "material_variant.shader", read = MaterialVariantRef)]
impl MaterialVariantMut<'_> {
    /// The `SurfaceShader` it runs (or none).
    #[api(
        property = "Shader", get = shader, replicate, changed,
        reflect = appearance("Shader", Variant::Instance(None))
    )]
    pub fn set_shader(&mut self, shader: Option<Handle<SurfaceShader>>) -> Result<(), WorldError> {
        self.set("Shader", shader.map(Handle::id), |variant| {
            &mut variant.shader
        })
    }

    /// WGSL written in place (at most 64 KB), run when the shader names
    /// nothing. Deprecated: a `SurfaceShader` holds it.
    #[api(
        property = "SurfaceShader", get = surface_shader, replicate, changed,
        reflect = deprecated_property("SurfaceShader", Variant::String(String::new()))
            .in_category(PropertyCategory::Appearance)
    )]
    pub fn set_surface_shader(&mut self, source: String) -> Result<(), WorldError> {
        if source.len() > MAX_SHADER_SOURCE {
            return Err(WorldError::Invalid {
                property: "SurfaceShader",
                reason: "is at most 64 KB".into(),
            });
        }
        self.set("SurfaceShader", source, |variant| {
            &mut variant.surface_shader
        })
    }

    /// Sets the parameter its shader reads as `param(index)`.
    #[api(
        method = "SetShaderParameter",
        arg_types = "number, number | boolean | Vector2 | Vector3 | Color | { number }",
        parallel = "SerialOnly", reflect = method("SetShaderParameter")
    )]
    pub fn set_shader_parameter(
        &mut self,
        index: i64,
        value: ShaderParameter,
    ) -> Result<(), WorldError> {
        let index = shader_slot(index)?;
        let id = self.id;
        let Some(variant) = self
            .world
            .instances_mut()
            .component_mut::<MaterialVariantComponent>(id)
        else {
            return Err(super::component_view::wrong(
                self.world,
                id,
                "MaterialVariant",
            ));
        };
        if variant.shader_params.len() <= index {
            variant.shader_params.resize(index + 1, [0.0; 4]);
        }
        variant.shader_params[index] = value.0;
        variant.sanitize_shader();
        self.world
            .instances_mut()
            .notify_changed(id, "ShaderParameters");
        Ok(())
    }
}

#[asterune_macros::api(class = "MaterialVariant", family = "material_variant.shader_state", read = MaterialVariantRef)]
impl MaterialVariantRef<'_> {
    /// Why the WGSL it draws with failed to compile, or nil.
    #[api(
        property = "SurfaceShaderError", read_only, ty = "string?",
        reflect = property("SurfaceShaderError", Variant::String(String::new())).read_only()
    )]
    pub fn surface_shader_error(&self) -> Option<String> {
        let source = self.component.effective_shader(self.world.instances());
        if source.is_empty() {
            return None;
        }
        self.world.shader_reports().compile_result(source).flatten()
    }

    /// What `SetShaderParameter` stored, as it is saved (JSON).
    #[api(
        property = "ShaderParameters", read_only, ty = "string",
        reflect = property("ShaderParameters", Variant::String("[]".into())).saved_read_only()
    )]
    pub fn shader_parameters(&self) -> String {
        serde_json::to_string(&self.component.shader_params).unwrap_or_else(|_| "[]".into())
    }

    /// The parameter its shader reads as `param(index)`, as four numbers.
    #[api(
        method = "GetShaderParameter", returns = "(number, number, number, number)",
        parallel = "ReadParallel", reflect = method("GetShaderParameter")
    )]
    pub fn get_shader_parameter(&self, index: i64) -> Result<(f32, f32, f32, f32), WorldError> {
        let index = shader_slot(index)?;
        let [x, y, z, w] = self
            .component
            .shader_params
            .get(index)
            .copied()
            .unwrap_or([0.0; 4]);
        Ok((x, y, z, w))
    }
}
