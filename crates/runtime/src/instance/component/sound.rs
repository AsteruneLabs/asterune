use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::audio::{PcmSamples, StreamRef};
use crate::instance::InstanceId;

#[derive(Clone, Debug, PartialEq)]
pub struct AudioComponent {
    pub doppler_scale: f32,
    pub distance_factor: f32,
    pub rolloff_scale: f32,
    pub ambient_reverb: u8,
    pub respect_filtering_enabled: bool,
    pub master_volume: f32,
    pub listener: Option<InstanceId>,
    pub audio_time: f64,
}

impl Default for AudioComponent {
    fn default() -> Self {
        Self {
            doppler_scale: 1.0,
            distance_factor: 1.0,
            rolloff_scale: 1.0,
            ambient_reverb: 0,
            respect_filtering_enabled: true,
            master_volume: 1.0,
            listener: None,
            audio_time: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundComponent {
    pub sound_id: String,
    pub volume: f32,
    pub pitch: f32,
    pub looped: bool,
    pub is_playing: bool,
    pub time_position: f32,
    pub sound_length: f32,
    pub play_count: u32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub rolloff_mode: u8,
    pub sound_group: Option<InstanceId>,
    pub play_on_remove: bool,
    #[serde(skip)]
    pub transient: bool,
    pub playback_generation: u64,
    pub pause_generation: u64,
    pub stop_generation: u64,
    #[serde(skip)]
    pub pcm: Option<Arc<PcmSamples>>,
    #[serde(skip)]
    pub stream: Option<StreamRef>,
    #[serde(skip)]
    pub play_at: Option<f64>,
    #[serde(skip)]
    pub loops: u32,
    #[serde(skip)]
    pub asset_cache: AssetCache,
}

#[derive(Clone, Debug, Default)]
pub struct AssetCache(Option<Arc<str>>);

impl PartialEq for AssetCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl SoundComponent {
    pub fn asset_shared(&mut self) -> Arc<str> {
        match &self.asset_cache.0 {
            Some(cached) if **cached == *self.sound_id => cached.clone(),
            _ => {
                let shared: Arc<str> = Arc::from(self.sound_id.as_str());
                self.asset_cache = AssetCache(Some(shared.clone()));
                shared
            }
        }
    }
}

impl Default for SoundComponent {
    fn default() -> Self {
        Self {
            sound_id: String::new(),
            volume: 0.5,
            pitch: 1.0,
            looped: false,
            is_playing: false,
            time_position: 0.0,
            sound_length: 0.0,
            play_count: 0,
            min_distance: 3.0,
            max_distance: 28.0,
            play_on_remove: false,
            transient: false,
            rolloff_mode: 0,
            sound_group: None,
            playback_generation: 0,
            pause_generation: 0,
            stop_generation: 0,
            pcm: None,
            stream: None,
            play_at: None,
            loops: 0,
            asset_cache: AssetCache::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoundGroupComponent {
    pub volume: f32,
    pub send_to: Option<InstanceId>,
    pub send_level: f32,
    pub ducked_by: Option<InstanceId>,
    pub duck_amount: f32,
    pub duck_attack: f32,
    pub duck_release: f32,
}

impl Default for SoundGroupComponent {
    fn default() -> Self {
        Self {
            volume: 1.0,
            send_to: None,
            send_level: 0.5,
            ducked_by: None,
            duck_amount: 0.5,
            duck_attack: 0.05,
            duck_release: 0.4,
        }
    }
}

impl SoundEffectComponent {
    pub fn for_class(class: super::super::ClassId) -> Option<Self> {
        use super::super::ClassId;
        let mut effect = Self::default();
        match class {
            ClassId::ChorusSoundEffect => {
                effect.depth = 0.5;
                effect.rate = 0.5;
                effect.mix = 0.5;
            }
            ClassId::EchoSoundEffect => {
                effect.delay = 1.0;
                effect.decay = 0.5;
                effect.feedback = 0.5;
            }
            ClassId::EqualizerSoundEffect => {
                effect.low_frequency = 400.0;
                effect.mid_frequency = 1000.0;
                effect.high_frequency = 4000.0;
            }
            ClassId::FlangeSoundEffect => {
                effect.depth = 1.0;
                effect.rate = 1.0;
                effect.mix = 0.5;
            }
            ClassId::PitchShiftSoundEffect => {
                effect.octave = 1.0;
            }
            ClassId::TremoloSoundEffect => {
                effect.depth = 0.5;
                effect.duty = 0.5;
                effect.frequency = 5.0;
            }
            ClassId::DistortionSoundEffect => {
                effect.drive = 0.5;
                effect.tone = 0.5;
                effect.mix = 0.5;
            }
            ClassId::CompressorSoundEffect => {
                effect.threshold = -20.0;
                effect.ratio = 2.0;
                effect.attack = 0.1;
                effect.release = 0.1;
            }
            _ => return None,
        }
        Some(effect)
    }
}

impl Default for SoundEffectComponent {
    fn default() -> Self {
        Self {
            enabled: true,
            priority: 0,
            depth: 0.0,
            rate: 0.0,
            mix: 0.0,
            delay: 0.0,
            decay: 0.0,
            dry_level: 0.0,
            wet_level: 0.0,
            feedback: 0.0,
            low_gain: 0.0,
            mid_gain: 0.0,
            high_gain: 0.0,
            low_frequency: 0.0,
            mid_frequency: 0.0,
            high_frequency: 0.0,
            octave: 1.0,
            duty: 0.0,
            frequency: 0.0,
            drive: 0.0,
            tone: 0.0,
            threshold: 0.0,
            ratio: 1.0,
            attack: 0.0,
            release: 0.0,
            gain_makeup: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundEffectComponent {
    pub enabled: bool,
    pub priority: i32,
    pub depth: f32,
    pub rate: f32,
    pub mix: f32,
    pub delay: f32,
    pub decay: f32,
    pub dry_level: f32,
    pub wet_level: f32,
    pub feedback: f32,
    pub low_gain: f32,
    pub mid_gain: f32,
    pub high_gain: f32,
    pub low_frequency: f32,
    pub mid_frequency: f32,
    pub high_frequency: f32,
    pub octave: f32,
    pub duty: f32,
    pub frequency: f32,
    pub drive: f32,
    pub tone: f32,
    pub threshold: f32,
    pub ratio: f32,
    pub attack: f32,
    pub release: f32,
    pub gain_makeup: f32,
}
