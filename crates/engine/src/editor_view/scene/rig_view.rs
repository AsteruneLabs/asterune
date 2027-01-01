use asterune_game_core::instance::InstanceId;
use asterune_game_core::world::{CameraShot, RigWrite};
use glam::{Mat3, Mat4, Quat, Vec3};

use super::EditorScene;
use crate::render::{GuiQuad, GuiRenderData, GuiSceneView};

pub(super) const RIG_PREVIEW_VIEW: u64 = u64::MAX - 0x5249_4720;
const PREVIEW_SHARE: f32 = 0.3;
const PREVIEW_MIN: f32 = 160.0;
const PREVIEW_MAX: f32 = 480.0;
const PREVIEW_MARGIN: f32 = 12.0;
const SAFE_SHARE: f32 = 0.9;

#[derive(Clone, Copy, Debug)]
pub(super) struct Pilot {
    rig: InstanceId,
    told: Option<(Vec3, Quat)>,
    before: Option<f32>,
}

impl EditorScene {
    pub fn previewed_rig(&self) -> Option<InstanceId> {
        if self.pilot.is_some() || self.selected.len() != 1 {
            return None;
        }
        let rig = self.selected[0];
        self.world.as_ref()?.object(rig)?.camera_rig().map(|_| rig)
    }

    pub fn piloted_rig(&self) -> Option<InstanceId> {
        self.pilot.map(|pilot| pilot.rig)
    }

    pub fn rig_shot(&self, rig: InstanceId) -> Option<CameraShot> {
        let world = self.world.as_ref()?;
        if let asterune_game_core::instance::InstanceComponent::Camera(camera) =
            &world.node(rig)?.component
        {
            return Some(CameraShot {
                position: camera.position,
                rotation: camera.rotation,
                field_of_view: camera.field_of_view,
            });
        }
        world.preview_rig_shot(rig)
    }

    pub fn pilot(&mut self, rig: Option<InstanceId>) -> bool {
        let Some(rig) = rig else {
            if let Some(pilot) = self.pilot.take() {
                self.camera.set_field_of_view_override(pilot.before);
            }
            return true;
        };
        let Some(shot) = self.rig_shot(rig) else {
            return false;
        };
        let before = match self.pilot {
            Some(pilot) => pilot.before,
            None => self.player_view.then(|| self.place_field_of_view()),
        };
        let forward = shot.rotation * -Vec3::Z;
        let reach = self.camera.distance().clamp(2.0, 20.0);
        self.camera
            .look_at(shot.position, shot.position + forward * reach, true);
        self.camera
            .set_field_of_view_override(Some(shot.field_of_view));
        self.pilot = Some(Pilot {
            rig,
            told: Some(self.camera_pose()),
            before,
        });
        true
    }

    fn camera_pose(&self) -> (Vec3, Quat) {
        let (right, up, forward) = self.camera.basis();
        (
            self.camera.eye(),
            Quat::from_mat3(&Mat3::from_cols(right, up, -forward)).normalize(),
        )
    }

    pub fn pilot_writes(&mut self) -> Option<(InstanceId, Vec<(&'static str, RigWrite)>)> {
        let pilot = self.pilot?;
        let pose = self.camera_pose();
        let moved = pilot.told.is_none_or(|(eye, rotation)| {
            eye.distance_squared(pose.0) > 1e-8 || rotation.angle_between(pose.1) > 1e-5
        });
        if !moved {
            return None;
        }
        if let Some(pilot) = self.pilot.as_mut() {
            pilot.told = Some(pose);
        }
        let world = self.world.as_ref()?;
        if matches!(
            world.node(pilot.rig)?.component,
            asterune_game_core::instance::InstanceComponent::Camera(_)
        ) {
            return None;
        }
        let writes = world.pilot_rig_writes(pilot.rig, pose.0, pose.1);
        Some((pilot.rig, writes))
    }

    pub fn rig_preview_rect(width: f32, height: f32) -> Option<[f32; 4]> {
        if width < PREVIEW_MIN + PREVIEW_MARGIN * 2.0 || height < 64.0 {
            return None;
        }
        let wide = (width * PREVIEW_SHARE).clamp(PREVIEW_MIN, PREVIEW_MAX);
        let tall = wide * height / width;
        Some([
            width - wide - PREVIEW_MARGIN,
            height - tall - PREVIEW_MARGIN,
            wide,
            tall,
        ])
    }

    pub fn rig_preview_view(&self, rig: InstanceId, pixels: (u32, u32)) -> Option<GuiSceneView> {
        let shot = self.rig_shot(rig)?;
        let aspect = pixels.0.max(1) as f32 / pixels.1.max(1) as f32;
        let projection = crate::render::perspective_infinite_reverse_z(
            shot.field_of_view.clamp(1.0, 120.0).to_radians(),
            aspect,
            0.1,
        );
        let view =
            Mat4::from_rotation_translation(shot.rotation.normalize(), shot.position).inverse();
        Some(GuiSceneView {
            instance_id: RIG_PREVIEW_VIEW,
            pixels,
            signature: 0,
            render_mode: asterune_game_core::enums::SCENE_RENDER_ALWAYS,
            redraw_request: 0,
            eye: shot.position.to_array(),
            view_proj: (projection * view).to_cols_array_2d(),
            ambient: [0.0; 3],
            light_color: [0.0; 3],
            light_direction: [0.0, -1.0, 0.0],
            brightness: 0.0,
            environment: true,
            parts: Vec::new(),
            world: Some(u32::MAX),
        })
    }
}

pub fn rig_preview_layer(view: GuiSceneView, rect: [f32; 4]) -> GuiRenderData {
    let [x, y, w, h] = rect;
    let mut quads = vec![
        GuiQuad::new(
            [x - 2.0, y - 2.0, w + 4.0, h + 4.0],
            [0.06, 0.07, 0.08, 0.92],
        )
        .with_radius(4.0),
    ];
    quads.push(GuiQuad {
        uv_rect: [0.0, 0.0, 1.0, 1.0],
        surface: crate::render::GuiSurface::Scene { view: 0 },
        ..GuiQuad::new(rect, [1.0, 1.0, 1.0, 1.0])
    });
    composition_guides(rect, &mut quads);
    let mut layer = GuiRenderData::default();
    layer.quads = quads.into();
    layer.scene_views = vec![view];
    layer
}

pub fn composition_guides(rect: [f32; 4], quads: &mut Vec<GuiQuad>) {
    let [x, y, w, h] = rect;
    let thirds = [1.0, 1.0, 1.0, 0.28];
    for share in [1.0 / 3.0, 2.0 / 3.0] {
        quads.push(GuiQuad::new([(x + w * share).round(), y, 1.0, h], thirds));
        quads.push(GuiQuad::new([x, (y + h * share).round(), w, 1.0], thirds));
    }
    let safe = [1.0, 0.86, 0.35, 0.35];
    let (sw, sh) = (w * SAFE_SHARE, h * SAFE_SHARE);
    let (sx, sy) = (x + (w - sw) * 0.5, y + (h - sh) * 0.5);
    for line in [
        [sx, sy, sw, 1.0],
        [sx, sy + sh - 1.0, sw, 1.0],
        [sx, sy, 1.0, sh],
        [sx + sw - 1.0, sy, 1.0, sh],
    ] {
        quads.push(GuiQuad::new(line.map(f32::round), safe));
    }
}
