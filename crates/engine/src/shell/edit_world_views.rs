use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use crate::render::world_views::{WorldView, WorldViewFrame};
use crate::render::{Gfx, GuiSceneView};

#[derive(Default)]
pub(super) struct EditWorldViews {
    drawn: HashMap<u64, u64>,
}

fn key(view: &GuiSceneView, document: (u64, u64)) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    document.hash(&mut hasher);
    view.pixels.hash(&mut hasher);
    view.world.hash(&mut hasher);
    for value in view.eye.iter().chain(view.view_proj.iter().flatten()) {
        value.to_bits().hash(&mut hasher);
    }
    hasher.finish()
}

impl EditWorldViews {
    pub(super) fn forget(&mut self) {
        self.drawn.clear();
    }

    pub(super) fn render(
        &mut self,
        gfx: &mut Gfx,
        views: &[&GuiSceneView],
        frame: &WorldViewFrame<'_>,
        document: (u64, u64),
        viewport: Option<[f32; 4]>,
    ) -> bool {
        let live: HashSet<u64> = views.iter().map(|view| view.instance_id).collect();
        gfx.retain_world_views(&live);
        self.drawn.retain(|id, _| live.contains(id));
        let Some(view) = views.iter().find(|view| {
            gfx.world_view_texture(view.instance_id).is_none()
                || self.drawn.get(&view.instance_id) != Some(&key(view, document))
        }) else {
            return false;
        };
        gfx.finish_gpu_work();
        gfx.keep_main_scene();
        gfx.set_world_viewport(None);
        let rendered = gfx.render_world_view(
            &WorldView {
                id: view.instance_id,
                eye: glam::Vec3::from_array(view.eye),
                view_proj: glam::Mat4::from_cols_array_2d(&view.view_proj),
                culling_mask: view.world.unwrap_or(u32::MAX),
                pixels: view.pixels,
            },
            frame,
            true,
        );
        gfx.set_world_viewport(viewport);
        match rendered {
            Ok(()) => {
                self.drawn.insert(view.instance_id, key(view, document));
            }
            Err(error) => {
                self.drawn.insert(view.instance_id, key(view, document));
                tracing::warn!("Cannot draw a SceneFrame's world view: {error:#}");
            }
        }
        true
    }
}
