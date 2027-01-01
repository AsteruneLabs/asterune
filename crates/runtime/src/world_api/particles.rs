use super::component_view::component_view;
use super::finite;
use super::math::{Color, ColorSequence, NumberRange, NumberSequence, Vec3};
use super::{
    Handle, Instance, ParticleEmitter, ParticleOperator, WorldEdit, WorldError, WorldRead,
};
use crate::instance::ParticleComponent;
use crate::shaders::{MAX_SHADER_SOURCE, PARTICLE_OPERATOR_PARAMETERS};

component_view!(EmitterRef, EmitterMut, ParticleComponent, "ParticleEmitter");

super::engine_enum::engine_enum! {
    NormalId = "NormalId", crate::enums::NORMAL_IDS {
        Right = 0,
        Top = 1,
        Back = 2,
        Left = 3,
        Bottom = 4,
        Front = 5,
    }
}

super::engine_enum::engine_enum! {
    ParticleEmitterPreset = "ParticleEmitterPreset", crate::enums::PARTICLE_EMITTER_PRESETS {
        Custom = 0,
        Fire = 1,
        Smoke = 2,
        Sparkles = 3,
        Explosion = 4,
    }
}

super::engine_enum::engine_enum! {
    ParticleOrientation = "ParticleOrientation", crate::enums::PARTICLE_ORIENTATIONS {
        FacingCamera = 0,
        FacingCameraWorldUp = 1,
        VelocityParallel = 2,
        VelocityPerpendicular = 3,
    }
}

super::engine_enum::engine_enum! {
    ParticleFlipbookLayout = "ParticleFlipbookLayout", crate::enums::PARTICLE_FLIPBOOK_LAYOUTS {
        None = 0,
        Grid2x2 = 1,
        Grid4x4 = 2,
        Grid8x8 = 3,
    }
}

super::engine_enum::engine_enum! {
    ParticleFlipbookMode = "ParticleFlipbookMode", crate::enums::PARTICLE_FLIPBOOK_MODES {
        Loop = 0,
        OneShot = 1,
        PingPong = 2,
        Random = 3,
    }
}

super::engine_enum::engine_enum! {
    ParticleCollisionMode = "ParticleCollisionMode", crate::enums::PARTICLE_COLLISION_MODES {
        Disabled = 0,
        Bounce = 1,
        Die = 2,
        Stick = 3,
    }
}

super::engine_enum::engine_enum! {
    ParticleSubEmitterTrigger = "ParticleSubEmitterTrigger", crate::enums::PARTICLE_SUB_EMITTER_TRIGGERS {
        OnDeath = 0,
        OnCollision = 1,
    }
}

fn at_least_zero(value: f32) -> f32 {
    value.max(0.0)
}

fn stored<E: super::EngineEnum>(value: E) -> u8 {
    value.value() as u8
}

fn item<E: super::EngineEnum>(stored: u8, default: E) -> E {
    E::from_value(u32::from(stored)).unwrap_or(default)
}

