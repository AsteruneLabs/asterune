use asterune_game_core::devtools::{self, ViewTint, tint};
use asterune_game_core::physics::BodyState;

use crate::app::state::EngineState;
use crate::render;

impl EngineState {
    pub(in crate::app) fn apply_view_mode(&self) {
        let view = render::debug_view_mode();
        let tinting = devtools::view_tint(view);
        let was_tinted = self.parts_view.tinted.replace(tinting.is_some());
        let eye = self.camera.eye_position();
        let (_, height) = self.gfx.frame_size();
        let pixels_per_unit =
            height as f32 * 0.5 / (self.camera.field_of_view() * 0.5).tan().max(1e-3);
        let world = self.world.borrow();
        let meshes = self
            .parts_view
            .meshes
            .iter()
            .chain(self.custom_meshes.meshes.iter())
            .chain(self.imported.meshes.iter())
            .chain(self.imported.far.iter().map(|(id, far)| (id, &far.mesh)))
            .take(if tinting.is_some() || was_tinted {
                usize::MAX
            } else {
                0
            });
        for (id, mesh) in meshes {
            let colour = tinting.map(|kind| match kind {
                ViewTint::Lod => tint::lod(self.parts_view.lods.level(*id)),
                ViewTint::TriangleDensity => {
                    let (centre, radius) = mesh.world_sphere();
                    let distance = centre.distance(eye).max(1e-3);
                    let pixels = radius / distance * pixels_per_unit;
                    let area = (std::f32::consts::PI * pixels * pixels).max(1.0);
                    tint::density(mesh.geometry.index_count as f32 / 3.0 / area)
                }
                ViewTint::PhysicsSleep => match world.body_motion_state(*id) {
                    Some(BodyState::Awake) => tint::AWAKE,
                    Some(BodyState::Asleep) => tint::ASLEEP,
                    Some(BodyState::Kinematic) => tint::KINEMATIC,
                    Some(BodyState::Fixed) | None => tint::STATIC,
                },
            });
            mesh.set_debug_tint(&self.gfx, colour);
        }
        drop(world);
        let pass = devtools::view_pass(view).map(|pass| render::ViewPassFrame {
            pass,
            color: render::ViewPassFrame::color_for(pass, view),
            meshes: self
                .parts_view
                .meshes
                .values()
                .chain(self.custom_meshes.meshes.values())
                .chain(self.imported.meshes.values())
                .chain(self.imported.far.values().map(|far| &far.mesh))
                .chain(self.decals.meshes.values())
                .filter(|mesh| !mesh.is_hidden())
                .filter_map(|mesh| {
                    Some(render::ViewPassMesh {
                        geometry: std::rc::Rc::clone(&mesh.geometry),
                        model: mesh.model()?,
                    })
                })
                .collect(),
            groups: self
                .parts_view
                .bundle
                .as_ref()
                .map(|bundle| bundle.view_pass_groups())
                .unwrap_or_default(),
        });
        self.gfx.set_view_pass(pass);
    }
}
