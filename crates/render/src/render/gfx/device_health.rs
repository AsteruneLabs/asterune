use anyhow::Result;

use crate::render::gfx::Gfx;

#[derive(Debug)]
pub struct DeviceLost {
    pub reason: String,
}

impl std::fmt::Display for DeviceLost {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "the graphics device was lost: {}", self.reason)
    }
}

impl std::error::Error for DeviceLost {}

#[derive(Default)]
struct DeviceHealthState {
    lost: Option<String>,
    lose_at: Option<asterune_platform::time::Instant>,
    seen: std::collections::HashSet<String>,
    errors: usize,
}

#[derive(Clone, Default)]
pub(crate) struct DeviceHealth(std::sync::Arc<std::sync::Mutex<DeviceHealthState>>);

impl DeviceHealth {
    pub(crate) fn watch(device: &wgpu::Device) -> Self {
        let health = Self::default();
        let lost = health.clone();
        device.set_device_lost_callback(move |reason, message| {
            if reason != wgpu::DeviceLostReason::Destroyed {
                lost.state().lost = Some(format!("{reason:?}: {message}"));
            }
        });
        if !cfg!(any(test, feature = "test-support")) {
            let errors = health.clone();
            device.on_uncaptured_error(std::sync::Arc::new(move |error| errors.record(&error)));
        }
        health
    }

    fn state(&self) -> std::sync::MutexGuard<'_, DeviceHealthState> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn record(&self, error: &wgpu::Error) {
        let text = error.to_string();
        let first_line = text.lines().next().unwrap_or_default().to_owned();
        let mut state = self.state();
        state.errors += 1;
        if state.seen.insert(first_line) {
            tracing::error!("GPU error; frame dropped (repeats counted): {text}");
        }
    }

    pub(crate) fn error_count(&self) -> usize {
        self.state().errors
    }

    pub(crate) fn lose_after(&self, after: asterune_platform::time::Duration) {
        self.state().lose_at = Some(asterune_platform::time::Instant::now() + after);
    }

    pub(crate) fn check(&self) -> Result<()> {
        let mut state = self.state();
        if state
            .lose_at
            .is_some_and(|at| asterune_platform::time::Instant::now() >= at)
        {
            state.lose_at = None;
            state.lost = Some("simulated: the device was declared lost for a test".to_owned());
        }
        match state.lost.clone() {
            Some(reason) => Err(DeviceLost { reason }.into()),
            None => Ok(()),
        }
    }
}

impl Gfx {
    pub fn gpu_error_count(&self) -> usize {
        self.device_health.error_count()
    }

    pub fn lose_device_after(&self, after: asterune_platform::time::Duration) {
        self.device_health.lose_after(after);
    }

    pub fn check_device(&self) -> Result<()> {
        self.device_health.check()
    }

    pub fn frames_skipped(&self) -> u32 {
        self.surface_frames_skipped.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::effects;
    use crate::render::geometry::mesh::Geometry;
    use crate::render::gui::GuiRenderData;
    use crate::render::particles::particle_batch::ParticleBatcher;

    fn validation(description: &str) -> wgpu::Error {
        wgpu::Error::Validation {
            source: Box::new(std::io::Error::other(description.to_owned())),
            description: description.to_owned(),
        }
    }

    #[test]
    fn repeated_device_error_deduplicated() {
        let health = DeviceHealth::default();
        for _ in 0..60 {
            health.record(&validation("a bind group that does not match its layout"));
        }
        health.record(&validation("a texture used as both source and target"));
        let state = health.state();
        assert_eq!(state.errors, 61);
        assert_eq!(
            state.seen.len(),
            2,
            "two distinct errors, each printed once"
        );
    }

    #[test]
    fn lost_device_returns_device_lost() {
        let Ok(mut gfx) = Gfx::new_offscreen(32, 32) else {
            eprintln!("skipping device loss: no compatible GPU adapter");
            return;
        };
        gfx.device_health.state().lost = Some("the driver was reset".to_owned());
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
        let error = gfx
            .render(
                std::iter::empty(),
                None,
                &particles,
                &GuiRenderData::default(),
                glam::Vec3::ZERO,
                glam::Mat4::IDENTITY,
                effects::PostProcess::default(),
                None,
            )
            .expect_err("nothing is drawn on a lost device");
        let lost = error.downcast_ref::<DeviceLost>().expect("a DeviceLost");
        assert!(lost.to_string().contains("the driver was reset"), "{lost}");
    }
}