impl EmitterRef<'_> {
    pub fn enabled(&self) -> bool {
        self.component.enabled
    }
    pub fn rate(&self) -> f32 {
        self.component.rate
    }
    pub fn lifetime(&self) -> f32 {
        self.component.lifetime
    }
    pub fn speed(&self) -> f32 {
        self.component.speed
    }
    pub fn speed_range(&self) -> NumberRange {
        self.component.speed_range
    }
    pub fn velocity_spread(&self) -> f32 {
        self.component.velocity_spread
    }
    pub fn acceleration(&self) -> Vec3 {
        Vec3::from_array(self.component.acceleration)
    }
    pub fn drag(&self) -> f32 {
        self.component.drag
    }
    pub fn velocity_inheritance(&self) -> f32 {
        self.component.velocity_inheritance
    }
    pub fn emission_direction(&self) -> NormalId {
        item(self.component.emission_direction, NormalId::Top)
    }
    pub fn locked_to_object(&self) -> bool {
        self.component.locked_to_object
    }
    pub fn seed(&self) -> u32 {
        self.component.seed
    }
    pub fn emit_from_surface(&self) -> bool {
        self.component.emit_from_surface
    }

    pub fn color(&self) -> Color {
        Color::from_array(self.component.color)
    }
    pub fn color_sequence(&self) -> ColorSequence {
        self.component.color_sequence.clone()
    }
    pub fn size(&self) -> f32 {
        self.component.size
    }
    pub fn size_sequence(&self) -> NumberSequence {
        self.component.size_sequence.clone()
    }
    pub fn transparency_sequence(&self) -> NumberSequence {
        self.component.transparency_sequence.clone()
    }
    pub fn texture(&self) -> String {
        self.component.texture.clone()
    }
    pub fn mesh(&self) -> String {
        self.component.mesh.as_deref().cloned().unwrap_or_default()
    }
    pub fn light_emission(&self) -> f32 {
        self.component.light_emission
    }
    pub fn light_influence(&self) -> f32 {
        self.component.light_influence
    }
    pub fn brightness(&self) -> f32 {
        self.component.brightness
    }
    pub fn z_offset(&self) -> f32 {
        self.component.z_offset
    }
    pub fn orientation(&self) -> ParticleOrientation {
        item(
            self.component.orientation,
            ParticleOrientation::FacingCamera,
        )
    }
    pub fn preset(&self) -> ParticleEmitterPreset {
        item(self.component.preset, ParticleEmitterPreset::Custom)
    }
    pub fn volumetric_emission(&self) -> f32 {
        self.component.volumetric_emission
    }
    pub fn flipbook_layout(&self) -> ParticleFlipbookLayout {
        item(self.component.flipbook_layout, ParticleFlipbookLayout::None)
    }
    pub fn flipbook_mode(&self) -> ParticleFlipbookMode {
        item(self.component.flipbook_mode, ParticleFlipbookMode::Loop)
    }
    pub fn flipbook_framerate(&self) -> NumberRange {
        self.component.flipbook_framerate
    }
    pub fn flipbook_start_random(&self) -> bool {
        self.component.flipbook_start_random
    }

    pub fn collision_mode(&self) -> ParticleCollisionMode {
        item(
            self.component.collision_mode,
            ParticleCollisionMode::Disabled,
        )
    }
    pub fn bounciness(&self) -> f32 {
        self.component.bounciness
    }
    pub fn collision_friction(&self) -> f32 {
        self.component.collision_friction
    }
    pub fn world_collision(&self) -> bool {
        self.component.world_collision
    }
    pub fn cast_shadow(&self) -> bool {
        self.component.cast_shadow
    }
    pub fn sub_emitter(&self) -> Option<Handle<ParticleEmitter>> {
        let id = self.component.sub_emitter?;
        self.world
            .node(id)
            .map(|_| Handle::new(self.world.scene_id(), id))
    }
    pub fn sub_emitter_trigger(&self) -> ParticleSubEmitterTrigger {
        item(
            self.component.sub_emitter_trigger,
            ParticleSubEmitterTrigger::OnDeath,
        )
    }
    pub fn sub_emitter_count(&self) -> u32 {
        self.component.sub_emitter_count
    }

    pub fn shader(&self) -> Option<Handle<ParticleOperator>> {
        let id = self.component.shader?;
        self.world
            .node(id)
            .map(|_| Handle::new(self.world.scene_id(), id))
    }
    pub fn operator(&self) -> String {
        self.component.operator.clone()
    }
}

