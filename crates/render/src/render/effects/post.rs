use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostProcess {
    pub blur: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub tint: Vec3,
    pub saturation: f32,
    pub bloom_threshold: f32,
    pub bloom_size: f32,
    pub bloom_intensity: f32,
    pub rays_intensity: f32,
    pub rays_spread: f32,
    pub sun_uv: glam::Vec2,
    pub sun_visible: f32,
    pub bloom_energy_conserving: bool,
    pub glow_halo: f32,
    pub glow_halo_size: f32,
    pub grade_shadows: Vec3,
    pub grade_midtones: Vec3,
    pub grade_highlights: Vec3,
    pub white_balance: [f32; 2],
    pub lut_strength: f32,
    pub vignette: [f32; 3],
    pub vignette_color: Vec3,
    pub chromatic_aberration: f32,
    pub distortion: f32,
    pub distortion_zoom: f32,
    pub grain: f32,
    pub grain_size: f32,
    pub motion_blur: f32,
    pub lens_flare: [f32; 4],
    pub lens_flare_color: Vec3,
}

impl PostProcess {
    pub(crate) fn wants_lens_flare(&self) -> bool {
        self.lens_flare[0] > 0.0
    }
}

impl Default for PostProcess {
    fn default() -> Self {
        Self {
            blur: 0.0,
            brightness: 0.0,
            contrast: 0.0,
            tint: Vec3::ONE,
            saturation: 1.0,
            bloom_threshold: 1.0,
            bloom_size: 0.0,
            bloom_intensity: 0.0,
            rays_intensity: 0.0,
            rays_spread: 1.0,
            sun_uv: glam::Vec2::new(0.5, 0.5),
            sun_visible: 0.0,
            bloom_energy_conserving: false,
            glow_halo: 1.0,
            glow_halo_size: 1.0,
            grade_shadows: Vec3::splat(0.5),
            grade_midtones: Vec3::splat(0.5),
            grade_highlights: Vec3::splat(0.5),
            white_balance: [6500.0, 0.0],
            lut_strength: 0.0,
            vignette: [0.0, 0.6, 0.45],
            vignette_color: Vec3::ZERO,
            chromatic_aberration: 0.0,
            distortion: 0.0,
            distortion_zoom: 1.0,
            grain: 0.0,
            grain_size: 1.0,
            motion_blur: 0.0,
            lens_flare: [0.0, 8.0, 0.5, 0.0],
            lens_flare_color: Vec3::ONE,
        }
    }
}

impl PostProcess {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn color(self, color: Vec3) -> Vec3 {
        let tint = self.tint.max(Vec3::ZERO);
        let saturation = self.saturation.max(0.0);
        if saturation == 1.0 && self.contrast == 0.0 && self.brightness == 0.0 {
            return color * tint;
        }
        let to_display = |light: f32| {
            if light <= 0.003_130_8 {
                light * 12.92
            } else {
                1.055 * light.powf(1.0 / 2.4) - 0.055
            }
        };
        let from_display = |shown: f32| {
            if shown <= 0.040_45 {
                shown / 12.92
            } else {
                ((shown + 0.055) / 1.055).powf(2.4)
            }
        };
        let shown = color.max(Vec3::ZERO).map(to_display);
        let luminance = shown.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        let shown = (Vec3::splat(luminance).lerp(shown, saturation) - Vec3::splat(0.5))
            * (self.contrast + 1.0)
            + Vec3::splat(0.5 + self.brightness);
        shown.max(Vec3::ZERO).map(from_display) * tint
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_contrast_preserves_dark_hues() {
        let brown = Vec3::new(0.06, 0.025, 0.004);
        let graded = PostProcess {
            saturation: 1.1,
            contrast: 0.05,
            ..PostProcess::default()
        }
        .color(brown);
        assert!(graded.min_element() > 0.0, "{graded}");
        let hue = |c: Vec3| c / c.max_element();
        assert!(
            (hue(graded) - hue(brown)).abs().max_element() < 0.15,
            "{graded}"
        );
    }

    #[test]
    fn default_post_process_is_identity() {
        assert_eq!(
            PostProcess::default().color(Vec3::splat(0.25)),
            Vec3::splat(0.25)
        );
    }
}
