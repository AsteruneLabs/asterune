use super::*;
use crate::editor_view::gizmo;
use crate::editor_view::gizmo::layout::GizmoLayout;

impl EditorScene {
    pub fn selected_axis_handle(
        &self,
        axis: EditorAxis,
        local_orientation: bool,
        distance_pixels: f32,
    ) -> Option<[f32; 2]> {
        let anchor = self.primary_anchor()?;
        let origin = self.world_to_screen(anchor)?;
        let direction = self.axis_world_direction(axis, local_orientation)?;
        let endpoint = self.world_to_screen(anchor + Vec3::from_array(direction))?;
        let screen_direction =
            Vec3::new(endpoint[0] - origin[0], endpoint[1] - origin[1], 0.0).normalize_or_zero();
        if screen_direction.length_squared() < 0.5 {
            return None;
        }
        Some([
            origin[0] + screen_direction.x * distance_pixels,
            origin[1] + screen_direction.y * distance_pixels,
        ])
    }

    pub fn screen_axes(&self) -> (Vec3, Vec3) {
        let (right, up, _) = self.camera.basis();
        (right, up)
    }

    pub fn plane_drag_amounts(
        &self,
        origin: [f32; 3],
        first: [f32; 3],
        second: [f32; 3],
        delta_x: f32,
        delta_y: f32,
    ) -> Option<(f32, f32)> {
        let origin = Vec3::from_array(origin);
        let screen_origin = self.world_to_screen(origin)?;
        let screen_of = |direction: [f32; 3]| -> Option<[f32; 2]> {
            let direction = Vec3::from_array(direction).normalize_or_zero();
            if direction.length_squared() < 0.5 {
                return None;
            }
            let endpoint = self.world_to_screen(origin + direction)?;
            Some([
                endpoint[0] - screen_origin[0],
                endpoint[1] - screen_origin[1],
            ])
        };
        let u = screen_of(first)?;
        let v = screen_of(second)?;
        let determinant = u[0] * v[1] - u[1] * v[0];
        if determinant.abs() < 1e-3 {
            return None;
        }
        let a = (delta_x * v[1] - delta_y * v[0]) / determinant;
        let b = (u[0] * delta_y - u[1] * delta_x) / determinant;
        (a.is_finite() && b.is_finite()).then_some((a, b))
    }

    pub fn axis_world_direction(
        &self,
        axis: EditorAxis,
        local_orientation: bool,
    ) -> Option<[f32; 3]> {
        let world = self.world.as_ref()?;
        let part = world.world_pose(self.primary()?)?;
        let direction = if local_orientation {
            part.rotation * axis.vector()
        } else {
            axis.vector()
        };
        Some(direction.normalize_or_zero().to_array())
    }

    pub fn axis_drag_amount(
        &self,
        axis: EditorAxis,
        local_orientation: bool,
        delta_x: f32,
        delta_y: f32,
    ) -> Option<f32> {
        let world = self.world.as_ref()?;
        let part = world.world_pose(self.primary()?)?;
        self.projected_axis_drag_amount(
            part.position.to_array(),
            self.axis_world_direction(axis, local_orientation)?,
            delta_x,
            delta_y,
        )
    }

    pub fn projected_axis_drag_amount(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        delta_x: f32,
        delta_y: f32,
    ) -> Option<f32> {
        let origin = Vec3::from_array(origin);
        let direction = Vec3::from_array(direction).normalize_or_zero();
        if direction.length_squared() < 0.5 {
            return None;
        }
        let screen_origin = self.world_to_screen(origin)?;
        let endpoint = self.world_to_screen(origin + direction)?;
        axis_drag_metres(
            [
                endpoint[0] - screen_origin[0],
                endpoint[1] - screen_origin[1],
            ],
            [delta_x, delta_y],
        )
    }

    pub fn rotation_drag_degrees(
        &self,
        axis: EditorAxis,
        local_orientation: bool,
        delta_x: f32,
        delta_y: f32,
    ) -> Option<f32> {
        let world = self.world.as_ref()?;
        let part = world.world_pose(self.primary()?)?;
        self.projected_rotation_drag_degrees(
            part.position.to_array(),
            self.axis_world_direction(axis, local_orientation)?,
            delta_x,
            delta_y,
        )
    }

    pub fn projected_rotation_drag_degrees(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        delta_x: f32,
        delta_y: f32,
    ) -> Option<f32> {
        let origin = Vec3::from_array(origin);
        let direction = Vec3::from_array(direction).normalize_or_zero();
        if direction.length_squared() < 0.5 {
            return None;
        }
        let screen_origin = self.world_to_screen(origin)?;
        let endpoint = self.world_to_screen(origin + direction)?;
        let radial = Vec3::new(
            endpoint[0] - screen_origin[0],
            endpoint[1] - screen_origin[1],
            0.0,
        )
        .normalize_or_zero();
        if radial.length_squared() < 0.5 {
            return None;
        }
        let tangent = Vec3::new(-radial.y, radial.x, 0.0);
        Some(Vec3::new(delta_x, delta_y, 0.0).dot(tangent) * 0.75)
    }
}