#[asterune_macros::api(class = "ParticleEmitter", family = "particle_emitter.emission", read = EmitterRef)]
impl EmitterMut<'_> {
    /// Whether it emits on its own; `Emit` works either way.
    #[api(
        property = "Enabled", get = enabled, replicate, changed,
        reflect = property("Enabled", Variant::Bool(true))
    )]
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.set("Enabled", enabled, |particle| &mut particle.enabled)
    }

    /// Particles emitted a second while it is enabled (at least 0).
    #[api(
        property = "Rate", get = rate, replicate, changed,
        reflect = property("Rate", Variant::Float(20.0))
    )]
    pub fn set_rate(&mut self, rate: f32) -> Result<(), WorldError> {
        self.set("Rate", at_least_zero(rate), |particle| &mut particle.rate)
    }

    /// How long each particle lives, in seconds (at least 0).
    #[api(
        property = "Lifetime", get = lifetime, replicate, changed,
        reflect = property("Lifetime", Variant::Float(2.0))
    )]
    pub fn set_lifetime(&mut self, lifetime: f32) -> Result<(), WorldError> {
        let lifetime = at_least_zero(lifetime);
        self.change("Lifetime", |particle| particle.set_lifetime(lifetime))
    }

    /// How fast particles leave, in metres a second (at least 0): every
    /// particle the same speed.
    #[api(
        property = "Speed", get = speed, replicate, changed,
        reflect = property("Speed", Variant::Float(1.0))
    )]
    pub fn set_speed(&mut self, speed: f32) -> Result<(), WorldError> {
        let speed = at_least_zero(speed);
        self.change("Speed", |particle| particle.set_speed(speed))
    }

    /// The speeds particles leave at, picked at random between its ends;
    /// [`EmitterRef::speed`] becomes its middle.
    #[api(property = "SpeedRange", get = speed_range)]
    pub fn set_speed_range(&mut self, range: NumberRange) -> Result<(), WorldError> {
        self.change("SpeedRange", |particle| {
            particle.speed_range = range;
            particle.speed = (range.min + range.max) * 0.5;
        })
    }

    /// How far from the emission direction particles may leave, in degrees
    /// (at least 0).
    #[api(
        property = "VelocitySpread", get = velocity_spread, replicate, changed,
        reflect = property("VelocitySpread", Variant::Float(0.0))
    )]
    pub fn set_velocity_spread(&mut self, degrees: f32) -> Result<(), WorldError> {
        self.set("VelocitySpread", at_least_zero(degrees), |particle| {
            &mut particle.velocity_spread
        })
    }

    /// The acceleration every particle feels, in metres a second squared.
    #[api(
        property = "Acceleration", get = acceleration, replicate, changed,
        reflect = property("Acceleration", Variant::Vector3([0.0; 3]))
    )]
    pub fn set_acceleration(&mut self, acceleration: Vec3) -> Result<(), WorldError> {
        self.set("Acceleration", acceleration.to_array(), |particle| {
            &mut particle.acceleration
        })
    }

    /// How quickly particles slow down, a fraction of their speed a second
    /// (at least 0).
    #[api(
        property = "Drag", get = drag, replicate, changed,
        reflect = property("Drag", Variant::Float(0.0))
    )]
    pub fn set_drag(&mut self, drag: f32) -> Result<(), WorldError> {
        self.set("Drag", at_least_zero(drag), |particle| &mut particle.drag)
    }

    /// How much of its part's velocity a particle keeps when it is born (at
    /// least 0).
    #[api(
        property = "VelocityInheritance", get = velocity_inheritance, replicate, changed,
        reflect = property("VelocityInheritance", Variant::Float(0.0))
    )]
    pub fn set_velocity_inheritance(&mut self, share: f32) -> Result<(), WorldError> {
        self.set("VelocityInheritance", at_least_zero(share), |particle| {
            &mut particle.velocity_inheritance
        })
    }

    /// The face of its part particles leave from.
    #[api(
        property = "EmissionDirection", get = emission_direction, ty = "Enum.NormalId", replicate, changed,
        reflect = property("EmissionDirection", Variant::Enum(EnumValue { enum_name: "NormalId", value: 1 }))
    )]
    pub fn set_emission_direction(&mut self, face: NormalId) -> Result<(), WorldError> {
        self.set("EmissionDirection", stored(face), |particle| {
            &mut particle.emission_direction
        })
    }

    /// Whether particles move with its part after they are born.
    #[api(
        property = "LockedToObject", get = locked_to_object, replicate, changed,
        reflect = property("LockedToObject", Variant::Bool(false))
    )]
    pub fn set_locked_to_object(&mut self, locked: bool) -> Result<(), WorldError> {
        self.set("LockedToObject", locked, |particle| {
            &mut particle.locked_to_object
        })
    }

    /// Where the particles' random numbers start, so the emitter plays the
    /// same each time it starts or is cleared (0: anywhere). Rounded down,
    /// wrapped into 0..2³².
    #[api(
        property = "Seed", get = seed, replicate, changed,
        reflect = property("Seed", Variant::Int(0))
    )]
    pub fn set_seed(&mut self, seed: f64) -> Result<(), WorldError> {
        if !seed.is_finite() {
            return Err(WorldError::Invalid {
                property: "Seed",
                reason: "must be finite".into(),
            });
        }
        let seed = seed.floor().rem_euclid(4_294_967_296.0) as u32;
        self.set("Seed", seed, |particle| &mut particle.seed)
    }

    /// Whether particles are born on its part's surface, leaving along its
    /// normal (along its Object's Curve, leaving along its up, when it has
    /// one).
    #[api(
        property = "EmitFromSurface", get = emit_from_surface, replicate, changed,
        reflect = property("EmitFromSurface", Variant::Bool(false))
    )]
    pub fn set_emit_from_surface(&mut self, on_surface: bool) -> Result<(), WorldError> {
        self.set("EmitFromSurface", on_surface, |particle| {
            &mut particle.emit_from_surface
        })
    }
}

