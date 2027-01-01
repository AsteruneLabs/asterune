use super::WorldError;
use super::component_view::component_view;
use super::finite;
use crate::instance::{ClassId, InstanceComponent, InstanceId, SoundEffectComponent};
use crate::world::World;

component_view!(
    SoundEffectRef,
    SoundEffectMut,
    SoundEffectComponent,
    "SoundEffect",
    sound_effect,
    sound_effect_mut
);

impl SoundEffectRef<'_> {
    pub fn enabled(&self) -> bool {
        self.component.enabled
    }
    pub fn priority(&self) -> f64 {
        f64::from(self.component.priority)
    }
}

#[asterune_macros::api(class = "SoundEffect", family = "sound_effect.base", read = SoundEffectRef)]
impl SoundEffectMut<'_> {
    /// Whether it is applied.
    #[api(
        property = "Enabled", get = enabled, replicate, changed,
        reflect = property("Enabled", Variant::Bool(true))
    )]
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.set("Enabled", enabled, |effect| &mut effect.enabled)
    }

    /// Its place in the chain of effects on a sound (lower runs first;
    /// rounded toward zero into 32 bits).
    #[api(
        property = "Priority", get = priority, replicate, changed,
        reflect = property("Priority", Variant::Int(0))
    )]
    pub fn set_priority(&mut self, priority: f64) -> Result<(), WorldError> {
        if !priority.is_finite() {
            return Err(WorldError::Invalid {
                property: "Priority",
                reason: "must be a number".into(),
            });
        }
        let priority = priority.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
        self.set("Priority", priority, |effect| &mut effect.priority)
    }
}

macro_rules! sound_effect {
    (
        $read:ident, $write:ident, $class:literal, $id:ident, family = $family:literal,
        $( $name:literal $doc:literal $field:ident / $setter:ident = $default:expr; )*
    ) => {
        #[doc = "Read-only access to a sound effect."]
        pub struct $read<'w> {
            effect: &'w SoundEffectComponent,
        }

        impl<'w> $read<'w> {
            #[doc(hidden)]
            pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
                match world.node(id) {
                    Some(node) if node.class == ClassId::$id => match &node.component {
                        InstanceComponent::SoundEffect(effect) => Ok(Self { effect }),
                        _ => Err(super::component_view::wrong(world, id, $class)),
                    },
                    _ => Err(super::component_view::wrong(world, id, $class)),
                }
            }

            $(
                #[doc = $doc]
                pub fn $field(&self) -> f32 {
                    self.effect.$field
                }
            )*
        }

        #[doc = "Mutable access to a sound effect. Setters record changes in the journal."]
        pub struct $write<'w> {
            world: &'w mut World,
            id: InstanceId,
        }

        impl<'w> $write<'w> {
            #[doc(hidden)]
            pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
                Self { world, id }
            }
        }

        #[asterune_macros::api(class = $class, family = $family, read = $read)]
        impl $write<'_> {
            $(
                #[doc = $doc]
                #[api(
                    property = $name, get = $field, replicate, changed,
                    reflect = property($name, Variant::Float($default))
                )]
                pub fn $setter(&mut self, value: f32) -> Result<(), WorldError> {
                    let value = finite($name, value)?;
                    let id = self.id;
                    $read::of(self.world, id)?;
                    let Some(InstanceComponent::SoundEffect(effect)) =
                        self.world.node_mut(id).map(|node| &mut node.component)
                    else {
                        unreachable!("checked above");
                    };
                    if effect.$field != value {
                        effect.$field = value;
                        self.world.instances_mut().notify_changed(id, $name);
                    }
                    Ok(())
                }
            )*
        }
    };
}

sound_effect!(
    ChorusSoundEffectRef, ChorusSoundEffectMut, "ChorusSoundEffect", ChorusSoundEffect,
    family = "chorus_sound_effect.shape",
    "Depth" "How far the copies' pitch wanders, 0 to 1." depth / set_depth = 0.5;
    "Rate" "How fast the copies' pitch wanders, in hertz." rate / set_rate = 0.5;
    "Mix" "How much of the chorus is heard against the dry sound, 0 to 1." mix / set_mix = 0.5;
);

