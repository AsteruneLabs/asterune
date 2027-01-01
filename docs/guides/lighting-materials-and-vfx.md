# Lighting, materials, and visual effects

Asterune controls scene lighting and post-processing through `Environment`, spatial `Volume` overrides, `LightingScenario` groups, real-time light instances, PBR `MaterialVariant` assets, custom WGSL `SurfaceShader`s, decals, and particle/ribbon effects.

For precomputed indirect lighting and reflections, see [Baked lighting](baked-lighting.md). For overriding built-in render shaders or writing Rust render passes, see [Customizing the renderer](rendering.md).

## `Environment`, sky, and post-processing

A scene's global lighting lives on its `Environment` instance (`world.Environment`).

### Core lighting properties

| Category | Properties |
| --- | --- |
| Sun and time | `ClockTime` (`0`–`24`), `GeographicLatitude`, `Brightness`, `GlobalShadows`, `ShadowColor`, `ShadowSoftness`, methods `GetSunDirection()` and `GetMoonDirection()` |
| Ambient and IBL | `Ambient`, `AmbientBrightness`, `OutdoorAmbient`, `ColorShift_Top`, `ColorShift_Bottom`, `EnvironmentDiffuseScale`, `EnvironmentSpecularScale`, method `GetIndirectLight(pos, normal?)` |
| Exposure and tone | `ExposureMode`, `ExposureCompensation`, `MinExposure`, `MaxExposure`, `AdaptationSpeed`, `Tonemapper`, `Style` (`Enum.LightingStyle`), `Outlines` |
| Distance fog | `FogColor`, `FogStart`, `FogEnd` |

### Sky, weather, and post-processing components

Attach components to `world.Environment` (or to an `Object` with a `Volume` component for local regions, or to a `Camera` for per-view overrides):

- **Sky and atmosphere**: `Sky` (procedural sky, 6-sided cubemap, or `SkyboxHdr` equirectangular HDR with `SkyboxBrightness`, `SkyboxRotation`, `SunAngularSize`, `MoonPhase`, `StarCount`, `TwilightGlow`), `Atmosphere`, `Clouds`, `Fog` (including volumetric scattering and noise), `Wetness`, and `Snow`.
- **Post-processing**: `Bloom`, `Blur`, `ColorCorrection`, `ColorGrading` (color wheels, temperature/tint, and `.cube` LUT or LUT strip via `LookupTable`), `DepthOfField`, `SunRays`, `Vignette`, `ChromaticAberration`, `LensDistortion`, `FilmGrain`, `MotionBlur`, `LocalExposure`, `GlobalIllumination`, and `LensFlare`.
- **Spatial overrides**: Attach `FogVolume` to an `Object` for localized fog, or attach `Volume` (`Shape`, `Priority`, `BlendDistance`, `Weight`, `Global`, `Reverb`) plus `Atmosphere` and post-processing components to blend look and reverb smoothly as the camera enters a zone.