#[asterune_macros::api(class = "ParticleEmitter", family = "particle_emitter.appearance", read = EmitterRef)]
impl EmitterMut<'_> {
    /// The particles' colour, the same over their life.
    #[api(
        property = "Color", get = color, replicate, changed,
        reflect = appearance("Color", Variant::Color([1.0; 3]))
    )]
    pub fn set_color(&mut self, color: Color) -> Result<(), WorldError> {
        self.change("Color", |particle| particle.set_color(color.to_array()))
    }

    /// The particles' colour over their life; [`EmitterRef::color`] becomes
    /// its first.
    #[api(property = "ColorSequence", get = color_sequence)]
    pub fn set_color_sequence(&mut self, sequence: ColorSequence) -> Result<(), WorldError> {
        self.change("ColorSequence", |particle| {
            particle.color = sequence.first().map_or([1.0; 3], |key| key.value);

            particle.color_sequence = sequence;
        })
    }

    /// The particles' size, in metres (at least 0), the same over their life.
    #[api(
        property = "Size", get = size, replicate, changed,
        reflect = property("Size", Variant::Float(0.25))
    )]
    pub fn set_size(&mut self, size: f32) -> Result<(), WorldError> {
        let size = at_least_zero(size);
        self.change("Size", |particle| particle.set_size(size))
    }

    /// The particles' size over their life; [`EmitterRef::size`] becomes its
    /// first.
    #[api(property = "SizeSequence", get = size_sequence)]
    pub fn set_size_sequence(&mut self, sequence: NumberSequence) -> Result<(), WorldError> {
        self.change("SizeSequence", |particle| {
            particle.size = sequence.first().map_or(1.0, |key| key.value);
            particle.size_sequence = sequence;
        })
    }

    /// How see-through the particles are over their life.
    #[api(property = "TransparencySequence", get = transparency_sequence)]
    pub fn set_transparency_sequence(
        &mut self,
        sequence: NumberSequence,
    ) -> Result<(), WorldError> {
        self.set("TransparencySequence", sequence, |particle| {
            &mut particle.transparency_sequence
        })
    }

    /// The particles' texture (an asset ID).
    #[api(
        property = "Texture", get = texture, ty = "Content", replicate, changed,
        reflect = appearance("Texture", Variant::ContentId("astasset://textures/particles/sparkles_main.dds".into()))
    )]
    pub fn set_texture(&mut self, texture: String) -> Result<(), WorldError> {
        self.set("Texture", texture, |particle| &mut particle.texture)
    }

    /// A mesh asset each particle is (lit and solid, `Texture` over its
    /// UVs, turning as it spins) instead of a flat sprite; empty for
    /// sprites. With GPU particles on they are simulated and instanced on
    /// the GPU (on the CPU where the GPU cannot draw indirectly).
    #[api(
        property = "Mesh", get = mesh, ty = "Content", replicate, changed,
        reflect = appearance("Mesh", Variant::ContentId(String::new()))
    )]
    pub fn set_mesh(&mut self, mesh: String) -> Result<(), WorldError> {
        let mesh = (!mesh.trim().is_empty()).then(|| Box::new(mesh));
        self.set("Mesh", mesh, |particle| &mut particle.mesh)
    }

    /// Whether mesh particles (`Mesh`) cast shadows from the sun and from
    /// point and spot lights. Sprites never do.
    #[api(
        property = "CastShadow", get = cast_shadow, replicate, changed,
        reflect = appearance("CastShadow", Variant::Bool(true))
    )]
    pub fn set_cast_shadow(&mut self, cast: bool) -> Result<(), WorldError> {
        self.set("CastShadow", cast, |particle| &mut particle.cast_shadow)
    }

    /// How much the particles add their light to what is behind them (at
    /// least 0; 1 adds it all).
    #[api(
        property = "LightEmission", get = light_emission, replicate, changed,
        reflect = appearance("LightEmission", Variant::Float(0.0))
    )]
    pub fn set_light_emission(&mut self, emission: f32) -> Result<(), WorldError> {
        self.set("LightEmission", at_least_zero(emission), |particle| {
            &mut particle.light_emission
        })
    }

    /// How much the scene's light colours the particles, 0 to 1.
    #[api(
        property = "LightInfluence", get = light_influence, replicate, changed,
        reflect = appearance("LightInfluence", Variant::Float(1.0))
    )]
    pub fn set_light_influence(&mut self, influence: f32) -> Result<(), WorldError> {
        let influence = finite("LightInfluence", influence)?.clamp(0.0, 1.0);
        self.set("LightInfluence", influence, |particle| {
            &mut particle.light_influence
        })
    }

    /// How bright the particles are drawn (at least 0).
    #[api(
        property = "Brightness", get = brightness, replicate, changed,
        reflect = appearance("Brightness", Variant::Float(1.0))
    )]
    pub fn set_brightness(&mut self, brightness: f32) -> Result<(), WorldError> {
        let brightness = finite("Brightness", brightness)?.max(0.0);
        self.set("Brightness", brightness, |particle| {
            &mut particle.brightness
        })
    }

    /// How far the particles are drawn towards the camera, in metres (at
    /// least 0).
    #[api(
        property = "ZOffset", get = z_offset, replicate, changed,
        reflect = property("ZOffset", Variant::Float(0.0))
    )]
    pub fn set_z_offset(&mut self, offset: f32) -> Result<(), WorldError> {
        self.set("ZOffset", at_least_zero(offset), |particle| {
            &mut particle.z_offset
        })
    }

    /// Which way the particles' sprites face.
    #[api(
        property = "Orientation", get = orientation, ty = "Enum.ParticleOrientation", replicate, changed,
        reflect = appearance("Orientation", Variant::Enum(EnumValue { enum_name: "ParticleOrientation", value: 0 }))
    )]
    pub fn set_orientation(&mut self, orientation: ParticleOrientation) -> Result<(), WorldError> {
        self.set("Orientation", stored(orientation), |particle| {
            &mut particle.orientation
        })
    }

    /// The look the emitter was set up from (a label: its own settings are
    /// what it draws).
    #[api(
        property = "Preset", get = preset, ty = "Enum.ParticleEmitterPreset", replicate, changed,
        reflect = appearance("Preset", Variant::Enum(EnumValue { enum_name: "ParticleEmitterPreset", value: 0 }))
    )]
    pub fn set_preset(&mut self, preset: ParticleEmitterPreset) -> Result<(), WorldError> {
        self.set("Preset", stored(preset), |particle| &mut particle.preset)
    }

    /// How much light the particles give the fog they are in (at least 0).
    #[api(
        property = "VolumetricEmission", get = volumetric_emission, replicate, changed,
        reflect = appearance("VolumetricEmission", Variant::Float(0.0))
    )]
    pub fn set_volumetric_emission(&mut self, emission: f32) -> Result<(), WorldError> {
        let emission = finite("VolumetricEmission", emission)?.max(0.0);
        self.set("VolumetricEmission", emission, |particle| {
            &mut particle.volumetric_emission
        })
    }

    /// How its texture is cut into flipbook frames.
    #[api(
        property = "FlipbookLayout", get = flipbook_layout, ty = "Enum.ParticleFlipbookLayout", replicate, changed,
        reflect = appearance("FlipbookLayout", Variant::Enum(EnumValue { enum_name: "ParticleFlipbookLayout", value: 0 }))
    )]
    pub fn set_flipbook_layout(
        &mut self,
        layout: ParticleFlipbookLayout,
    ) -> Result<(), WorldError> {
        self.set("FlipbookLayout", stored(layout), |particle| {
            &mut particle.flipbook_layout
        })
    }

    /// How each particle steps through the flipbook.
    #[api(
        property = "FlipbookMode", get = flipbook_mode, ty = "Enum.ParticleFlipbookMode", replicate, changed,
        reflect = appearance("FlipbookMode", Variant::Enum(EnumValue { enum_name: "ParticleFlipbookMode", value: 0 }))
    )]
    pub fn set_flipbook_mode(&mut self, mode: ParticleFlipbookMode) -> Result<(), WorldError> {
        self.set("FlipbookMode", stored(mode), |particle| {
            &mut particle.flipbook_mode
        })
    }

    /// The flipbook's frames a second, picked at random between its ends
    /// (each at least 0).
    #[api(
        property = "FlipbookFramerate", get = flipbook_framerate, replicate, changed,
        reflect = appearance("FlipbookFramerate", Variant::NumberRange([1.0, 1.0]))
    )]
    pub fn set_flipbook_framerate(&mut self, framerate: NumberRange) -> Result<(), WorldError> {
        let framerate =
            NumberRange::new(at_least_zero(framerate.min), at_least_zero(framerate.max));
        self.set("FlipbookFramerate", framerate, |particle| {
            &mut particle.flipbook_framerate
        })
    }

    /// Whether each particle starts on a random frame.
    #[api(
        property = "FlipbookStartRandom", get = flipbook_start_random, replicate, changed,
        reflect = appearance("FlipbookStartRandom", Variant::Bool(false))
    )]
    pub fn set_flipbook_start_random(&mut self, random: bool) -> Result<(), WorldError> {
        self.set("FlipbookStartRandom", random, |particle| {
            &mut particle.flipbook_start_random
        })
    }
}

