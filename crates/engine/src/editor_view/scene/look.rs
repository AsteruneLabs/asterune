use super::*;
use asterune_game_core::Lighting;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorLook {
    pub studio: bool,
    pub sun_azimuth: f32,
    /// Degrees above the horizon.
    pub sun_elevation: f32,
    pub hdr: String,
}

impl Default for EditorLook {
    fn default() -> Self {
        Self {
            studio: false,
            sun_azimuth: 135.0,
            sun_elevation: 50.0,
            hdr: String::new(),
        }
    }
}

impl EditorLook {
    pub fn sane(self) -> Self {
        let finite = |value: f32, fallback: f32| if value.is_finite() { value } else { fallback };
        Self {
            sun_azimuth: finite(self.sun_azimuth, 135.0).rem_euclid(360.0),
            sun_elevation: finite(self.sun_elevation, 50.0).clamp(1.0, 89.0),
            hdr: self.hdr.trim().to_owned(),
            ..self
        }
    }

    pub fn sun(&self) -> Vec3 {
        let (azimuth, elevation) = (
            self.sun_azimuth.to_radians(),
            self.sun_elevation.to_radians(),
        );
        Vec3::new(
            azimuth.sin() * elevation.cos(),
            elevation.sin(),
            -azimuth.cos() * elevation.cos(),
        )
    }

    pub fn lighting(&self, scene: &Lighting) -> Lighting {
        let (clock_time, geographic_latitude) = clock_for(self.sun());
        Lighting {
            brightness: 3.0,
            ambient: [0.35; 3],
            outdoor_ambient: [0.45; 3],
            fog_start: 0.0,
            fog_end: 100_000.0,
            clock_time,
            geographic_latitude,
            global_shadows: true,
            color_shift_top: [0.0; 3],
            color_shift_bottom: [0.0; 3],
            exposure_compensation: 0.0,
            style: asterune_game_core::enums::LIGHTING_STYLE_REALISTIC,
            shadow_softness: 0.3,
            environment_diffuse_scale: 1.0,
            environment_specular_scale: 1.0,
            exposure_mode: 0,
            ambient_brightness: 1.0,
            ..*scene
        }
    }
}

pub fn clock_for(sun: Vec3) -> (f32, f32) {
    let sun = sun.normalize_or(Vec3::Y);
    let hour = sun.x.clamp(-1.0, 1.0).asin();
    let latitude = sun.z.atan2(sun.y).to_degrees();
    (12.0 + hour * 24.0 / std::f32::consts::TAU, latitude)
}

impl EditorScene {
    pub fn editor_look(&self) -> &EditorLook {
        &self.look
    }

    pub fn set_editor_look(&mut self, look: EditorLook) {
        let look = look.sane();
        if look == self.look {
            return;
        }
        self.look = look;
        self.apply_look();
        self.sky.borrow_mut().take();
    }

    pub(super) fn apply_look(&mut self) {
        if self.look.studio {
            self.lighting = self.look.lighting(&self.scene_lighting);
            self.environment = EnvironmentUniforms::default();
        } else {
            self.lighting = self.scene_lighting;
            self.environment = self.scene_environment;
        }
    }

    pub(super) fn look_sky(&self) -> Option<asterune_game_protocol::SkySnapshot> {
        if !self.look.studio {
            return self.world.as_ref().and_then(World::sky_snapshot);
        }
        if self.look.hdr.is_empty() {
            return None;
        }
        let sky = asterune_game_core::instance::SkyComponent::default();
        Some(asterune_game_protocol::SkySnapshot {
            id: self.world.as_ref()?.world_root_id(),
            name: "Studio".to_owned(),
            skybox_bk: String::new(),
            skybox_dn: String::new(),
            skybox_ft: String::new(),
            skybox_lf: String::new(),
            skybox_rt: String::new(),
            skybox_up: String::new(),
            star_count: 0,
            celestial_bodies_shown: true,
            sun_angular_size: sky.sun_angular_size,
            moon_angular_size: sky.moon_angular_size,
            moon_phase: sky.moon_phase,
            sky_brightness: sky.sky_brightness,
            twilight_glow: sky.twilight_glow,
            skybox_hdr: self.look.hdr.clone(),
            skybox_brightness: 1.0,
            skybox_rotation: 0.0,
            high_clouds: String::new(),
        })
    }
}
