use glam::Vec3;

use crate::instance::{
    CameraComponent, ClassId, ComponentClass, DEFAULT_VIEWPORT, InstanceComponent, InstanceId,
    ShaderEffectComponent,
};
use crate::world::model::World;

impl World {
    pub(crate) fn parts_under(&self, root: InstanceId) -> Vec<u64> {
        let scene = self.physics_scene();
        self.instances()
            .descendants(root)
            .into_iter()
            .chain(std::iter::once(root))
            .filter(|id| scene.collider(*id).is_some())
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraView {
    pub position: Vec3,
    pub rotation: glam::Quat,
    pub viewport: [f32; 2],
    pub projection: glam::Mat4,
    pub orthographic: bool,
}

impl CameraView {
    pub fn projection_of(camera: &CameraComponent, aspect: f32) -> glam::Mat4 {
        if let Some(matrix) = camera.custom_projection {
            return glam::Mat4::from_cols_array(&matrix);
        }
        let near = camera.near_clip.max(0.0003);
        let aspect = aspect.max(0.01);
        if camera.projection_type == 1 {
            let half_height = (camera.orthographic_size * 0.5).max(0.01);
            let half_width = half_height * aspect;
            glam::camera::rh::proj::directx::orthographic(
                -half_width,
                half_width,
                -half_height,
                half_height,
                near,
                camera.view_distance.max(near + 1.0),
            )
        } else {
            glam::camera::rh::proj::directx::perspective(
                camera.field_of_view.clamp(1.0, 120.0).to_radians(),
                aspect,
                near,
                camera.view_distance.max(near + 1.0),
            )
        }
    }

    fn view(&self) -> glam::Mat4 {
        glam::Mat4::from_rotation_translation(self.rotation, self.position).inverse()
    }

    pub fn world_to_viewport(&self, point: Vec3) -> (Vec3, bool) {
        let local = self.view().transform_point3(point);
        let depth = -local.z;
        let clip = self.projection * local.extend(1.0);
        let w = if clip.w.abs() < 1e-6 { 1e-6 } else { clip.w };
        let ndc = clip.truncate() / w;
        let x = (ndc.x * 0.5 + 0.5) * self.viewport[0];
        let y = (0.5 - ndc.y * 0.5) * self.viewport[1];
        let on_screen = depth > 0.0 && ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0;
        (Vec3::new(x, y, depth), on_screen)
    }

    pub fn viewport_ray(&self, x: f32, y: f32, depth: f32) -> (Vec3, Vec3) {
        let ndc = glam::Vec2::new(
            x / self.viewport[0].max(1.0) * 2.0 - 1.0,
            1.0 - y / self.viewport[1].max(1.0) * 2.0,
        );
        let inverse = (self.projection * self.view()).inverse();
        let near = inverse.project_point3(ndc.extend(0.0));
        let far = inverse.project_point3(ndc.extend(1.0));
        let direction = (far - near).normalize_or(self.rotation * -Vec3::Z);
        let start = if self.orthographic {
            near
        } else {
            self.position
        };
        (start + direction * depth, direction)
    }
}

impl World {
    pub fn camera_view(&self, camera: InstanceId) -> Option<CameraView> {
        let InstanceComponent::Camera(component) = &self.node(camera)?.component else {
            return None;
        };
        let viewport = self
            .data_model
            .get_service(ClassId::UI)
            .and_then(|id| self.node(id))
            .and_then(|node| match &node.component {
                InstanceComponent::UI(gui) => Some(gui.screen_resolution),
                _ => None,
            })
            .unwrap_or(DEFAULT_VIEWPORT);
        let aspect = viewport[0].max(1.0) / viewport[1].max(1.0);
        Some(CameraView {
            position: component.position,
            rotation: component.rotation,
            viewport,
            projection: CameraView::projection_of(component, aspect),
            orthographic: component.custom_projection.is_none() && component.projection_type == 1,
        })
    }
}

impl World {
    pub fn shader_effects(&self, camera: Option<InstanceId>) -> Vec<ShaderEffectComponent> {
        let instances = self.instances();
        let lighting = self.environment_id();
        let mut effects: Vec<ShaderEffectComponent> = instances
            .component_ids(ComponentClass::ShaderEffect)
            .iter()
            .filter_map(|id| {
                let node = instances.get(*id)?;
                let InstanceComponent::ShaderEffect(effect) = &node.component else {
                    return None;
                };
                let applies = lighting
                    .is_some_and(|lighting| instances.is_descendant_of(*id, lighting))
                    || camera.is_some_and(|camera| node.parent == Some(camera));
                (applies && effect.enabled).then(|| effect.clone())
            })
            .collect();
        effects.sort_by_key(|effect| effect.priority);
        effects
    }
}