#[asterune_macros::api(class = "ParticleEmitter", family = "particle_emitter.collision", read = EmitterRef)]
impl EmitterMut<'_> {
    /// What particles do when they meet what the camera sees.
    #[api(
        property = "CollisionMode", get = collision_mode, ty = "Enum.ParticleCollisionMode", replicate, changed,
        reflect = property("CollisionMode", Variant::Enum(EnumValue { enum_name: "ParticleCollisionMode", value: 0 }))
    )]
    pub fn set_collision_mode(&mut self, mode: ParticleCollisionMode) -> Result<(), WorldError> {
        self.set("CollisionMode", stored(mode), |particle| {
            &mut particle.collision_mode
        })
    }

    /// How much speed a bouncing particle keeps, 0 to 1.
    #[api(
        property = "Bounciness", get = bounciness, replicate, changed,
        reflect = property("Bounciness", Variant::Float(0.4))

    )]
    pub fn set_bounciness(&mut self, bounciness: f32) -> Result<(), WorldError> {
        let bounciness = finite("Bounciness", bounciness)?.clamp(0.0, 1.0);
        self.set("Bounciness", bounciness, |particle| {
            &mut particle.bounciness
        })
    }

    /// How much a sliding particle slows, 0 to 1.
    #[api(
        property = "CollisionFriction", get = collision_friction, replicate, changed,
        reflect = property("CollisionFriction", Variant::Float(0.2))
    )]
    pub fn set_collision_friction(&mut self, friction: f32) -> Result<(), WorldError> {
        let friction = finite("CollisionFriction", friction)?.clamp(0.0, 1.0);
        self.set("CollisionFriction", friction, |particle| {
            &mut particle.collision_friction
        })
    }

    /// The emitter each particle starts when the trigger happens to it
    /// (another emitter, or none).
    #[api(
        property = "SubEmitter", get = sub_emitter, replicate, changed,
        reflect = property("SubEmitter", Variant::Instance(None))
    )]
    pub fn set_sub_emitter(
        &mut self,
        emitter: Option<Handle<ParticleEmitter>>,
    ) -> Result<(), WorldError> {
        let target = emitter.map(|emitter| emitter.id());
        if target == Some(self.id) {
            return Err(WorldError::Invalid {
                property: "SubEmitter",
                reason: "cannot be the emitter itself".into(),
            });
        }
        self.set("SubEmitter", target, |particle| &mut particle.sub_emitter)
    }

    /// When a particle starts the sub-emitter.
    #[api(
        property = "SubEmitterTrigger", get = sub_emitter_trigger, ty = "Enum.ParticleSubEmitterTrigger", replicate, changed,
        reflect = property("SubEmitterTrigger", Variant::Enum(EnumValue { enum_name: "ParticleSubEmitterTrigger", value: 0 }))
    )]
    pub fn set_sub_emitter_trigger(
        &mut self,
        trigger: ParticleSubEmitterTrigger,
    ) -> Result<(), WorldError> {
        self.set("SubEmitterTrigger", stored(trigger), |particle| {
            &mut particle.sub_emitter_trigger
        })
    }

    /// How many particles the sub-emitter gives each time (rounded, 1 to
    /// 64; 1 when not a number).
    #[api(
        property = "SubEmitterCount", get = sub_emitter_count, replicate, changed,
        reflect = property("SubEmitterCount", Variant::Int(4))
    )]
    pub fn set_sub_emitter_count(&mut self, count: f64) -> Result<(), WorldError> {
        let count = if count.is_finite() {
            count.round().clamp(1.0, 64.0) as u32
        } else {
            1
        };
        self.set("SubEmitterCount", count, |particle| {
            &mut particle.sub_emitter_count
        })
    }

    /// Whether particles collide with the parts around them (boxes and
    /// balls), seen or not, as the collision mode says.
    #[api(
        property = "WorldCollision", get = world_collision, replicate, changed,
        reflect = property("WorldCollision", Variant::Bool(false))
    )]
    pub fn set_world_collision(&mut self, collide: bool) -> Result<(), WorldError> {
        self.set("WorldCollision", collide, |particle| {
            &mut particle.world_collision
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShaderParameter(pub [f32; 4]);

fn operator_slot(index: i64) -> Result<usize, WorldError> {
    let count = PARTICLE_OPERATOR_PARAMETERS;
    if !(0..count as i64).contains(&index) {
        return Err(WorldError::Invalid {
            property: "index",
            reason: format!("of an Operator's parameter is 0 to {}", count - 1),
        });
    }
    Ok(index as usize)
}

#[asterune_macros::api(class = "ParticleEmitter", family = "particle_emitter.operator_state", read = EmitterRef)]
impl EmitterRef<'_> {
    /// Why the WGSL the particles run failed to compile, or nil.
    #[api(
        property = "OperatorError", read_only, ty = "string?",
        reflect = property("OperatorError", Variant::String(String::new())).read_only()
    )]
    pub fn operator_error(&self) -> Option<String> {
        let source = self.component.effective_operator(self.world.instances());
        if source.is_empty() {
            return None;
        }
        self.world.shader_reports().compile_result(source).flatten()
    }

    /// What `SetOperatorParameter` stored, as it is saved (JSON).
    #[api(
        property = "OperatorParameters", read_only, ty = "string",
        reflect = property("OperatorParameters", Variant::String("[]".into())).saved_read_only()
    )]
    pub fn operator_parameters(&self) -> String {
        serde_json::to_string(&self.component.operator_params).unwrap_or_else(|_| "[]".into())
    }

    /// The parameter the operator reads as `param(index)` (index 0 to 15),
    /// as four numbers.
    #[api(
        method = "GetOperatorParameter", returns = "(number, number, number, number)",
        parallel = "ReadParallel", reflect = method("GetOperatorParameter")
    )]
    pub fn get_operator_parameter(&self, index: i64) -> Result<(f32, f32, f32, f32), WorldError> {
        let index = operator_slot(index)?;
        let [x, y, z, w] = self
            .component
            .operator_params
            .get(index)
            .copied()
            .unwrap_or([0.0; 4]);
        Ok((x, y, z, w))
    }
}