impl EditorScene {
    pub fn set_gizmo(&mut self, show: Option<GizmoShow>) -> bool {
        if show.is_none_or(|show| show.held.is_none()) {
            self.gizmo_guide = None;
        }
        let changed = self.gizmo != show;
        self.gizmo = show;
        changed
    }

    pub fn gizmo(&self) -> Option<GizmoShow> {
        self.gizmo
    }

    pub fn set_gizmo_hovered(&mut self, hovered: Option<GizmoHandle>) -> bool {
        let changed = self.gizmo_hovered != hovered;
        self.gizmo_hovered = hovered;
        changed
    }

    pub fn gizmo_hovered(&self) -> Option<GizmoHandle> {
        self.gizmo_hovered
    }

    pub fn set_gizmo_guide(&mut self, guide: Option<Guide>) {
        self.gizmo_guide = guide;
    }

    pub fn gizmo_layout_for(&self, tool: GizmoTool, local_axes: bool) -> Option<GizmoLayout> {
        let transform = self.selected_transform()?;
        let centre = self.primary_anchor()?;
        let radius = Vec3::from_array(transform.size).abs().length() * 0.5;
        let arm = gizmo::layout::arm_for(&self.camera, centre, radius);
        gizmo::layout::layout(&self.camera, tool, transform, centre, local_axes, arm)
    }

    /// None in Player View: a hidden handle must not take a drag either.
    pub fn gizmo_layout(&self) -> Option<GizmoLayout> {
        let show = self.gizmo.filter(|_| !self.player_view)?;
        self.gizmo_layout_for(show.tool, show.local_axes)
    }

    pub fn gizmo_pick(&self, x: f32, y: f32) -> Option<GizmoHandle> {
        self.gizmo_layout()?.pick(glam::Vec2::new(x, y))
    }

    pub(super) fn write_gizmo(&self, gfx: &Gfx) {
        let scale = gfx.gui_scale();
        let mut vertices = match (self.gizmo, self.gizmo_layout()) {
            (Some(show), Some(layout)) => gizmo::paint::paint_at(
                &layout,
                &gizmo::paint::Look {
                    hovered: self.gizmo_hovered,
                    held: show.held,
                    guide: self.gizmo_guide,
                },
                &self.camera,
                1.0 / scale,
            ),
            _ => Vec::new(),
        };
        if scale != 1.0 {
            for vertex in &mut vertices {
                vertex.position = vertex.position.map(|value| value * scale);
            }
        }
        gfx.set_editor_gizmo(&vertices);
    }

    pub fn axis_drag_exact(
        &self,
        origin: Vec3,
        direction: Vec3,
        from: (f32, f32),
        to: (f32, f32),
    ) -> Option<f32> {
        let direction = direction.normalize_or_zero();
        if direction.length_squared() < 0.5 {
            return None;
        }
        let along = |(x, y): (f32, f32)| -> Option<f32> {
            let (start, ray) = self.camera.screen_ray(x, y)?;
            let b = direction.dot(ray);
            let denominator = 1.0 - b * b;
            if denominator < 0.03 {
                return None;
            }
            let w = origin - start;
            let t = (b * ray.dot(w) - direction.dot(w)) / denominator;
            t.is_finite().then_some(t)
        };
        let amount = along(to)? - along(from)?;
        let per_pixel = gizmo::layout::world_per_pixel(&self.camera, origin)?;
        let travel = ((to.0 - from.0).powi(2) + (to.1 - from.1).powi(2)).sqrt();
        (amount.abs() <= (travel + 1.0) * per_pixel * 40.0).then_some(amount)
    }

    pub fn plane_drag_exact(
        &self,
        origin: Vec3,
        first: Vec3,
        second: Vec3,
        from: (f32, f32),
        to: (f32, f32),
    ) -> Option<(f32, f32)> {
        let normal = first.cross(second).normalize_or_zero();
        if normal.length_squared() < 0.5 {
            return None;
        }
        let meet = |(x, y): (f32, f32)| -> Option<Vec3> {
            let (start, ray) = self.camera.screen_ray(x, y)?;
            let facing = normal.dot(ray);
            if facing.abs() < 0.08 {
                return None;
            }
            let t = (origin - start).dot(normal) / facing;
            (t.is_finite() && (t > 0.0 || self.camera.orthographic())).then(|| start + ray * t)
        };
        let moved = meet(to)? - meet(from)?;
        let (uu, uv, vv) = (first.dot(first), first.dot(second), second.dot(second));
        let determinant = uu * vv - uv * uv;
        if determinant.abs() < 1e-6 {
            return None;
        }
        let (mu, mv) = (moved.dot(first), moved.dot(second));
        let a = (mu * vv - mv * uv) / determinant;
        let b = (mv * uu - mu * uv) / determinant;
        (a.is_finite() && b.is_finite()).then_some((a, b))
    }

