use asterune_platform::time::{Duration, Instant, SystemTime};
use std::path::PathBuf;
use std::sync::mpsc;

use crate::shaders::{ShaderOverride, ShaderProblem};

const LOOK_EVERY: Duration = Duration::from_millis(400);

pub(in crate::app) struct ShaderReload {
    live: Vec<ShaderOverride>,
    stamps: Vec<(PathBuf, Option<SystemTime>)>,
    looked_at: Instant,
    checking: Option<mpsc::Receiver<Checked>>,
    forced_at: Option<u64>,
}

struct Checked {
    next: Vec<ShaderOverride>,
    problems: Vec<ShaderProblem>,
}

fn stamp(path: &PathBuf) -> Option<SystemTime> {
    asterune_platform::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

impl ShaderReload {
    pub(in crate::app) fn new(live: Vec<ShaderOverride>) -> Self {
        let stamps = live
            .iter()
            .filter_map(|item| item.file.clone())
            .map(|file| {
                let at = stamp(&file);
                (file, at)
            })
            .collect();
        Self {
            live,
            stamps,
            looked_at: Instant::now(),
            checking: None,
            forced_at: asterune_env::RENDERER_RELOAD_AT.parse::<u64>(),
        }
    }

    pub(in crate::app) fn poll(&mut self, frame: u64) -> Option<Vec<ShaderOverride>> {
        if self.forced_at == Some(frame) {
            self.forced_at = None;
            return Some(self.live.clone());
        }
        if let Some(checking) = &self.checking {
            match checking.try_recv() {
                Ok(checked) => {
                    self.checking = None;
                    for problem in &checked.problems {
                        tracing::error!(
                            "shader override (the last good version is kept): {problem}"
                        );
                    }
                    if checked.next != self.live {
                        self.live = checked.next.clone();
                        return Some(checked.next);
                    }
                    return None;
                }
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => self.checking = None,
            }
        }
        if self.stamps.is_empty() || self.looked_at.elapsed() < LOOK_EVERY {
            return None;
        }
        self.looked_at = Instant::now();
        let mut changed = false;
        for (file, at) in &mut self.stamps {
            let now = stamp(file);
            if now != *at {
                *at = now;
                changed = true;
            }
        }
        if changed {
            let live = self.live.clone();
            let (tx, rx) = mpsc::channel();
            asterune_platform::thread::later(move || {
                let _ = tx.send(check(live));
            });
            self.checking = Some(rx);
        }
        None
    }
}

fn check(live: Vec<ShaderOverride>) -> Checked {
    let mut next = live.clone();
    for item in &mut next {
        let Some(file) = &item.file else { continue };
        match asterune_platform::fs::read_to_string(file) {
            Ok(text) => item.source = text,
            Err(error) => tracing::warn!("shader override {}: {error}", file.display()),
        }
    }
    let problems = crate::render::builtin_shaders::validate(&next);
    let mut kept = Vec::new();
    for (item, last) in next.iter_mut().zip(&live) {
        if item.source == last.source {
            continue;
        }
        let broken = problems.iter().any(|problem| {
            problem.id.strip_prefix("builtin://")
                == Some(item.id.strip_prefix("builtin://").unwrap_or(&item.id))
        });
        if broken {
            item.source = last.source.clone();
            kept.extend(
                problems
                    .iter()
                    .filter(|problem| {
                        problem.id.strip_prefix("builtin://")
                            == Some(item.id.strip_prefix("builtin://").unwrap_or(&item.id))
                    })
                    .cloned(),
            );
        }
    }
    Checked {
        next,
        problems: kept,
    }
}

impl super::EngineState {
    pub(super) fn follow_shader_edits(&mut self) {
        if let Some(overrides) = self.shader_reload.poll(self.clock.frame_index) {
            self.reload_renderer(overrides);
        }
    }

    fn reload_renderer(&mut self, overrides: Vec<ShaderOverride>) {
        #[cfg(openxr)]
        if self.xr.headset.is_some() {
            tracing::warn!(
                "shader overrides changed; in a headset they take effect at the next launch"
            );
            return;
        }
        let set = std::sync::Arc::new(crate::shaders::ShaderSet::new(overrides));
        for problem in set.problems() {
            tracing::error!("shader override: {problem}");
        }
        self.remake_renderer(set, "shaders reloaded");
    }

    pub(super) fn resample_renderer(&mut self) {
        #[cfg(openxr)]
        if self.xr.headset.is_some() {
            tracing::warn!("MSAA changed; in a headset it takes effect at the next launch");
            return;
        }
        let previous = crate::render::forget_sampling();
        let set = crate::render::builtin_shaders::current()
            .unwrap_or_else(|| std::sync::Arc::new(crate::shaders::ShaderSet::new(Vec::new())));
        if !self.remake_renderer(set, "multisampling changed") {
            crate::render::restore_sampling(previous);
        }
    }

    fn remake_renderer(
        &mut self,
        set: std::sync::Arc<crate::shaders::ShaderSet>,
        why: &str,
    ) -> bool {
        let started = Instant::now();
        let next = match crate::app::renderer_build::responsive(|| self.gfx.rebuilt(set)) {
            Ok(next) => next,
            Err(error) => {
                tracing::error!("{why}: {error:#}");
                if let Err(error) = self
                    .gfx
                    .attach_surface(self.window.clone(), self.window.inner_size().into())
                {
                    tracing::error!("{why}: the window's surface is lost: {error:#}");
                }
                return false;
            }
        };
        drop(std::mem::replace(&mut self.gfx, next));
        self.upload_scene_again();
        tracing::info!(
            "{why}: the renderer was made again in {:.0} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
        true
    }

    fn upload_scene_again(&mut self) {
        self.parts_view.forget_place();
        self.custom_meshes.forget_place();
        self.imported.forget_place();
        self.decals.forget_place();
        self.scenery.forget_place();
        self.scenery.grading_source = None;
        #[cfg(feature = "render-atmosphere")]
        self.scenery.fog_textures.forget();
        self.scenery.grading_loaded = false;
        #[cfg(feature = "render-terrain")]
        self.terrain_scene.clear();
        self.replicated_lights.clear();
        self.world_layer_occlusion.borrow_mut().clear();
        self.world_view_state = Default::default();
        self.effects.batcher = super::setup::particle_batcher(&self.gfx);
        self.effects.custom_texture_keys.clear();
        self.primitives = super::sections::Primitives::new(&self.gfx);
        #[cfg(feature = "xr")]
        if self.xr.sim_panel.is_some() {
            self.xr.sim_panel = Some(crate::app::vr_sim::SimPanel::new(&self.gfx));
        }
        self.world
            .borrow_mut()
            .set_material_library(self.gfx.material_library());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tonemap_override(dir: &std::path::Path, text: &str) -> (PathBuf, ShaderOverride) {
        let file = dir.join("tonemap.wgsl");
        asterune_platform::fs::write(&file, text).unwrap();
        (
            file.clone(),
            ShaderOverride {
                id: "builtin://post/tonemap".into(),
                source: text.to_owned(),
                file: Some(file),
            },
        )
    }

    #[test]
    fn invalid_shader_reload_preserves_last_valid_shader() {
        if crate::render::Gfx::new_offscreen(8, 8).is_err() {
            eprintln!("skipping: no GPU to check the overrides on");
            return;
        }
        let dir = asterune_testkit::scratch_path("shader-reload");
        asterune_platform::fs::create_dir_all(&dir).unwrap();
        let builtin = crate::render::builtin_shaders::builtin("post/tonemap")
            .expect("the tonemap is built in")
            .to_owned();
        let (file, item) = tonemap_override(&dir, &builtin);
        let edited = format!("{builtin}\n// tuned\n");
        asterune_platform::fs::write(&file, &edited).unwrap();
        let checked = check(vec![item.clone()]);
        assert!(checked.problems.is_empty(), "{:?}", checked.problems);
        assert_eq!(checked.next[0].source, edited);

        asterune_platform::fs::write(&file, "fn broken( {").unwrap();
        let checked = check(vec![item.clone()]);
        assert_eq!(checked.next[0].source, item.source, "the last good is kept");
        assert_eq!(checked.problems.len(), 1, "{:?}", checked.problems);
        assert_eq!(checked.problems[0].file.as_deref(), Some(file.as_path()));
        let _ = asterune_platform::fs::remove_dir_all(dir);
    }
}