#[asterune_macros::api(class = "ParticleEmitter", family = "particle_emitter.operator", read = EmitterRef)]
impl EmitterMut<'_> {
    /// The `ParticleOperator` run on every particle each step (or none).
    #[api(
        property = "Shader", get = shader, replicate, changed,
        reflect = property("Shader", Variant::Instance(None))
    )]
    pub fn set_shader(
        &mut self,
        operator: Option<Handle<ParticleOperator>>,
    ) -> Result<(), WorldError> {
        self.set(
            "Shader",
            operator.map(|operator| operator.id()),
            |particle| &mut particle.shader,
        )
    }

    /// WGSL written in place (at most 64 KB), run when the shader names
    /// nothing. Deprecated: a `ParticleOperator` holds it.
    #[api(
        property = "Operator", get = operator, replicate, changed,
        reflect = deprecated_property("Operator", Variant::String(String::new()))
    )]
    pub fn set_operator(&mut self, source: String) -> Result<(), WorldError> {
        if source.len() > MAX_SHADER_SOURCE {
            return Err(WorldError::Invalid {
                property: "Operator",
                reason: "is at most 64 KB".into(),
            });
        }
        self.set("Operator", source, |particle| &mut particle.operator)
    }

    /// Sets the parameter the operator reads as `param(index)` (index 0 to
    /// 15).
    #[api(
        method = "SetOperatorParameter",
        arg_types = "number, number | boolean | Vector2 | Vector3 | Color | { number }",
        parallel = "SerialOnly", reflect = method("SetOperatorParameter")
    )]
    pub fn set_operator_parameter(
        &mut self,
        index: i64,
        value: ShaderParameter,
    ) -> Result<(), WorldError> {
        let index = operator_slot(index)?;
        self.change("OperatorParameters", |particle| {
            if particle.operator_params.len() <= index {
                particle.operator_params.resize(index + 1, [0.0; 4]);
            }
            particle.operator_params[index] = value.0;
        })
    }
}