See [Composition → Environments, Volumes, and Cameras](composition.md#environments-volumes-and-cameras) for blending rules and complete field lists for each component.

## Real-time lights

Parent light instances under an `Object` to inherit its world frame:

- **`PointLight`**: Omnidirectional point light.
- **`SpotLight`**: Cone light with inner/outer angle falloff.
- **`SurfaceLight`**: Rectangular emitter mounted on a face of its parent `Object`.
- **`AreaLight`**: Standalone rectangular emitter with `Width`, `Height`, and `TwoSided`.

Shared light controls include `Brightness`, `Color`, `Temperature` (Kelvin), `Range`, `Shadows`, `ContactShadows`, `SourceRadius`, `IesProfile` (`.ies` photometric distribution), `Texture` (light cookie), `Volumetric`, `VolumetricIntensity`, and `RenderLayer` (see [Render layers](render-layers.md)).

Group toggleable lights under a `LightingScenario` (`Enabled`, `Brightness`, `FadeTime`) to fade both direct lighting and baked bounce lighting together at runtime (see [Baked lighting → Lighting scenarios](baked-lighting.md#lighting-scenarios)).

## Runtime graphics settings

Adjust player graphics settings from scripts through the `Graphics` service (`game:GetService("Graphics")`):

- Properties: `QualityLevel` (`Enum.GraphicsQuality`), `AntiAliasing`, `Upscaler`, `RenderScale`, `VSync`, `VSyncMode`, `FrameCap`, `MsaaSamples`, `Shadows`, `AmbientOcclusion`, `GlobalIllumination`, `IndirectLight`, `VolumetricFog`, and `Glow`.
- Methods: `GetSettings()`, `SetSetting(name, value)`, and `GetAdapterInfo()`.

## Materials and `SurfaceShader`

Every `Renderable` `Object` selects a built-in `Enum.Material` (or a custom `MaterialVariant` under `Materials`). Query the built-in material library through the `Materials` service (`Count`, `HasPictures`, `GetCredits`).

### `MaterialVariant`

Create a `MaterialVariant` to tune PBR parameters or assign custom textures (`ColorMap`, `NormalMap`, `RoughnessMap`, `MetalnessMap`, `OcclusionMap`, `EmissiveMask`, including outputs from [Texture graphs](editor-tools.md#texture-graphs)):

- **Tiling**: `BaseMaterial`, `MaterialAsset`, `MetersPerTile`, `TilingBreak`.
- **PBR surface**: `Roughness`, `DiffuseRoughness`, `Metalness`, `SpecularTint`, `IOR`, `Clearcoat`, `ClearcoatRoughness`, `Sheen`, `SheenColor`, `SheenRoughness`, `Anisotropy`, `AnisotropyDirection`, `Subsurface`, `SubsurfaceColor`, `Transmission`, `Thickness`, `ParallaxDepth`, `EmissiveColor`, `EmissiveStrength`.

### Custom `SurfaceShader`

Create a `SurfaceShader` instance (for example, under `Materials/Shaders`) with WGSL in `Source` implementing `fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput`, and point `MaterialVariant.Shader` at it so multiple variants can share one shader with distinct parameters:

```wgsl
fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {
	var out = base;
	let pulse = 0.5 + 0.5 * sin(input.time * 3.0);
	out.emissive = vec3<f32>(0.1, 0.6, 1.0) * pulse * input.params[0];
	return out;
}
```

Check `shader.Compiled` and `shader.CompileError` (or `variant.SurfaceShaderError`), and set per-variant parameters at runtime with `variant:SetShaderParameter(index, value)` and `variant:GetShaderParameter(index)`.

## Decals and highlights

- **`Decal`**: Projects a texture onto one face of its parent `Object`.
- **`DecalProjector` component**: Projects a deferred decal box onto any surfaces inside its host `Object`'s bounds (supports color, normal, roughness, and fade angle).
- **`Highlight` component**: Draws an outline and optional fill over an `Object` and its descendants for selection, objectives, or X-ray indicators.

## Particles, beams, and trails

### `ParticleEmitter`

Parent a `ParticleEmitter` under an `Object` (or insert a preset recipe: Fire, Smoke, Sparkles, or Dust). Call `emitter:Emit(count)` for bursts or `emitter:Clear()` to reset live particles.

Key capabilities:

- **Curves and motion**: `Rate`, `Lifetime`, `Speed`, `SpeedRange`, `SizeSequence`, `ColorSequence`, `TransparencySequence`, `Acceleration`, `Drag`, `VelocitySpread`, `VelocityInheritance`, `LockedToObject`, `EmissionDirection`, `EmitFromSurface`, `Orientation`, `Seed`.
- **Lighting and shadows**: `LightEmission`, `LightInfluence`, `Brightness`, `CastShadow`, `VolumetricEmission`.
- **Mesh particles**: Set `Mesh` to emit 3D meshes instead of billboards (see [Customizing the renderer → Mesh particles](rendering.md#mesh-particles)).
- **Flipbooks**: Animate sprite sheets via `FlipbookLayout`, `FlipbookMode`, `FlipbookFramerate`, and `FlipbookStartRandom`.
- **Collisions and attractors**: Enable `WorldCollision` (`CollisionMode`, `Bounciness`, `CollisionFriction`), and place `ParticleAttractor` components on scene `Object`s to pull or repel nearby particles.
- **Sub-emitters**: Spawn secondary bursts by assigning `SubEmitter`, `SubEmitterCount`, and `SubEmitterTrigger` (`OnDeath` or `OnCollision`).
- **Custom GPU `ParticleOperator`**: Point `ParticleEmitter.Shader` to a `ParticleOperator` instance whose WGSL `Source` defines `fn operate(particle: ParticleState) -> ParticleState`, and drive its parameters with `SetOperatorParameter(index, value)` / `GetOperatorParameter(index)`.

### `Beam` and `Trail`

- **`Beam`**: Renders a textured ribbon between `Attachment0` and `Attachment1` (with `CurveSize0`, `CurveSize1`, `Width0`, `Width1`, `Segments`, `FaceCamera`, `ColorSequence`, `TransparencySequence`, `Texture`, `TextureMode`, `TextureLength`, `TextureSpeed`, `LightEmission`, `LightInfluence`, `ZOffset`) or along a `Curve` via `Beam.Curve`.
- **`Trail`**: Renders a motion ribbon behind two moving attachments (`Attachment0`, `Attachment1`) with `Lifetime`, `MinLength`, `MaxLength`, `WidthScale`, `ColorSequence`, `TransparencySequence`, `Texture`, and `FaceCamera`.