    pub fn ring_point_towards(
        &self,
        origin: Vec3,
        axis: Vec3,
        radius: f32,
        (x, y): (f32, f32),
    ) -> Option<Vec3> {
        let axis = axis.normalize_or_zero();
        let flat = |direction: Vec3| {
            let direction = direction - axis * direction.dot(axis);
            (direction.length_squared() > 1e-8).then(|| direction.normalize())
        };
        if let Some((start, ray)) = self.camera.screen_ray(x, y) {
            let facing = axis.dot(ray);
            if facing.abs() > 0.25 {
                let t = (origin - start).dot(axis) / facing;
                if t.is_finite() {
                    return flat(start + ray * t - origin);
                }
            }
        }
        let pointer = glam::Vec2::new(x, y);
        let (u, v) = axis.any_orthonormal_pair();
        (0..72)
            .filter_map(|index| {
                let angle = index as f32 / 72.0 * std::f32::consts::TAU;
                let direction = u * angle.cos() + v * angle.sin();
                let screen = self.world_to_screen(origin + direction * radius)?;
                Some((glam::Vec2::from_array(screen).distance(pointer), direction))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, direction)| direction)
    }

    pub fn rotation_drag_exact(
        &self,
        origin: Vec3,
        axis: Vec3,
        radius: f32,
        from: (f32, f32),
        to: (f32, f32),
        previous: f32,
    ) -> Option<f32> {
        let axis = axis.normalize_or_zero();
        if axis.length_squared() < 0.5 || radius <= 0.0 {
            return None;
        }
        let centre = glam::Vec2::from_array(self.world_to_screen(origin)?);
        let (from, to) = (glam::Vec2::new(from.0, from.1), glam::Vec2::new(to.0, to.1));
        let project = |point: Vec3| self.world_to_screen(point).map(glam::Vec2::from_array);
        let facing = axis.dot(gizmo::layout::to_eye(&self.camera, origin)).abs();
        if facing > 0.25 {
            let meet = |pixel: glam::Vec2| -> Option<Vec3> {
                let (start, ray) = self.camera.screen_ray(pixel.x, pixel.y)?;
                let along = axis.dot(ray);
                if along.abs() < 1e-4 {
                    return None;
                }
                let t = (origin - start).dot(axis) / along;
                t.is_finite().then(|| start + ray * t - origin)
            };
            let (a, b) = (meet(from)?, meet(to)?);
            let floor = radius * 0.04;
            if a.length() < floor || b.length() < floor {
                return Some(previous);
            }
            let swept = a.cross(b).dot(axis).atan2(a.dot(b)).to_degrees();
            let mut step = (swept - previous) % 360.0;
            if step > 180.0 {
                step -= 360.0;
            } else if step < -180.0 {
                step += 360.0;
            }
            return Some(previous + step);
        }
        let (u, v) = axis.any_orthonormal_pair();
        let eye = gizmo::layout::to_eye(&self.camera, origin);
        let grabbed = (0..72)
            .filter_map(|index| {
                let angle = index as f32 / 72.0 * std::f32::consts::TAU;
                let point = origin + (u * angle.cos() + v * angle.sin()) * radius;
                let screen = project(point)?;
                let behind = if (point - origin).dot(eye) < 0.0 {
                    4.0
                } else {
                    0.0
                };
                Some((screen.distance(from) + behind, point, screen))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        let (_, point, screen) = grabbed;
        let moved =
            project(origin + Quat::from_axis_angle(axis, 1f32.to_radians()) * (point - origin))?;
        let per_pixel = gizmo::layout::world_per_pixel(&self.camera, origin)?;
        let slowest = radius / per_pixel * 1f32.to_radians() * 0.35;
        let mut velocity = moved - screen;
        if velocity.length() < slowest {
            let tilt = project(origin + axis * radius)? - centre;
            let across = tilt.perp().normalize_or(glam::Vec2::X);
            let way = if velocity.dot(across) < 0.0 {
                -1.0
            } else {
                1.0
            };
            velocity = across * way * slowest;
        }
        Some((to - from).dot(velocity) / velocity.length_squared())
    }
}