impl EmitterMut<'_> {
    fn change(
        &mut self,
        member: &'static str,
        change: impl FnOnce(&mut ParticleComponent),
    ) -> Result<(), WorldError> {
        let id = self.id;
        let Some(component) = self
            .world
            .instances_mut()
            .component_mut::<ParticleComponent>(id)
        else {
            return Err(super::component_view::wrong(
                self.world,
                id,
                "ParticleEmitter",
            ));
        };
        change(component);
        self.world.instances_mut().notify_changed(id, member);
        Ok(())
    }
}

#[asterune_macros::api(class = "ParticleEmitter", family = "particle_emitter.bursts", read = EmitterRef)]
impl EmitterMut<'_> {
    /// Emits `particleCount` particles at once (16 when none is given; a
    /// count is rounded and kept between 0 and 100,000), enabled or not.
    #[api(
        method = "Emit", args = "particleCount", arg_types = "number?", returns = "",
        parallel = "SerialOnly", reflect = method("Emit")
    )]
    pub fn emit(&mut self, count: Option<f64>) -> Result<(), WorldError> {
        let count = count.unwrap_or(16.0);
        let count = if count.is_finite() {
            count.round().clamp(0.0, 100_000.0) as u32
        } else {
            0
        };
        self.change("Emit", |particle| {
            particle.emit_request = particle.emit_request.wrapping_add(count);
        })
    }

    /// Removes every particle it has alive.
    #[api(method = "Clear", returns = "", parallel = "SerialOnly", reflect = method("Clear"))]
    pub fn clear(&mut self) -> Result<(), WorldError> {
        self.change("Clear", |particle| {
            particle.clear_request = particle.clear_request.wrapping_add(1);
        })
    }
}

impl WorldRead<'_> {
    pub fn emitter(&self, emitter: Handle<Instance>) -> Result<EmitterRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, emitter)?;
        EmitterRef::of(self.world, id)
    }
}

impl WorldEdit<'_> {
    pub fn emitter_mut(&mut self, emitter: Handle<Instance>) -> Result<EmitterMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, emitter)?;
        EmitterRef::of(self.world, id)?;
        Ok(EmitterMut::unchecked(self.world, id))
    }
}