sound_effect!(
    FlangeSoundEffectRef, FlangeSoundEffectMut, "FlangeSoundEffect", FlangeSoundEffect,
    family = "flange_sound_effect.shape",
    "Depth" "How far the delay sweeps, 0 to 1." depth / set_depth = 1.0;
    "Rate" "How fast the delay sweeps, in hertz." rate / set_rate = 1.0;
    "Mix" "How much of the flange is heard against the dry sound, 0 to 1." mix / set_mix = 0.5;
);

sound_effect!(
    EchoSoundEffectRef, EchoSoundEffectMut, "EchoSoundEffect", EchoSoundEffect,
    family = "echo_sound_effect.shape",
    "Delay" "How long before each echo, in seconds." delay / set_delay = 1.0;
    "Decay" "How much quieter each echo is than the last, 0 to 1." decay / set_decay = 0.5;
    "DryLevel" "How loud the dry sound is, in decibels." dry_level / set_dry_level = 0.0;
    "WetLevel" "How loud the echoes are, in decibels." wet_level / set_wet_level = 0.0;
    "Feedback" "How much of each echo feeds the next, 0 to 1." feedback / set_feedback = 0.5;
);

sound_effect!(
    EqualizerSoundEffectRef, EqualizerSoundEffectMut, "EqualizerSoundEffect", EqualizerSoundEffect,
    family = "equalizer_sound_effect.bands",
    "LowGain" "How much the low band is raised, in decibels." low_gain / set_low_gain = 0.0;
    "MidGain" "How much the middle band is raised, in decibels." mid_gain / set_mid_gain = 0.0;
    "HighGain" "How much the high band is raised, in decibels." high_gain / set_high_gain = 0.0;
    "LowFrequency" "Where the low band ends, in hertz." low_frequency / set_low_frequency = 400.0;
    "MidFrequency" "Where the middle band is centred, in hertz." mid_frequency / set_mid_frequency = 1000.0;
    "HighFrequency" "Where the high band starts, in hertz." high_frequency / set_high_frequency = 4000.0;
);

sound_effect!(
    PitchShiftSoundEffectRef, PitchShiftSoundEffectMut, "PitchShiftSoundEffect", PitchShiftSoundEffect,
    family = "pitch_shift_sound_effect.shape",
    "Octave" "How far the pitch is shifted: 2 is an octave up, 0.5 one down." octave / set_octave = 1.0;
);

sound_effect!(
    TremoloSoundEffectRef, TremoloSoundEffectMut, "TremoloSoundEffect", TremoloSoundEffect,
    family = "tremolo_sound_effect.shape",
    "Depth" "How deep the volume swings, 0 to 1." depth / set_depth = 0.5;
    "Duty" "How much of each swing is loud, 0 to 1." duty / set_duty = 0.5;
    "Frequency" "How fast the volume swings, in hertz." frequency / set_frequency = 5.0;
);

sound_effect!(
    DistortionSoundEffectRef, DistortionSoundEffectMut, "DistortionSoundEffect", DistortionSoundEffect,
    family = "distortion_sound_effect.shape",
    "Drive" "How hard the sound is driven into distortion, 0 to 1." drive / set_drive = 0.5;
    "Tone" "How bright the distortion is, 0 to 1." tone / set_tone = 0.5;
    "Mix" "How much of the distortion is heard against the dry sound, 0 to 1." mix / set_mix = 0.5;
);

sound_effect!(
    CompressorSoundEffectRef, CompressorSoundEffectMut, "CompressorSoundEffect", CompressorSoundEffect,
    family = "compressor_sound_effect.shape",
    "Threshold" "How loud the sound must be to be compressed, in decibels." threshold / set_threshold = -20.0;
    "Ratio" "How much the sound over the threshold is reduced." ratio / set_ratio = 2.0;
    "Attack" "How fast compression starts, in seconds." attack / set_attack = 0.1;
    "Release" "How fast compression lets go, in seconds." release / set_release = 0.1;
    "GainMakeup" "How much the compressed sound is raised again, in decibels." gain_makeup / set_gain_makeup = 0.0;
);
